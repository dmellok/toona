//! PrusaSlicer 3 support, checked against a small settings folder shaped like a real one
//! (`fixtures/PrusaSlicer3`): two printers the user added, a vendor's preset trees, and a
//! filament the user saved. The values in it were written for these tests.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::process::Command;

use serde_json::Value;
use toona_core::catalogue::RecommendedTemps;
use toona_core::mapping::{choose_base, BaseSource};
use toona_core::{
    build_profile_with_recipe, CatalogueFilament, Family, FilamentProfile, MaterialClass, ProfileRequest, Slicer, SlicerKind,
    SystemLibrary, Variant,
};

const MK3S: &str = "Original Prusa i3 MK3S & MK3S+";
const CORE_ONE: &str = "Workshop CORE One";

fn slicer() -> Slicer {
    Slicer::at(SlicerKind::PrusaSlicer3, fixture()).unwrap()
}

fn library() -> SystemLibrary {
    slicer().system_library().unwrap()
}

fn filament(brand: &str, name: &str, material: &str) -> CatalogueFilament {
    CatalogueFilament {
        key: format!("{}/{material}/{}", brand.to_lowercase(), name.to_lowercase().replace(' ', "_")),
        brand: brand.to_string(),
        name: name.to_string(),
        material: material.to_string(),
        class: MaterialClass::Filament,
        density: Some(1.23),
        min_print_temperature: Some(215.0),
        max_print_temperature: Some(235.0),
        min_bed_temperature: Some(45.0),
        max_bed_temperature: Some(55.0),
        max_volumetric_speed: Some(18.0),
        recommended: RecommendedTemps::default(),
        discontinued: false,
        diameters: vec![1.75],
        slicer_profiles: BTreeMap::new(),
        traits: BTreeSet::new(),
        variants: vec![Variant { name: "Orange".into(), slug: "orange".into(), color_hex: Some("ff6720".into()), color_hexes: Vec::new(), gradual: false, barcodes: Vec::new() }],
        added_by_toona: false,
        added_by_you: false,
    }
}

fn request<'a>(filament: &'a CatalogueFilament, printer: &'a str) -> ProfileRequest<'a> {
    ProfileRequest { filament, variant: filament.variants.first(), printer, base: None, user_id: None, existing: &[], alias: None, borrow_tuned: false }
}

#[test]
fn the_settings_folder_is_read_as_printers_and_the_filaments_each_is_given() {
    let slicer = slicer();
    assert_eq!(slicer.kind.family(), Family::Prusa, "the same settings as PrusaSlicer");
    assert_eq!(slicer.kind.shared_id(), "prusa-slicer", "and what worked in one is offered in the other");
    let conf = slicer.conf().unwrap();
    let library = library();
    assert_eq!(library.version, "1.0.22");

    // The printers are the ones the user added, by the names they gave them.
    let printers = slicer.printers(&conf, &library);
    let named: Vec<(&str, &str, &str)> = printers.iter().map(|p| (p.name.as_str(), p.model.as_str(), p.nozzle.as_str())).collect();
    assert_eq!(named, [(MK3S, "Original Prusa i3 MK3S & MK3S+", "0.4"), (CORE_ONE, "Prusa CORE One", "HF0.4")]);
    assert_eq!(library.printer_config_name(CORE_ONE), Some("Prusa CORE One & One+ 0.4 HF"));

    // Each gets what the trees lead to for its hardware, named as PrusaSlicer 3 names it.
    assert_eq!(library.filaments_for_printer(MK3S), ["Generic PLA@MK2.5_MK3 0.4", "Prusament PLA@MK2.5_MK3 0.4"]);
    assert_eq!(library.filaments_for_printer(CORE_ONE), ["Generic PLA@COREONE HF0.4", "Prusament PETG", "Prusament PLA@COREONE HF0.4"]);

    let old = library.resolve_filament("Generic PLA@MK2.5_MK3 0.4").unwrap().settings;
    assert_eq!(old["temperature"], "208");
    assert_eq!(old["filament_max_volumetric_speed"], "14");
    let new = library.resolve_filament("Generic PLA@COREONE HF0.4").unwrap().settings;
    assert_eq!(new["temperature"], "222", "a variant for the printer goes over what the tree inherits");
    assert_eq!(new["filament_max_volumetric_speed"], "19");
    assert_eq!(new["start_filament_gcode"], r"M900 K0.05\n; a second line", "kept on one line, as PrusaSlicer 2 keeps it");

    // The filament the user saved is theirs, and is listed.
    let own: Vec<String> = slicer.user_filaments(&conf).unwrap().into_iter().map(|f| f.name).collect();
    assert_eq!(own, ["My Own PLA"]);
}

