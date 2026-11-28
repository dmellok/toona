//! The Open Filament Database (https://openfilamentdatabase.org, MIT), downloaded
//! from its daily GitHub release and cached locally.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};

pub const DATASET_URL: &str =
    "https://github.com/OpenFilamentCollective/open-filament-database/releases/latest/download/all.json.gz";
const CACHE_FILE: &str = "open-filament-database.json";
/// Filaments Toona lists that the database does not have yet, in the database's own format.
/// `TOONA_API` names another server, as it does for shared profiles.
const EXTRA_PATH: &str = "/catalogue/extra";
const DEFAULT_API: &str = "https://api.toona.wiki";
const EXTRA_CACHE_FILE: &str = "toona-filaments.json";
/// Short, because the catalogue is complete enough to use without them.
const EXTRA_TIMEOUT: Duration = Duration::from_secs(15);
const USER_AGENT: &str = concat!("toona/", env!("CARGO_PKG_VERSION"));
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(120);

/// When to download the dataset.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refresh {
    /// Use the cache; download only if there is none.
    IfMissing,
    /// Download if the cache is older than this; fall back to the cache if that fails.
    IfOlderThan(Duration),
    /// Always download.
    Force,
}

// The dataset as published. Only the fields the tool uses are declared.

/// How a material is printed. The database defines both; today it only lists filament.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum MaterialClass {
    /// Filament, for FDM printers.
    #[default]
    #[serde(rename = "FFF")]
    Filament,
    /// Resin, for SLA printers. No supported slicer takes resin profiles yet.
    #[serde(rename = "SLA")]
    Resin,
}

impl MaterialClass {
    pub fn label(self) -> &'static str {
        match self {
            Self::Filament => "filament",
            Self::Resin => "resin",
        }
    }
}

#[derive(Debug, Deserialize)]
struct RawDataset {
    version: String,
    brands: Vec<RawBrand>,
    #[serde(default)]
    materials: Vec<RawMaterial>,
    filaments: Vec<RawFilament>,
    variants: Vec<RawVariant>,
    sizes: Vec<RawSize>,
}

#[derive(Debug, Deserialize)]
struct RawBrand {
    id: String,
    name: String,
    slug: String,
}

#[derive(Debug, Deserialize)]
struct RawMaterial {
    id: String,
    #[serde(default)]
    material_class: MaterialClass,
}

#[derive(Debug, Deserialize)]
struct RawFilament {
    material_id: Option<String>,
    id: String,
    name: String,
    slug: String,
    brand_id: String,
    material: String,
    density: Option<f64>,
    min_print_temperature: Option<f64>,
    max_print_temperature: Option<f64>,
    min_bed_temperature: Option<f64>,
    max_bed_temperature: Option<f64>,
    max_volumetric_speed: Option<f64>,
    #[serde(default)]
    discontinued: bool,
    #[serde(default)]
    slicer_settings: HashMap<String, serde_json::Value>,
}

#[derive(Debug, Deserialize)]
struct RawVariant {
    id: String,
    name: String,
    slug: String,
    filament_id: String,
    color_hex: Option<String>,
    #[serde(default)]
    color_hexes: Vec<String>,
    #[serde(default)]
    traits: HashMap<String, bool>,
}

#[derive(Debug, Deserialize)]
struct RawSize {
    variant_id: String,
    diameter: Option<f64>,
    /// Retail barcode. Published as a string, but tolerate a bare number.
    gtin: Option<serde_json::Value>,
    barcode_identifier: Option<serde_json::Value>,
}

/// One colour of a filament.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Variant {
    pub name: String,
    pub slug: String,
    /// `#RRGGBB`, when the database has one.
    pub color_hex: Option<String>,
    /// Every colour of a filament that has more than one, in the database's order, each
    /// `#RRGGBB`. Empty for a filament of one colour.
    pub color_hexes: Vec<String>,
    /// The colours run into each other along the filament, rather than lying side by side in it.
    pub gradual: bool,
    /// Retail barcodes (GTIN/EAN/UPC digits) of the spools sold in this colour.
    pub barcodes: Vec<String>,
}

/// One colour of one filament, found by its barcode.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BarcodeMatch<'a> {
    pub filament: &'a CatalogueFilament,
    pub variant: &'a Variant,
}

