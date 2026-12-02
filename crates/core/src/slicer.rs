//! Locating a slicer's config folder and reading what the tool needs from it.

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value;
use sysinfo::{ProcessesToUpdate, System};

use crate::error::{Error, Result};
use crate::profile::PresetInfo;
use crate::system::{preset_alias, SystemLibrary};

/// Folder used for user presets when no account is signed in.
const SIGNED_OUT_FOLDER: &str = "default";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SlicerKind {
    BambuStudio,
    /// Same profile family as Bambu Studio, with system presets from every vendor.
    OrcaSlicer,
    /// Creality's slicer, built on OrcaSlicer. Its settings folder carries its version.
    CrealityPrint,
    /// Flashforge's slicer, built on OrcaSlicer and once named Orca-Flashforge.
    FlashStudio,
    PrusaSlicer,
    /// PrusaSlicer 3: the same settings as PrusaSlicer, kept as YAML trees in a folder of its own.
    PrusaSlicer3,
}

/// How a slicer keeps its presets. Slicers of one family share file formats and setting names.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Family {
    /// Bambu Studio and its relatives: a JSON file per filament and printer preset.
    #[default]
    Bambu,
    /// PrusaSlicer: an INI file per filament, tied to printers by a condition.
    Prusa,
}

impl Family {
    /// Settings a profile keeps as fields of its own rather than among its settings.
    pub fn field_keys(self) -> &'static [&'static str] {
        match self {
            Self::Bambu => &["compatible_printers", "filament_vendor", "filament_type"],
            Self::Prusa => &["filament_vendor", "filament_type"],
        }
    }

    /// The name of the family's own slicer, for messages that are about the format.
    pub fn slicer_name(self) -> &'static str {
        match self {
            Self::Bambu => "Bambu Studio",
            Self::Prusa => "PrusaSlicer",
        }
    }
}