#[test]
fn a_profile_is_built_on_the_printers_own_preset_and_written_as_prusaslicer_3_keeps_one() {
    let library = library();
    let esun = filament("eSUN", "PLA+", "PLA");
    assert_eq!(choose_base(&library, &esun, MK3S, None).unwrap().source, BaseSource::Generic);
    let (profile, recipe) = build_profile_with_recipe(&library, &request(&esun, MK3S)).unwrap();

    // Named after the base's printer tag, as in PrusaSlicer 2, and filed with the printer's vendor.
    assert_eq!(profile.name, "eSUN PLA+ Orange @MK2.5_MK3 0.4");
    assert_eq!(profile.inherits, "Generic PLA@MK2.5_MK3 0.4");
    assert_eq!(profile.file_name(), "prusa-research-fff/PrusaResearch/filament-eSUN PLA+ Orange @MK2.5_MK3 0.4.yaml");
    assert_eq!(profile.settings["filament_density"], "1.23");
    assert_eq!(profile.settings["filament_colour"], "#FF6720");
    let changed: Vec<&str> = recipe.changes.iter().map(|change| change.key.as_str()).collect();
    assert!(changed.contains(&"filament_density") && changed.contains(&"filament_vendor"), "{changed:?}");
    assert!(!changed.contains(&"cooling"), "what the catalogue says nothing about stays as the base has it");

    let text = profile.file_text();
    let root: Value = serde_norway::from_str(&text).unwrap();
    assert_eq!(root["kind"], "filament");
    let saved = &root["variants"][0];
    assert_eq!(saved["name"], "eSUN PLA+ Orange @MK2.5_MK3 0.4");
    assert_eq!(saved["values"]["filament_density"], 1.23, "a number is written as a number");
    assert_eq!(saved["values"]["cooling"], 1);
    assert_eq!(saved["values"]["filament_cost"], "21.50", "and text as text");
    assert_eq!(saved["values"]["filament_vendor"], "eSUN");
    assert_eq!(saved["values"]["filament_type"], "PLA");
    assert_eq!(saved["values"]["idle_temperature"], Value::Null);
    assert_eq!(saved["values"]["start_filament_gcode"], "M900 K0.05\n; a second line");
    // It is for the printers its base is for: the conditions that led to the base.
    let condition = saved["condition"].as_str().unwrap();
    assert!(condition.contains("tool.nozzle_diameter == 0.4") && condition.contains("!(printer.base_model == \"COREONE\")"), "{condition}");

    // Read back, it is the profile that was written, and shows for the same printers.
    let back = FilamentProfile::from_yaml(&text, "prusa-research-fff/PrusaResearch").unwrap();
    assert_eq!((&back.name, &back.inherits, &back.settings), (&profile.name, &profile.inherits, &profile.settings));
    assert_eq!((&back.filament_vendor, &back.filament_type), (&profile.filament_vendor, &profile.filament_type));
    assert_eq!(back.file_text(), text, "and is written again as it was");
    assert!(library.shows_for(&back.settings, MK3S));
    assert!(!library.shows_for(&back.settings, CORE_ONE));

    // On the other printer the same filament is another preset, on that printer's base.
    let (other, _) = build_profile_with_recipe(&library, &request(&esun, CORE_ONE)).unwrap();
    assert_eq!(other.name, "eSUN PLA+ Orange @COREONE HF0.4");
    assert_eq!(other.settings["temperature"], "222");
    assert!(library.shows_for(&other.settings, CORE_ONE) && !library.shows_for(&other.settings, MK3S));

    // A filament the slicer ships a preset for is built on that one.
    let prusament = filament("Prusament", "PLA", "PLA");
    assert_eq!(choose_base(&library, &prusament, MK3S, None).unwrap().preset, "Prusament PLA@MK2.5_MK3 0.4");
}