/// Recommended temperatures some entries carry beyond the min/max range.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize)]
pub struct RecommendedTemps {
    pub nozzle: Option<f64>,
    pub first_layer_nozzle: Option<f64>,
    pub bed: Option<f64>,
    pub first_layer_bed: Option<f64>,
}

/// A filament product line of one brand, with its colours.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CatalogueFilament {
    /// `<brand slug>/<material>/<filament slug>`, unique in the dataset.
    pub key: String,
    pub brand: String,
    pub name: String,
    pub material: String,
    /// Filament or resin.
    pub class: MaterialClass,
    pub density: Option<f64>,
    pub min_print_temperature: Option<f64>,
    pub max_print_temperature: Option<f64>,
    pub min_bed_temperature: Option<f64>,
    pub max_bed_temperature: Option<f64>,
    pub max_volumetric_speed: Option<f64>,
    pub recommended: RecommendedTemps,
    pub discontinued: bool,
    /// Diameters the filament is sold in, in mm, ascending.
    pub diameters: Vec<f64>,
    /// Names of ready-made profiles for this product in a slicer's own library,
    /// keyed by slicer (`bambustudio`, `orcaslicer`, …).
    pub slicer_profiles: BTreeMap<String, String>,
    /// Traits set on any of its colours (`silk`, `matte`, `contains_carbon_fiber`, …).
    pub traits: BTreeSet<String>,
    pub variants: Vec<Variant>,
    /// Listed by Toona's maintainers, not by the Open Filament Database.
    pub added_by_toona: bool,
    /// Added on this computer by the person using it. Nobody else has it.
    pub added_by_you: bool,
}

/// A filament someone adds themselves because the catalogue lacks it. Kept on their
/// computer, and offered to everyone only if they choose to suggest it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct OwnFilament {
    pub brand: String,
    pub material: String,
    pub name: String,
    #[serde(default)]
    pub nozzle_min: Option<f64>,
    #[serde(default)]
    pub nozzle_max: Option<f64>,
    #[serde(default)]
    pub bed_min: Option<f64>,
    #[serde(default)]
    pub bed_max: Option<f64>,
    #[serde(default)]
    pub density: Option<f64>,
    #[serde(default)]
    pub max_volumetric_speed: Option<f64>,
    #[serde(default)]
    pub colours: Vec<OwnColour>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct OwnColour {
    pub name: String,
    #[serde(default)]
    pub hex: Option<String>,
}

/// A name as the database slugs it: lower case, with underscores for everything else.
pub fn slug(name: &str) -> String {
    let mut out = String::new();
    for ch in name.to_lowercase().replace('+', " plus ").chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch);
        } else if !out.ends_with('_') {
            out.push('_');
        }
    }
    out.trim_matches('_').to_string()
}

impl OwnFilament {
    /// How the catalogue names it: brand slug, material, filament slug.
    pub fn key(&self) -> String {
        format!("{}/{}/{}", slug(&self.brand), self.material, slug(&self.name))
    }