impl SlicerKind {
    pub fn display_name(self) -> &'static str {
        match self {
            Self::BambuStudio => "Bambu Studio",
            Self::OrcaSlicer => "OrcaSlicer",
            Self::CrealityPrint => "Creality Print",
            Self::FlashStudio => "Flash Studio",
            Self::PrusaSlicer => "PrusaSlicer",
            Self::PrusaSlicer3 => "PrusaSlicer 3",
        }
    }

    pub fn family(self) -> Family {
        match self {
            Self::BambuStudio | Self::OrcaSlicer | Self::CrealityPrint | Self::FlashStudio => Family::Bambu,
            Self::PrusaSlicer | Self::PrusaSlicer3 => Family::Prusa,
        }
    }

    /// Every slicer, in the order they are offered.
    pub const ALL: [Self; 6] =
        [Self::BambuStudio, Self::OrcaSlicer, Self::CrealityPrint, Self::FlashStudio, Self::PrusaSlicer, Self::PrusaSlicer3];

    /// The slicer with this [`SlicerKind::id`].
    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.id() == id)
    }

    /// OrcaSlicer and the slicers built on it: system presets from many printer makers,
    /// filaments any printer may use, and printers people make themselves.
    pub fn is_orca(self) -> bool {
        matches!(self, Self::OrcaSlicer | Self::CrealityPrint | Self::FlashStudio)
    }

    /// Where the settings folder is, under the OS config directory.
    pub fn folder_name(self) -> &'static str {
        match self {
            Self::BambuStudio => "BambuStudio",
            Self::OrcaSlicer => "OrcaSlicer",
            // Inside it is a folder per version, such as `7.3`, which holds the settings.
            Self::CrealityPrint => "Creality/Creality Print",
            Self::FlashStudio => "Orca-Flashforge",
            Self::PrusaSlicer => "PrusaSlicer",
            // What the previews of PrusaSlicer 3 use, so as to leave PrusaSlicer 2's alone.
            Self::PrusaSlicer3 => "PrusaSlicer3-dev",
        }
    }

    /// Other names the settings folder may go by, tried after [`SlicerKind::folder_name`].
    fn other_folder_names(self) -> &'static [&'static str] {
        match self {
            // A guess at what the finished PrusaSlicer 3 will call it.
            Self::PrusaSlicer3 => &["PrusaSlicer3"],
            _ => &[],
        }
    }

    /// The slicer's own settings file inside its settings folder.
    pub fn conf_file(self) -> &'static str {
        match self {
            Self::BambuStudio => "BambuStudio.conf",
            Self::OrcaSlicer => "OrcaSlicer.conf",
            Self::CrealityPrint => "Creality.conf",
            Self::FlashStudio => "Orca-Flashforge.conf",
            Self::PrusaSlicer => "PrusaSlicer.ini",
            Self::PrusaSlicer3 => "shared_runtime/PrusaSlicer.json",
        }
    }

    /// The settings folder is one of several inside [`SlicerKind::folder_name`], named for the version.
    fn versioned(self) -> bool {
        self == Self::CrealityPrint
    }

    /// Stable identifier used in the install manifest.
    pub fn id(self) -> &'static str {
        match self {
            Self::BambuStudio => "bambu-studio",
            Self::OrcaSlicer => "orca-slicer",
            Self::CrealityPrint => "creality-print",
            Self::FlashStudio => "flash-studio",
            Self::PrusaSlicer => "prusa-slicer",
            Self::PrusaSlicer3 => "prusa-slicer-3",
        }
    }

    /// The name people's shared profiles and results are filed under. PrusaSlicer 3 takes
    /// the same settings as PrusaSlicer, so what worked in one is offered in the other.
    pub fn shared_id(self) -> &'static str {
        match self {
            Self::PrusaSlicer3 => Self::PrusaSlicer.id(),
            other => other.id(),
        }
    }

    /// The application id its Flatpak is published under, which names its folder in
    /// `~/.var/app`. None for a slicer with no Flatpak.
    fn flatpak_id(self) -> Option<&'static str> {
        match self {
            Self::BambuStudio => Some("com.bambulab.BambuStudio"),
            Self::OrcaSlicer => Some("io.github.softfever.OrcaSlicer"),
            Self::PrusaSlicer | Self::PrusaSlicer3 => Some("com.prusa3d.PrusaSlicer"),
            Self::CrealityPrint | Self::FlashStudio => None,
        }
    }

    /// Executable names, lowercase, without extension.
    fn process_names(self) -> &'static [&'static str] {
        match self {
            Self::BambuStudio => &["bambustudio", "bambu-studio", "bambu studio"],
            Self::OrcaSlicer => &["orcaslicer", "orca-slicer", "orca slicer"],
            Self::CrealityPrint => &["crealityprint", "creality print", "creality_print", "creality-print"],
            Self::FlashStudio => &["flash studio", "flashstudio", "flash-studio", "orca-flashforge", "orca_flashforge"],
            // Both PrusaSlicers run under one name, so either being open counts for both.
            Self::PrusaSlicer | Self::PrusaSlicer3 => &["prusaslicer", "prusa-slicer", "prusa slicer"],
        }
    }
}

/// What the tool reads from the slicer's own settings file (`<Slicer>.conf` or `PrusaSlicer.ini`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AppConf {
    /// `app.preset_folder`: the signed-in account id, or `default`.
    pub preset_folder: String,
    /// `app.sync_user_preset`: user presets are uploaded to the vendor's cloud.
    pub sync_user_preset: bool,
    /// `presets.machine`: the machine preset currently selected.
    pub selected_machine: Option<String>,
    /// `models`: printer models added to the slicer, with their enabled nozzle sizes.
    pub models: Vec<ConfiguredModel>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfiguredModel {
    pub model: String,
    pub nozzles: Vec<String>,
}

impl AppConf {
    /// The account id, or `None` when signed out.
    pub fn user_id(&self) -> Option<&str> {
        match self.preset_folder.as_str() {
            "" | SIGNED_OUT_FOLDER => None,
            id => Some(id),
        }
    }

    /// New user presets will be uploaded to the cloud at the slicer's next start.
    pub fn uploads_new_presets(&self) -> bool {
        self.sync_user_preset && self.user_id().is_some()
    }