/// The PrusaSlicer 3 on this computer, asked what it makes of its own presets: the tool
/// must give each printer the same filaments under the same names, with the same values.
/// Run with `--ignored`. `PRUSASLICER3` names the program, if it is not where a Mac keeps it.
#[test]
#[ignore = "needs PrusaSlicer 3 and its settings on this computer"]
fn the_installed_prusaslicer_3_agrees_about_its_own_presets() {
    let program = std::env::var("PRUSASLICER3").unwrap_or_else(|_| {
        let apps = std::fs::read_dir("/Applications").into_iter().flatten().flatten().map(|entry| entry.path());
        let folders = apps.chain(std::fs::read_dir("/Applications/Dev Slicers").into_iter().flatten().flatten().map(|entry| entry.path()));
        let app = folders.filter(|path| path.file_name().is_some_and(|name| name.to_string_lossy().starts_with("PrusaSlicer-3"))).max();
        app.expect("PrusaSlicer 3 in /Applications").join("Contents/MacOS/PrusaSlicer").to_string_lossy().into_owned()
    });
    // `PRUSASLICER3_DIR` names a settings folder to ask about instead of the one in use.
    let slicer = match std::env::var("PRUSASLICER3_DIR") {
        Ok(folder) => Slicer::at(SlicerKind::PrusaSlicer3, folder).unwrap(),
        Err(_) => Slicer::detect(SlicerKind::PrusaSlicer3).unwrap(),
    };
    let library = slicer.system_library().unwrap();
    let out = tempfile::tempdir().unwrap();
    // It is asked about a copy of its presets: it tidies the folder it is pointed at.
    let asked_dir = out.path().join("settings");
    copy_folder(&slicer.config_dir.join("presets"), &asked_dir.join("presets"));
    copy_folder(&slicer.config_dir.join("shared_runtime"), &asked_dir.join("shared_runtime"));
    let ask = |arguments: &[&str]| -> Option<Value> {
        let file = out.path().join("answer.json");
        let _ = std::fs::remove_file(&file);
        Command::new(&program)
            .args(["--datadir", &asked_dir.to_string_lossy(), "--loglevel", "0", "--output", &file.to_string_lossy()])
            .args(arguments)
            .output()
            .expect("PrusaSlicer 3 runs");
        serde_json::from_str(&std::fs::read_to_string(&file).ok()?).ok()
    };

    assert!(!library.machines().is_empty(), "no printer added to PrusaSlicer 3");
    let mut asked = 0;
    for machine in library.machines() {
        // PrusaSlicer's command line knows a printer by its set-up, not by the name it was given.
        let config = library.printer_config_name(&machine.name).map(str::to_string).expect("the printer's set-up");
        // It answers only for a printer as it comes, not for one whose nozzle was changed.
        let Some(answer) = ask(&["--printer-profile", &config, "--query-print-tool-filament-profiles"]) else {
            println!("PrusaSlicer 3 would not say what {config} gets");
            continue;
        };
        asked += 1;
        println!("asked PrusaSlicer 3 about {config}");
        let prints = answer["print_profiles"].as_array().unwrap();
        let mut theirs: Vec<&str> = prints.iter().flat_map(|print| print["filament_profiles"].as_array().unwrap()).filter_map(Value::as_str).collect();
        theirs.sort_unstable();
        theirs.dedup();
        let mut ours = library.filaments_for_printer(&machine.name);
        ours.sort_unstable();
        assert_eq!(ours, theirs, "{}", machine.name);

        let print = prints[0]["name"].as_str().unwrap();
        // Asking about each takes a second, so a spread of them stands for the rest.
        for name in ours.iter().step_by(ours.len() / 12 + 1) {
            let saved = out.path().join("saved.json");
            let _ = std::fs::remove_file(&saved);
            let run = Command::new(&program)
                .args(["--datadir", &asked_dir.to_string_lossy(), "--loglevel", "0"])
                .args(["--printer-profile", &config, "--print-profile", print, "--material-profile", name])
                .args(["--save", &saved.to_string_lossy()])
                .output()
                .unwrap();
            assert!(saved.exists(), "{name}: {}", String::from_utf8_lossy(&run.stderr));
            let theirs: Value = serde_json::from_str(&std::fs::read_to_string(&saved).unwrap()).unwrap();
            let mut found = BTreeMap::new();
            gather(&theirs, &mut found);
            let ours = library.resolve_filament(name).unwrap().settings;
            let mut compared = 0;
            for (key, value) in &ours {
                let Some(theirs) = found.get(key.as_str()) else { continue };
                let ours = value.as_str().unwrap();
                // A filament that leaves a printer's setting alone: what is saved is the printer's.
                if ours == "nil" {
                    continue;
                }
                assert!(same(ours, theirs), "{name}: {key} is {ours} here and {theirs} in PrusaSlicer");
                compared += 1;
            }
            assert!(compared > 20, "{name}: only {compared} settings compared");
        }
    }
    assert!(asked > 0, "PrusaSlicer 3 answered for none of the printers");
}