    /// Tidies what was typed and says, in a plain sentence, what is wrong with it if anything is.
    pub fn tidy(&mut self) -> std::result::Result<(), String> {
        let squeeze = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
        self.brand = squeeze(&self.brand);
        self.name = squeeze(&self.name);
        self.material = squeeze(&self.material).to_uppercase();
        if slug(&self.brand).is_empty() {
            return Err("Give the brand.".into());
        }
        if slug(&self.name).is_empty() {
            return Err("Give the filament's name.".into());
        }
        if self.brand.chars().count() > 60 || self.name.chars().count() > 80 {
            return Err("The brand or name is too long.".into());
        }
        if !(2..=8).contains(&self.material.len()) || !self.material.chars().all(|ch| ch.is_ascii_alphanumeric()) {
            return Err("Choose the material, such as PLA or PETG.".into());
        }
        let within = |value: Option<f64>, low: f64, high: f64| value.is_none_or(|v| v.is_finite() && (low..=high).contains(&v));
        if !within(self.nozzle_min, 100.0, 500.0) || !within(self.nozzle_max, 100.0, 500.0) {
            return Err("Nozzle temperatures should be between 100 and 500 °C.".into());
        }
        if !within(self.bed_min, 0.0, 200.0) || !within(self.bed_max, 0.0, 200.0) {
            return Err("Bed temperatures should be between 0 and 200 °C.".into());
        }
        if !within(self.density, 0.5, 10.0) || !within(self.max_volumetric_speed, 0.5, 100.0) {
            return Err("The density or flow is outside what a filament can have.".into());
        }
        // One temperature given means both ends of the range.
        (self.nozzle_min, self.nozzle_max) = (self.nozzle_min.or(self.nozzle_max), self.nozzle_max.or(self.nozzle_min));
        (self.bed_min, self.bed_max) = (self.bed_min.or(self.bed_max), self.bed_max.or(self.bed_min));
        if self.nozzle_min > self.nozzle_max || self.bed_min > self.bed_max {
            return Err("A lowest temperature is above its highest.".into());
        }
        let mut seen = BTreeSet::new();
        let mut colours = Vec::new();
        for colour in &self.colours {
            let name = squeeze(&colour.name);
            let hex = colour.hex.as_deref().filter(|hex| !hex.trim().is_empty());
            let name = if name.is_empty() { hex.map(str::to_string).unwrap_or_default() } else { name };
            if slug(&name).is_empty() || !seen.insert(slug(&name)) {
                continue;
            }
            let hex = match hex {
                Some(hex) => Some(normalize_hex(hex).ok_or_else(|| format!("The colour \"{name}\" needs six digits, like #1A2B3C."))?),
                None => None,
            };
            colours.push(OwnColour { name, hex });
        }
        self.colours = colours;
        Ok(())
    }

    fn into_filament(self) -> CatalogueFilament {
        let colours = if self.colours.is_empty() { vec![OwnColour { name: "Unspecified".into(), hex: None }] } else { self.colours.clone() };
        CatalogueFilament {
            key: self.key(),
            brand: self.brand,
            name: self.name,
            material: self.material,
            class: MaterialClass::Filament,
            density: self.density,
            min_print_temperature: self.nozzle_min,
            max_print_temperature: self.nozzle_max,
            min_bed_temperature: self.bed_min,
            max_bed_temperature: self.bed_max,
            max_volumetric_speed: self.max_volumetric_speed,
            recommended: RecommendedTemps::default(),
            discontinued: false,
            diameters: vec![1.75],
            slicer_profiles: BTreeMap::new(),
            traits: BTreeSet::new(),
            variants: colours
                .into_iter()
                .map(|colour| Variant {
                    slug: slug(&colour.name),
                    name: colour.name,
                    color_hex: colour.hex.as_deref().and_then(normalize_hex),
                    color_hexes: Vec::new(),
                    gradual: false,
                    barcodes: Vec::new(),
                })
                .collect(),
            added_by_toona: false,
            added_by_you: true,
        }
    }
}

impl CatalogueFilament {
    pub fn variant(&self, query: &str) -> Option<&Variant> {
        let wanted = query.trim().to_lowercase();
        self.variants
            .iter()
            .find(|v| v.slug.to_lowercase() == wanted || v.name.to_lowercase() == wanted)
    }

    /// Lowercase text the search matches against.
    fn haystack(&self) -> String {
        format!("{} {} {} {}", self.brand, self.name, self.material, self.key).to_lowercase()
    }
}

#[derive(Debug, Clone, Default)]
pub struct SearchFilter<'a> {
    /// Words that must all appear in the brand, name, material or key.
    pub query: &'a str,
    /// Part of the brand name, e.g. `esun` for "eSUN 3D".
    pub brand: Option<&'a str>,
    /// Exact material, e.g. `PETG`.
    pub material: Option<&'a str>,
    /// Only filament, or only resin.
    pub class: Option<MaterialClass>,
}

#[derive(Debug)]
pub struct Catalogue {
    pub version: String,
    /// Set when a refresh failed and the cached copy was used instead.
    pub warning: Option<String>,
    filaments: Vec<CatalogueFilament>,
}