    fn parse(text: &str) -> serde_json::Result<Self> {
        // The file is JSON, sometimes followed by a checksum comment line.
        let json = text.rfind('}').map_or(text, |end| &text[..=end]);
        let root: Value = serde_json::from_str(json)?;

        let app = &root["app"];
        let preset_folder = match &app["preset_folder"] {
            Value::String(s) => s.clone(),
            Value::Number(n) => n.to_string(),
            _ => String::new(),
        };
        let sync_user_preset = match &app["sync_user_preset"] {
            Value::Bool(b) => *b,
            Value::String(s) => s == "true",
            _ => false,
        };
        let selected_machine = root["presets"]["machine"].as_str().map(str::to_string);
        let models = root["models"]
            .as_array()
            .map(|models| {
                models
                    .iter()
                    .filter_map(|entry| {
                        Some(ConfiguredModel {
                            model: entry["model"].as_str()?.to_string(),
                            nozzles: entry["nozzle_diameter"]
                                .as_str()
                                .unwrap_or_default()
                                .split(';')
                                .filter(|n| !n.is_empty())
                                .map(str::to_string)
                                .collect(),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();

        Ok(Self { preset_folder, sync_user_preset, selected_machine, models })
    }
}

/// A printer/nozzle preset a filament profile can target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrinterPreset {
    /// System machine preset name, the value for `compatible_printers`.
    pub name: String,
    pub model: String,
    pub nozzle: String,
    /// Currently selected in the slicer.
    pub selected: bool,
}

/// An existing user filament profile found in the slicer's folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserFilament {
    pub name: String,
    pub filament_id: Option<String>,
    pub is_root: bool,
    pub path: PathBuf,
}

impl UserFilament {
    pub fn alias(&self) -> &str {
        preset_alias(&self.name)
    }
}

#[derive(Debug, Clone)]
pub struct Slicer {
    pub kind: SlicerKind,
    pub config_dir: PathBuf,
}

impl Slicer {
    const PRUSA3: SlicerKind = SlicerKind::PrusaSlicer3;

    /// The slicer's config folder in its standard location for this OS:
    /// `%AppData%\<Name>`, `~/Library/Application Support/<Name>` or `~/.config/<Name>`.
    /// On Linux a Flatpak or Snap install keeps its own, which is used when the standard one is absent.
    pub fn detect(kind: SlicerKind) -> Result<Self> {
        let base = directories::BaseDirs::new()
            .ok_or_else(|| Error::Other("could not determine the home directory".into()))?;
        let standard = Self::under(kind, &base.config_dir().join(kind.folder_name())).or_else(|missing| {
            let others = kind.other_folder_names().iter();
            others.filter_map(|name| Self::under(kind, &base.config_dir().join(name)).ok()).next().ok_or(missing)
        });
        if standard.is_ok() || !cfg!(target_os = "linux") {
            return standard;
        }
        // Report the standard place when it is in none of them: it is where people look first.
        Self::sandboxed(kind, base.home_dir()).or(standard)
    }

    /// The settings folder of a slicer installed as a Flatpak or a Snap, each of which keeps
    /// an app's settings in a folder of its own under the home folder. The Flatpak Toona
    /// knows the slicer by is tried first; after it, any app that has the slicer's folder,
    /// since a slicer's Flatpak can be published under more than one name.
    fn sandboxed(kind: SlicerKind, home: &Path) -> Result<Self> {
        let names = || std::iter::once(kind.folder_name()).chain(kind.other_folder_names().iter().copied());
        let apps = |within: &Path| -> Vec<PathBuf> {
            let mut found: Vec<PathBuf> = fs::read_dir(within)
                .map(|entries| entries.flatten().map(|entry| entry.path()).filter(|path| path.is_dir()).collect())
                .unwrap_or_default();
            found.sort();
            found
        };
        let flatpaks = home.join(".var/app");
        let known = kind.flatpak_id().map(|id| flatpaks.join(id));
        let mut places: Vec<PathBuf> = known.iter().cloned().chain(apps(&flatpaks)).map(|app| app.join("config")).collect();
        places.extend(apps(&home.join("snap")).into_iter().map(|app| app.join("current/.config")));
        places
            .iter()
            .flat_map(|place| names().map(move |name| place.join(name)))
            .find_map(|folder| Self::under(kind, &folder).ok())
            .ok_or_else(|| Error::SlicerNotFound { slicer: kind.display_name(), path: flatpaks })
    }

    /// The settings folder at `folder`, or for a slicer that keeps one per version, the
    /// newest of those inside it.
    fn under(kind: SlicerKind, folder: &Path) -> Result<Self> {
        if !kind.versioned() {
            return Self::at(kind, folder);
        }
        let version = |path: &Path| -> Vec<u32> {
            let name = path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
            name.split('.').map(|part| part.parse().unwrap_or(0)).collect()
        };
        let mut versions: Vec<PathBuf> = fs::read_dir(folder)
            .map(|entries| entries.flatten().map(|entry| entry.path()).filter(|path| path.is_dir()).collect())
            .unwrap_or_default();
        versions.sort_by_key(|path| std::cmp::Reverse(version(path)));
        versions
            .into_iter()
            .find_map(|path| Self::at(kind, path).ok())
            .ok_or_else(|| Error::SlicerNotFound { slicer: kind.display_name(), path: folder.to_path_buf() })
    }

    /// The standard place [`Slicer::detect`] looks first, whether or not the slicer is there.
    pub fn usual_place(kind: SlicerKind) -> Option<PathBuf> {
        Some(directories::BaseDirs::new()?.config_dir().join(kind.folder_name()))
    }

    /// The config folder a person pointed at. They may have picked the folder itself, the
    /// one above it, or one inside it such as `system` or `user`; each is tried in turn.
    pub fn in_folder(kind: SlicerKind, picked: &Path) -> Result<Self> {
        let named = picked.join(kind.folder_name());
        let above = picked.parent().map(Path::to_path_buf);
        [Some(picked.to_path_buf()), Some(named), above]
            .into_iter()
            .flatten()
            .find_map(|folder| Self::at(kind, &folder).or_else(|_| Self::under(kind, &folder)).ok())
            .ok_or_else(|| Error::SlicerNotFound { slicer: kind.display_name(), path: picked.to_path_buf() })
    }

    /// A slicer config folder at an explicit path.
    pub fn at(kind: SlicerKind, config_dir: impl Into<PathBuf>) -> Result<Self> {
        let config_dir = config_dir.into();
        let marker = match kind {
            SlicerKind::PrusaSlicer3 => config_dir.join("presets"),
            _ if kind.family() == Family::Prusa => config_dir.join("PrusaSlicer.ini"),
            _ => config_dir.join("system"),
        };
        // The slicers built on OrcaSlicer all have a `system` folder, so each is also told
        // by its own settings file: one's folder is not another's.
        let own = kind.family() == Family::Prusa || !config_dir.join("system").exists() || Self::conf_belongs(kind, &config_dir);
        if !marker.exists() || !own {
            return Err(Error::SlicerNotFound { slicer: kind.display_name(), path: config_dir });
        }
        Ok(Self { kind, config_dir })
    }

    pub fn conf_path(&self) -> PathBuf {
        self.config_dir.join(self.kind.conf_file())
    }

    /// Whether a folder with a `system` folder in it is this slicer's and not a relative's.
    /// A folder with no settings file from any of them yet is taken on trust.
    fn conf_belongs(kind: SlicerKind, config_dir: &Path) -> bool {
        let has = |other: SlicerKind| config_dir.join(other.conf_file()).exists();
        has(kind) || !SlicerKind::ALL.into_iter().any(has)
    }

    pub fn conf(&self) -> Result<AppConf> {
        // PrusaSlicer 3 keeps nothing there the tool goes by: its printers are files of their own.
        if self.kind == Self::PRUSA3 {
            return Ok(AppConf::default());
        }
        let path = self.conf_path();
        let text = fs::read_to_string(&path).map_err(Error::read(&path))?;
        match self.kind.family() {
            Family::Bambu => AppConf::parse(&text).map_err(Error::json(&path)),
            Family::Prusa => Ok(crate::prusa::parse_app_conf(&text)),
        }
    }

    /// `system/BBL`: the Bambu Lab system presets.
    pub fn system_vendor_dir(&self) -> PathBuf {
        self.config_dir.join("system").join("BBL")
    }

    pub fn system_library(&self) -> Result<SystemLibrary> {
        match self.kind.family() {
            Family::Bambu if self.kind.is_orca() => {
                SystemLibrary::load_orca(&self.config_dir.join("system"), Some(&self.user_machine_dir()))
            }
            Family::Bambu => SystemLibrary::load(&self.system_vendor_dir()),
            Family::Prusa if self.kind == Self::PRUSA3 => SystemLibrary::load_prusa3(&self.config_dir),
            Family::Prusa => SystemLibrary::load_prusa(&self.config_dir),
        }
    }

    /// Where the active account's own printer presets are: `user/<preset_folder>/machine`.
    fn user_machine_dir(&self) -> PathBuf {
        let folder = self.conf().map(|conf| conf.preset_folder).unwrap_or_default();
        let folder = if folder.is_empty() { SIGNED_OUT_FOLDER.to_string() } else { folder };
        self.user_root().join(folder).join("machine")
    }

    /// When the presets [`Slicer::system_library`] reads last changed, as far as that can
    /// be told cheaply. A library loaded before this moved on is out of date.
    pub fn library_stamp(&self) -> Option<std::time::SystemTime> {
        let folders: &[&str] = match self.kind.family() {
            Family::Bambu => &["system"],
            // The user's own printer presets are part of what PrusaSlicer filaments are matched to.
            Family::Prusa if self.kind == Self::PRUSA3 => &["presets/local", "physical_printer"],
            Family::Prusa => &["vendor", "printer"],
        };
        let mut folders: Vec<PathBuf> = folders.iter().map(|folder| self.config_dir.join(folder)).collect();
        if self.kind == Self::PRUSA3 {
            // A printer's nozzle is changed inside its file, which leaves the folder's time as it was.
            let printers = fs::read_dir(self.config_dir.join("physical_printer"));
            folders.extend(printers.into_iter().flatten().flatten().map(|entry| entry.path()));
        }
        if self.kind.is_orca() {
            // And of what OrcaSlicer's are: a printer made with "Create Printer" is kept in `base`.
            let machines = self.user_machine_dir();
            folders.extend([machines.join("base"), machines]);
        }
        folders.iter().filter_map(|folder| fs::metadata(folder).ok()?.modified().ok()).max()
    }

    /// The folder the user's own presets live in, which is what gets backed up:
    /// `user/` with every account's presets, or PrusaSlicer's `filament/`.
    pub fn user_root(&self) -> PathBuf {
        match self.kind.family() {
            Family::Bambu => self.config_dir.join("user"),
            Family::Prusa if self.kind == Self::PRUSA3 => self.config_dir.join("presets").join("user"),
            Family::Prusa => self.config_dir.join("filament"),
        }
    }

    /// Names of the folders under `user/`.
    pub fn user_folders(&self) -> Result<Vec<String>> {
        let root = self.user_root();
        let mut names = Vec::new();
        if root.is_dir() {
            for entry in fs::read_dir(&root).map_err(Error::read(&root))? {
                let entry = entry.map_err(Error::read(&root))?;
                if entry.path().is_dir() {
                    names.push(entry.file_name().to_string_lossy().into_owned());
                }
            }
        }
        names.sort();
        Ok(names)
    }

    /// Where the filaments the tool writes go: `user/<preset_folder>/filament/base`, the
    /// home of root filament profiles, or PrusaSlicer's `filament/`.
    pub fn custom_filament_dir(&self, conf: &AppConf) -> PathBuf {
        if self.kind.family() == Family::Prusa {
            return self.user_root();
        }
        let folder = if conf.preset_folder.is_empty() { SIGNED_OUT_FOLDER } else { &conf.preset_folder };
        self.user_root().join(folder).join("filament").join("base")
    }

    /// Printer/nozzle presets for the models added to the slicer.
    pub fn printers(&self, conf: &AppConf, library: &SystemLibrary) -> Vec<PrinterPreset> {
        let mut printers: Vec<PrinterPreset> = library
            .machines()
            .iter()
            .filter(|machine| {
                // A printer preset the user made themselves is set up by being there.
                machine.user
                    || conf.models.iter().any(|m| m.model == machine.model_id && m.nozzles.contains(&machine.nozzle))
            })
            .map(|machine| PrinterPreset {
                name: machine.name.clone(),
                model: machine.model.clone(),
                nozzle: machine.nozzle.clone(),
                selected: conf.selected_machine.as_deref() == Some(machine.name.as_str()),
            })
            .collect();
        printers.sort_by(|a, b| b.selected.cmp(&a.selected).then_with(|| a.name.cmp(&b.name)));
        printers
    }

    /// User filament profiles of the active account, both inherited and root ones.
    pub fn user_filaments(&self, conf: &AppConf) -> Result<Vec<UserFilament>> {
        let base_dir = self.custom_filament_dir(conf);
        if self.kind == Self::PRUSA3 {
            // A file per filament, in a folder per vendor. All of them are the user's own.
            let found = crate::prusa3::user_files(&base_dir);
            return Ok(found.into_iter().map(|(name, path)| UserFilament { name, filament_id: None, is_root: true, path }).collect());
        }
        if self.kind.family() == Family::Prusa {
            // One flat file per filament, named after it. All of them are the user's own.
            let mut found = Vec::new();
            if base_dir.is_dir() {
                for entry in fs::read_dir(&base_dir).map_err(Error::read(&base_dir))? {
                    let path = entry.map_err(Error::read(&base_dir))?.path();
                    if !path.is_file() || path.extension().is_none_or(|ext| ext != "ini") {
                        continue;
                    }
                    let Some(name) = path.file_stem().map(|stem| stem.to_string_lossy().into_owned()) else { continue };
                    found.push(UserFilament { name, filament_id: None, is_root: true, path });
                }
            }
            found.sort_by(|a, b| a.name.cmp(&b.name));
            return Ok(found);
        }
        let mut found = Vec::new();
        for dir in [base_dir.parent().map(Path::to_path_buf), Some(base_dir.clone())].into_iter().flatten() {
            if !dir.is_dir() {
                continue;
            }
            for entry in fs::read_dir(&dir).map_err(Error::read(&dir))? {
                let path = entry.map_err(Error::read(&dir))?.path();
                if path.extension().is_none_or(|ext| ext != "json") {
                    continue;
                }
                // Unreadable files are the slicer's business; skip rather than fail.
                let Ok(text) = fs::read_to_string(&path) else { continue };
                let Ok(json) = serde_json::from_str::<Value>(&text) else { continue };
                let Some(name) = json["name"].as_str() else { continue };
                found.push(UserFilament {
                    name: name.to_string(),
                    filament_id: json["filament_id"].as_str().map(str::to_string),
                    is_root: json["inherits"].as_str().is_none_or(str::is_empty),
                    path,
                });
            }
        }
        found.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(found)
    }

    /// Reads the `.info` next to a profile, if there is one.
    pub fn preset_info(profile_path: &Path) -> Option<PresetInfo> {
        fs::read_to_string(profile_path.with_extension("info")).ok().map(|text| PresetInfo::parse(&text))
    }

    /// Whether the slicer's main process is running. Fails if processes cannot be
    /// listed, so that callers do not write on a guess.
    pub fn is_running(&self) -> Result<bool> {
        let mut system = System::new()
            .map_err(|e| Error::Other(format!("could not list running processes: {e}")))?;
        system.refresh_processes(ProcessesToUpdate::All, true);
        Ok(system.processes().values().any(|process| {
            let name = process.name().to_string_lossy().to_lowercase();
            let exe_stem = process
                .exe()
                .and_then(Path::file_stem)
                .map(|stem| stem.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            let name = name.trim_end_matches(".exe");
            self.kind.process_names().iter().any(|known| name == *known || exe_stem == *known)
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_flatpak_or_snap_is_found_whatever_name_it_is_published_under() {
        let settings = |folder: PathBuf| {
            fs::create_dir_all(folder.join("system")).unwrap();
            folder
        };
        // A Flatpak under a name Toona has not heard of.
        let home = tempfile::tempdir().unwrap();
        let renamed = settings(home.path().join(".var/app/com.example.OrcaSlicer/config/OrcaSlicer"));
        assert_eq!(Slicer::sandboxed(SlicerKind::OrcaSlicer, home.path()).unwrap().config_dir, renamed);
        // The one it knows comes first.
        let known = settings(home.path().join(".var/app/io.github.softfever.OrcaSlicer/config/OrcaSlicer"));
        assert_eq!(Slicer::sandboxed(SlicerKind::OrcaSlicer, home.path()).unwrap().config_dir, known);
        // Another slicer's Flatpak is not this one's.
        assert!(Slicer::sandboxed(SlicerKind::BambuStudio, home.path()).is_err());

        let home = tempfile::tempdir().unwrap();
        let snap = settings(home.path().join("snap/bambu-studio/current/.config/BambuStudio"));
        assert_eq!(Slicer::sandboxed(SlicerKind::BambuStudio, home.path()).unwrap().config_dir, snap);
    }

    #[test]
    fn a_picked_folder_may_be_the_settings_folder_the_one_above_or_one_inside() {
        let temp = tempfile::tempdir().unwrap();
        let orca = temp.path().join("Portable").join("OrcaSlicer");
        fs::create_dir_all(orca.join("system")).unwrap();
        fs::create_dir_all(orca.join("user")).unwrap();
        for picked in [orca.clone(), temp.path().join("Portable"), orca.join("system"), orca.join("user")] {
            let found = Slicer::in_folder(SlicerKind::OrcaSlicer, &picked).unwrap();
            assert_eq!(found.config_dir, orca, "picked {}", picked.display());
        }

        let prusa = temp.path().join("PrusaSlicer");
        fs::create_dir_all(prusa.join("filament")).unwrap();
        fs::write(prusa.join("PrusaSlicer.ini"), "").unwrap();
        assert_eq!(Slicer::in_folder(SlicerKind::PrusaSlicer, &prusa.join("filament")).unwrap().config_dir, prusa);

        // Somewhere with no slicer settings is refused, and names the folder that was picked.
        let empty = temp.path().join("Documents");
        fs::create_dir_all(&empty).unwrap();
        match Slicer::in_folder(SlicerKind::OrcaSlicer, &empty) {
            Err(Error::SlicerNotFound { path, .. }) => assert_eq!(path, empty),
            other => panic!("expected the folder to be refused, got {other:?}"),
        }
        // One slicer's folder is not another's.
        assert!(Slicer::in_folder(SlicerKind::PrusaSlicer, &orca).is_err());
    }

    #[test]
    fn slicers_built_on_orcaslicer_are_told_apart_and_creality_print_is_found_by_version() {
        let temp = tempfile::tempdir().unwrap();
        let folder = |path: &Path, conf: &str| {
            fs::create_dir_all(path.join("system")).unwrap();
            fs::write(path.join(conf), "{}").unwrap();
        };
        // Creality Print keeps a settings folder per version; the newest one counts,
        // by number and not by spelling, and a folder left without settings is passed over.
        let creality = temp.path().join("Creality").join("Creality Print");
        folder(&creality.join("6.0"), "Creality.conf");
        folder(&creality.join("7.3"), "Creality.conf");
        folder(&creality.join("7.10"), "Creality.conf");
        fs::create_dir_all(creality.join("8.0")).unwrap();
        for picked in [creality.clone(), creality.join("7.10"), creality.join("7.10").join("user")] {
            let found = Slicer::in_folder(SlicerKind::CrealityPrint, &picked).unwrap();
            assert_eq!(found.config_dir, creality.join("7.10"), "picked {}", picked.display());
        }
        assert_eq!(Slicer::in_folder(SlicerKind::CrealityPrint, &creality.join("6.0")).unwrap().config_dir, creality.join("6.0"));
        assert_eq!(Slicer::at(SlicerKind::CrealityPrint, creality.join("7.3")).unwrap().conf_path(), creality.join("7.3").join("Creality.conf"));

        let flash = temp.path().join("Orca-Flashforge");
        folder(&flash, "Orca-Flashforge.conf");
        assert_eq!(Slicer::in_folder(SlicerKind::FlashStudio, &flash).unwrap().conf_path(), flash.join("Orca-Flashforge.conf"));

        // They all have a `system` folder, so each is known by its own settings file.
        assert!(Slicer::in_folder(SlicerKind::OrcaSlicer, &flash).is_err());
        assert!(Slicer::in_folder(SlicerKind::FlashStudio, &creality.join("7.3")).is_err());
        assert!(Slicer::in_folder(SlicerKind::BambuStudio, &creality).is_err());
        assert!(SlicerKind::CrealityPrint.is_orca() && SlicerKind::FlashStudio.is_orca() && !SlicerKind::BambuStudio.is_orca());
        assert_eq!(SlicerKind::from_id("creality-print"), Some(SlicerKind::CrealityPrint));
        assert_eq!(SlicerKind::from_id("flash-studio"), Some(SlicerKind::FlashStudio));
    }
}