fn copy_folder(from: &std::path::Path, to: &std::path::Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).into_iter().flatten().flatten() {
        let (source, target) = (entry.path(), to.join(entry.file_name()));
        if source.is_dir() {
            copy_folder(&source, &target);
        } else {
            std::fs::copy(&source, &target).unwrap();
        }
    }
}

/// Every setting in a saved configuration, wherever in it PrusaSlicer put it.
fn gather<'a>(value: &'a Value, found: &mut BTreeMap<&'a str, &'a Value>) {
    match value {
        Value::Object(map) => {
            for (key, inner) in map {
                if inner.is_object() {
                    gather(inner, found);
                } else {
                    found.entry(key.as_str()).or_insert(inner);
                }
            }
        }
        Value::Array(items) => items.iter().for_each(|item| gather(item, found)),
        _ => {}
    }
}

/// Whether a line of text here says what PrusaSlicer's value says.
fn same(ours: &str, theirs: &Value) -> bool {
    let theirs = match theirs {
        // One value per material slot; the filament asked about is in the first.
        Value::Array(items) if !items.is_empty() => &items[0],
        other => other,
    };
    match theirs {
        // A figure that may be a share of something: `{"is_percent": true, "value": 100.0}`.
        Value::Object(map) if map.contains_key("value") => {
            let percent = map.get("is_percent").and_then(Value::as_bool).unwrap_or(false);
            percent == ours.ends_with('%') && same(ours.trim_end_matches('%'), &map["value"])
        }
        Value::Null => ours == "nil",
        Value::Bool(yes) => matches!((ours, yes), ("1" | "true", true) | ("0" | "false", false)),
        Value::Number(number) => ours.trim_end_matches('%').parse::<f64>().is_ok_and(|ours| (ours - number.as_f64().unwrap()).abs() < 1e-6),
        Value::String(text) => {
            let plain = ours.replace("\\n", "\n").replace("\\\\", "\\");
            plain == *text || ours.parse::<f64>().is_ok_and(|a| text.trim_end_matches('%').parse::<f64>().is_ok_and(|b| (a - b).abs() < 1e-6))
        }
        other => ours == other.to_string(),
    }
}

fn fixture() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/PrusaSlicer3")
}