impl Catalogue {
    /// Loads the dataset from `cache_dir`, downloading it according to `refresh`.
    pub fn load(cache_dir: &Path, refresh: Refresh) -> Result<Self> {
        let cache_path = cache_dir.join(CACHE_FILE);
        let wants_download = match refresh {
            Refresh::Force => true,
            Refresh::IfMissing => !cache_path.exists(),
            Refresh::IfOlderThan(max_age) => cache_age(&cache_path).is_none_or(|age| age > max_age),
        };

        let mut warning = None;
        if wants_download {
            match download(DATASET_URL, true, DOWNLOAD_TIMEOUT, &cache_path) {
                Ok(()) => {}
                // A stale cache is better than nothing unless a refresh was demanded.
                Err(error) if refresh != Refresh::Force && cache_path.exists() => {
                    warning = Some(format!("{error}; using the cached catalogue"));
                }
                Err(Error::Download(reason)) if !cache_path.exists() => {
                    return Err(Error::NoCatalogue(reason));
                }
                Err(error) => return Err(error),
            }
        }

        let bytes = fs::read(&cache_path).map_err(Error::read(&cache_path))?;
        let mut catalogue = Self::from_json(&bytes).map_err(Error::json(&cache_path))?;
        catalogue.warning = warning;

        // Toona's own additions ride along. They are never worth failing over: without
        // them, or with a stale copy of them, the catalogue is still the database's.
        let extra_path = cache_dir.join(EXTRA_CACHE_FILE);
        if wants_download || !extra_path.exists() {
            let api = std::env::var("TOONA_API").unwrap_or_else(|_| DEFAULT_API.to_string());
            let _ = download(&format!("{}{EXTRA_PATH}", api.trim_end_matches('/')), false, EXTRA_TIMEOUT, &extra_path);
        }
        if let Some(extra) = fs::read(&extra_path).ok().and_then(|bytes| Self::from_json(&bytes).ok()) {
            catalogue.add(extra);
        }
        Ok(catalogue)
    }

    /// Adds the filaments of `extra` that this catalogue does not already have, marked as
    /// Toona's own. One the database has since listed (same brand, material and name)
    /// gives way to the database's. Returns how many were added.
    pub fn add(&mut self, extra: Catalogue) -> usize {
        let mut filaments = extra.filaments;
        for filament in &mut filaments {
            filament.added_by_toona = true;
        }
        self.absorb(filaments)
    }

    /// Adds the filaments someone made themselves, where the catalogue has none like them.
    pub fn add_own(&mut self, own: Vec<OwnFilament>) -> usize {
        self.absorb(own.into_iter().map(OwnFilament::into_filament).collect())
    }

    /// Whether the catalogue already has a filament of this brand, material and name, or
    /// this key. `Some` names it.
    pub fn has_like(&self, own: &OwnFilament) -> Option<&CatalogueFilament> {
        let same = |text: &str| text.trim().to_lowercase();
        let key = own.key();
        self.filaments.iter().find(|f| {
            f.key == key || (same(&f.brand) == same(&own.brand) && same(&f.material) == same(&own.material) && same(&f.name) == same(&own.name))
        })
    }

    fn absorb(&mut self, extra: Vec<CatalogueFilament>) -> usize {
        let same = |text: &str| text.trim().to_lowercase();
        let keys: std::collections::HashSet<String> = self.filaments.iter().map(|f| f.key.clone()).collect();
        let named: std::collections::HashSet<(String, String, String)> =
            self.filaments.iter().map(|f| (same(&f.brand), same(&f.material), same(&f.name))).collect();
        // A brand the database already has keeps the database's spelling, so both sort together.
        let brands: HashMap<String, String> = self.filaments.iter().map(|f| (same(&f.brand), f.brand.clone())).collect();

        let before = self.filaments.len();
        for mut filament in extra {
            if keys.contains(&filament.key) || named.contains(&(same(&filament.brand), same(&filament.material), same(&filament.name))) {
                continue;
            }
            if let Some(spelling) = brands.get(&same(&filament.brand)) {
                filament.brand = spelling.clone();
            }
            self.filaments.push(filament);
        }
        self.filaments.sort_by(|a, b| a.key.cmp(&b.key));
        self.filaments.len() - before
    }

    /// Parses a dataset in the published `all.json` format.
    pub fn from_json(bytes: &[u8]) -> serde_json::Result<Self> {
        let raw: RawDataset = serde_json::from_slice(bytes)?;
        Ok(Self::from_raw(raw))
    }

    fn from_raw(raw: RawDataset) -> Self {
        let brands: HashMap<&str, &RawBrand> = raw.brands.iter().map(|b| (b.id.as_str(), b)).collect();

        let classes: HashMap<&str, MaterialClass> =
            raw.materials.iter().map(|m| (m.id.as_str(), m.material_class)).collect();

        let mut diameters_by_variant: HashMap<&str, Vec<f64>> = HashMap::new();
        for size in &raw.sizes {
            if let Some(diameter) = size.diameter {
                diameters_by_variant.entry(size.variant_id.as_str()).or_default().push(diameter);
            }
        }
        let mut barcodes_by_variant: HashMap<&str, Vec<String>> = HashMap::new();
        for size in &raw.sizes {
            for code in [&size.gtin, &size.barcode_identifier].into_iter().flatten() {
                let digits = match code {
                    serde_json::Value::String(text) => barcode_digits(text),
                    serde_json::Value::Number(number) => barcode_digits(&number.to_string()),
                    _ => None,
                };
                if let Some(digits) = digits {
                    let codes = barcodes_by_variant.entry(size.variant_id.as_str()).or_default();
                    if !codes.contains(&digits) {
                        codes.push(digits);
                    }
                }
            }
        }

        let mut variants_by_filament: HashMap<&str, Vec<&RawVariant>> = HashMap::new();
        for variant in &raw.variants {
            variants_by_filament.entry(variant.filament_id.as_str()).or_default().push(variant);
        }

        let mut filaments: Vec<CatalogueFilament> = raw
            .filaments
            .iter()
            .filter_map(|filament| {
                let brand = brands.get(filament.brand_id.as_str())?;
                let raw_variants = variants_by_filament.get(filament.id.as_str()).cloned().unwrap_or_default();

                let mut diameters: Vec<f64> = raw_variants
                    .iter()
                    .filter_map(|v| diameters_by_variant.get(v.id.as_str()))
                    .flatten()
                    .copied()
                    .collect();
                diameters.sort_by(f64::total_cmp);
                diameters.dedup();

                let traits = raw_variants
                    .iter()
                    .flat_map(|v| v.traits.iter().filter(|(_, on)| **on).map(|(name, _)| name.clone()))
                    .collect();

                let mut variants: Vec<Variant> = raw_variants
                    .iter()
                    .map(|v| Variant {
                        name: v.name.clone(),
                        slug: v.slug.clone(),
                        color_hex: v.color_hex.as_deref().and_then(normalize_hex),
                        color_hexes: {
                            let mut all: Vec<String> = v.color_hexes.iter().filter_map(|hex| normalize_hex(hex)).collect();
                            all.dedup();
                            if all.len() > 1 { all } else { Vec::new() }
                        },
                        gradual: v.traits.get("gradual_color_change").copied().unwrap_or(false),
                        barcodes: barcodes_by_variant.get(v.id.as_str()).cloned().unwrap_or_default(),
                    })
                    .collect();
                variants.sort_by(|a, b| a.name.cmp(&b.name));

                let generic = filament.slicer_settings.get("generic");
                let temp = |key: &str| generic.and_then(|g| g.get(key)).and_then(serde_json::Value::as_f64);

                Some(CatalogueFilament {
                    key: format!("{}/{}/{}", brand.slug, filament.material, filament.slug),
                    brand: brand.name.clone(),
                    name: filament.name.clone(),
                    material: filament.material.clone(),
                    class: filament
                        .material_id
                        .as_deref()
                        .and_then(|id| classes.get(id).copied())
                        .unwrap_or_default(),
                    density: filament.density,
                    min_print_temperature: filament.min_print_temperature,
                    max_print_temperature: filament.max_print_temperature,
                    min_bed_temperature: filament.min_bed_temperature,
                    max_bed_temperature: filament.max_bed_temperature,
                    max_volumetric_speed: filament.max_volumetric_speed,
                    recommended: RecommendedTemps {
                        nozzle: temp("nozzle_temp"),
                        first_layer_nozzle: temp("first_layer_nozzle_temp"),
                        bed: temp("bed_temp"),
                        first_layer_bed: temp("first_layer_bed_temp"),
                    },
                    discontinued: filament.discontinued,
                    slicer_profiles: filament
                        .slicer_settings
                        .iter()
                        .filter_map(|(slicer, settings)| {
                            let name = settings.get("profile_name")?.as_str()?;
                            Some((slicer.clone(), name.to_string()))
                        })
                        .collect(),
                    diameters,
                    traits,
                    variants,
                    added_by_toona: false,
                    added_by_you: false,
                })
            })
            .collect();
        filaments.sort_by(|a, b| a.key.cmp(&b.key));

        Self { version: raw.version, warning: None, filaments }
    }

    pub fn filaments(&self) -> &[CatalogueFilament] {
        &self.filaments
    }

    pub fn len(&self) -> usize {
        self.filaments.len()
    }

    pub fn is_empty(&self) -> bool {
        self.filaments.is_empty()
    }

    pub fn brands(&self) -> Vec<&str> {
        let set: BTreeSet<&str> = self.filaments.iter().map(|f| f.brand.as_str()).collect();
        set.into_iter().collect()
    }

    pub fn materials(&self) -> Vec<&str> {
        let set: BTreeSet<&str> = self.filaments.iter().map(|f| f.material.as_str()).collect();
        set.into_iter().collect()
    }

    pub fn search(&self, filter: &SearchFilter) -> Vec<&CatalogueFilament> {
        let words: Vec<String> = filter.query.split_whitespace().map(str::to_lowercase).collect();
        let brand = filter.brand.map(str::to_lowercase);
        let material = filter.material.map(str::to_lowercase);
        self.filaments
            .iter()
            .filter(|f| brand.as_ref().is_none_or(|b| f.brand.to_lowercase().contains(b.as_str())))
            .filter(|f| material.as_ref().is_none_or(|m| f.material.to_lowercase() == *m))
            .filter(|f| filter.class.is_none_or(|class| f.class == class))
            .filter(|f| {
                let haystack = f.haystack();
                words.iter().all(|word| haystack.contains(word))
            })
            .collect()
    }

    /// Every colour whose spool carries this barcode. Usually one; the database lists
    /// a few barcodes on more than one entry. Empty if `code` is not a barcode.
    pub fn find_barcode(&self, code: &str) -> Vec<BarcodeMatch<'_>> {
        let Some(wanted) = barcode_digits(code) else { return Vec::new() };
        // A 12-digit UPC is the same code as the 13-digit EAN with a leading zero.
        let wanted = wanted.trim_start_matches('0');
        self.filaments
            .iter()
            .flat_map(|filament| filament.variants.iter().map(move |variant| BarcodeMatch { filament, variant }))
            .filter(|m| m.variant.barcodes.iter().any(|code| code.trim_start_matches('0') == wanted))
            .collect()
    }

    /// Finds one filament by its key, or by a search query that matches exactly one.
    pub fn find(&self, query: &str) -> Result<&CatalogueFilament> {
        let wanted = query.trim().to_lowercase();
        if let Some(exact) = self.filaments.iter().find(|f| f.key.to_lowercase() == wanted) {
            return Ok(exact);
        }
        let matches = self.search(&SearchFilter { query, ..SearchFilter::default() });
        match matches.as_slice() {
            [] => Err(Error::FilamentNotFound(query.to_string())),
            [only] => Ok(only),
            many => Err(Error::Ambiguous {
                query: query.to_string(),
                candidates: many.iter().take(8).map(|f| f.key.clone()).collect(),
            }),
        }
    }
}

fn cache_age(path: &Path) -> Option<Duration> {
    let modified = fs::metadata(path).ok()?.modified().ok()?;
    SystemTime::now().duration_since(modified).ok()
}

/// Downloads a dataset to `cache_path`, replacing what is there only if it parses.
fn download(url: &str, gzipped: bool, timeout: Duration, cache_path: &Path) -> Result<()> {
    let failed = |error: &dyn std::fmt::Display| Error::Download(error.to_string());

    let client = reqwest::blocking::Client::builder()
        .user_agent(USER_AGENT)
        .timeout(timeout)
        .build()
        .map_err(|e| failed(&e))?;
    let response = client
        .get(url)
        .send()
        .and_then(reqwest::blocking::Response::error_for_status)
        .map_err(|e| failed(&e))?;
    let body = response.bytes().map_err(|e| failed(&e))?;

    let mut json = Vec::new();
    if gzipped {
        flate2::read::GzDecoder::new(body.as_ref()).read_to_end(&mut json).map_err(|e| failed(&e))?;
    } else {
        json.extend_from_slice(&body);
    }
    // Reject a broken download before it replaces a good cache.
    Catalogue::from_json(&json).map_err(|e| failed(&e))?;

    let dir = cache_path.parent().unwrap_or(Path::new("."));
    fs::create_dir_all(dir).map_err(Error::write(dir))?;
    let partial: PathBuf = cache_path.with_extension("partial");
    fs::write(&partial, &json).map_err(Error::write(&partial))?;
    fs::rename(&partial, cache_path).map_err(Error::write(cache_path))
}

/// The digits of a retail barcode as scanned or typed (spaces and dashes allowed),
/// or `None` if the text is not one. GTINs are 8, 12, 13 or 14 digits.
pub fn barcode_digits(text: &str) -> Option<String> {
    let trimmed = text.trim();
    if trimmed.is_empty() || !trimmed.chars().all(|c| c.is_ascii_digit() || c == ' ' || c == '-') {
        return None;
    }
    let digits: String = trimmed.chars().filter(char::is_ascii_digit).collect();
    (8..=14).contains(&digits.len()).then_some(digits)
}

/// `#rrggbb`, `RRGGBB` or `#RRGGBBAA` -> `#RRGGBB`.
fn normalize_hex(raw: &str) -> Option<String> {
    let digits = raw.trim().trim_start_matches('#');
    if digits.len() < 6 || !digits.is_char_boundary(6) || !digits[..6].chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    Some(format!("#{}", digits[..6].to_uppercase()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dataset(brand: (&str, &str), filaments: &[(&str, &str, &str)]) -> Catalogue {
        let rows: Vec<serde_json::Value> = filaments
            .iter()
            .map(|(name, slug, material)| serde_json::json!({ "id": slug, "name": name, "slug": slug, "brand_id": "b", "material": material, "material_id": null }))
            .collect();
        let variants: Vec<serde_json::Value> = filaments
            .iter()
            .map(|(_, slug, _)| serde_json::json!({ "id": format!("{slug}-black"), "name": "Black", "slug": "black", "filament_id": slug, "color_hex": "#000000", "color_hexes": [], "traits": {} }))
            .collect();
        let sizes: Vec<serde_json::Value> =
            filaments.iter().map(|(_, slug, _)| serde_json::json!({ "variant_id": format!("{slug}-black"), "diameter": 1.75, "gtin": null })).collect();
        let json = serde_json::json!({
            "version": "test",
            "brands": [{ "id": "b", "name": brand.0, "slug": brand.1 }],
            "materials": [],
            "filaments": rows,
            "variants": variants,
            "sizes": sizes,
        });
        Catalogue::from_json(json.to_string().as_bytes()).unwrap()
    }

    #[test]
    fn filaments_toona_adds_join_the_catalogue_and_give_way_to_the_database() {
        let mut catalogue = dataset(("eSUN", "esun"), &[("PLA+", "pla_plus", "PLA"), ("PETG", "petg", "PETG")]);
        // Toona's list: one the database has under the same key, one it has under another
        // slug but the same name, and two it does not have, one of them from a new brand.
        let mut extra = dataset(("Esun", "esun"), &[("PLA+", "pla_plus", "PLA"), ("petg", "petg_basic", "PETG"), ("PLA+ HS", "pla_plus_hs", "PLA")]);
        extra.filaments.extend(dataset(("Newcomer", "newcomer"), &[("Tough PLA", "tough_pla", "PLA")]).filaments);

        assert_eq!(catalogue.add(extra), 2);
        let keys: Vec<&str> = catalogue.filaments().iter().map(|f| f.key.as_str()).collect();
        assert_eq!(keys, ["esun/PETG/petg", "esun/PLA/pla_plus", "esun/PLA/pla_plus_hs", "newcomer/PLA/tough_pla"]);

        let own = |key: &str| catalogue.find(key).unwrap();
        assert!(!own("esun/PLA/pla_plus").added_by_toona);
        assert!(own("esun/PLA/pla_plus_hs").added_by_toona);
        // It takes the database's spelling of the brand, so the two are listed together.
        assert_eq!(own("esun/PLA/pla_plus_hs").brand, "eSUN");
        assert_eq!(own("newcomer/PLA/tough_pla").variants[0].name, "Black");
        assert_eq!(catalogue.brands(), ["Newcomer", "eSUN"]);
    }

    #[test]
    fn a_filament_someone_adds_themselves_is_tidied_and_joins_the_catalogue() {
        let mut catalogue = dataset(("eSUN", "esun"), &[("PLA+", "pla_plus", "PLA")]);
        let mut own = OwnFilament {
            brand: "  esun ".into(),
            material: "petg".into(),
            name: "PETG  HS+".into(),
            nozzle_max: Some(250.0),
            bed_min: Some(70.0),
            bed_max: Some(85.0),
            colours: vec![
                OwnColour { name: "Solid Black".into(), hex: Some("1a1a1aff".into()) },
                OwnColour { name: "solid  black".into(), hex: None },
                OwnColour { name: String::new(), hex: Some("#ff8000".into()) },
            ],
            ..OwnFilament::default()
        };
        own.tidy().unwrap();
        assert_eq!(own.key(), "esun/PETG/petg_hs_plus");
        assert_eq!((own.nozzle_min, own.nozzle_max), (Some(250.0), Some(250.0)));
        assert_eq!(own.colours.len(), 2);
        assert!(catalogue.has_like(&own).is_none());

        assert_eq!(catalogue.add_own(vec![own.clone()]), 1);
        let added = catalogue.find("esun/PETG/petg_hs_plus").unwrap();
        assert!(added.added_by_you && !added.added_by_toona);
        assert_eq!(added.brand, "eSUN");
        assert_eq!(added.variants.iter().map(|v| (v.name.as_str(), v.color_hex.as_deref())).collect::<Vec<_>>(), [("Solid Black", Some("#1A1A1A")), ("#ff8000", Some("#FF8000"))]);
        // The catalogue has it now, and one the database already lists is not added over.
        assert!(catalogue.has_like(&own).is_some());
        let mut twin = OwnFilament { brand: "ESUN".into(), material: "PLA".into(), name: "pla+".into(), ..OwnFilament::default() };
        twin.tidy().unwrap();
        assert_eq!(catalogue.has_like(&twin).map(|f| f.key.as_str()), Some("esun/PLA/pla_plus"));
        assert_eq!(catalogue.add_own(vec![twin]), 0);

        for (wrong, part) in [
            (OwnFilament { material: "PLA".into(), name: "X".into(), ..OwnFilament::default() }, "brand"),
            (OwnFilament { brand: "A".into(), material: "PLA".into(), ..OwnFilament::default() }, "name"),
            (OwnFilament { brand: "A".into(), name: "X".into(), material: "PLA-CF".into(), ..OwnFilament::default() }, "material"),
            (OwnFilament { brand: "A".into(), name: "X".into(), material: "PLA".into(), nozzle_min: Some(900.0), ..OwnFilament::default() }, "Nozzle"),
            (OwnFilament { brand: "A".into(), name: "X".into(), material: "PLA".into(), bed_min: Some(90.0), bed_max: Some(60.0), ..OwnFilament::default() }, "above"),
        ] {
            let mut wrong = wrong;
            assert!(wrong.tidy().unwrap_err().contains(part), "{part}");
        }
    }

    #[test]
    fn the_list_toona_serves_reads_as_the_database_does() {
        // As `GET /catalogue/extra` writes it: no material ids, empty traits, a barcode on the size.
        let served = r##"{"version":"2026-11-29T00:00:00.000Z","brands":[{"id":"toona:acme","name":"Acme","slug":"acme"}],"materials":[],
            "filaments":[{"id":"acme/PLA/silk","name":"Silk","slug":"silk","brand_id":"toona:acme","material":"PLA","material_id":null,"density":1.25,
              "min_print_temperature":200,"max_print_temperature":220,"min_bed_temperature":50,"max_bed_temperature":60,"max_volumetric_speed":null,"discontinued":false,"slicer_settings":{}}],
            "variants":[{"id":"acme/PLA/silk#gold","name":"Gold","slug":"gold","filament_id":"acme/PLA/silk","color_hex":"#D4AF37","color_hexes":[],"traits":{}}],
            "sizes":[{"variant_id":"acme/PLA/silk#gold","diameter":1.75,"gtin":"4006381333931"}]}"##;
        let catalogue = Catalogue::from_json(served.as_bytes()).unwrap();
        let silk = catalogue.find("acme/PLA/silk").unwrap();
        assert_eq!((silk.min_print_temperature, silk.max_bed_temperature, silk.density), (Some(200.0), Some(60.0), Some(1.25)));
        assert_eq!(silk.diameters, [1.75]);
        assert_eq!(silk.variants[0].barcodes, ["4006381333931"]);
        assert_eq!(catalogue.find_barcode("4006381333931").len(), 1);
    }
}
