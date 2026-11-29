//! PrusaSlicer 3's side of things: presets kept as YAML trees, and printers kept as a
//! description of their hardware.
//!
//! Where PrusaSlicer 2 ships one filament preset per printer and nozzle, PrusaSlicer 3
//! ships one tree per filament. Each node of the tree may carry a condition over the
//! printer's hardware (`printer.base_model`, `tool.nozzle_diameter`), values, and
//! variants of its own; the filament a printer gets is what is left after walking the
//! tree with that printer's hardware. This module does that walk, by the rules of
//! PrusaSlicer's `PresetCollectionEvaluator`, and hands the rest of the library what it
//! already knows how to work with: one flat preset per filament and printer, named as
//! PrusaSlicer names it (`Generic PLA@MK2.5_MK3 0.4`), with the conditions that led to it.
//!
//! A filament the tool adds is written the way PrusaSlicer 3 writes a preset of the
//! user's own that is not tied to a system one: every value, under the conditions of the
//! preset it was built on.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde_json::{Map, Value};

use crate::error::{Error, Result};
use crate::prusa::{self, PrinterView};

/// Where a preset's conditions are kept among its settings, as PrusaSlicer 2 names it.
pub(crate) const CONDITION_KEY: &str = "compatible_printers_condition";
/// The feature a preset the tool wrote names the preset it was built on with.
const BASE_FEATURE: &str = "toona_base";
/// Where a printer's set-up name is kept among what is known about it.
pub(crate) const CONFIG_NAME_FACT: &str = "config_name";
/// What a file holding a filament is named with, as PrusaSlicer 3 names its own.
const FILE_PREFIX: &str = "filament-";
/// Settings that are text even when the text reads like a number.
const TEXT_KEYS: &[&str] = &[
    "filament_colour",
    "filament_notes",
    "filament_settings_id",
    "filament_type",
    "filament_vendor",
    "start_filament_gcode",
    "end_filament_gcode",
    "filament_ramming_parameters",
    "filament_multitool_ramming_parameters",
];

/// One node of a preset tree, as the file has it.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct Node {
    kind: Option<String>,
    #[serde(deserialize_with = "or_default")]
    id: String,
    #[serde(deserialize_with = "text_or_none")]
    name: Option<String>,
    #[serde(deserialize_with = "or_default")]
    inherits: Vec<String>,
    #[serde(deserialize_with = "or_default")]
    unconditional_inherits: Vec<String>,
    #[serde(deserialize_with = "text_or_none")]
    condition: Option<String>,
    match_mode: Option<String>,
    #[serde(deserialize_with = "or_default")]
    values: BTreeMap<String, Value>,
    #[serde(deserialize_with = "or_default")]
    features: BTreeMap<String, Value>,
    #[serde(deserialize_with = "or_default")]
    variants: Vec<Node>,
}

/// A key written with nothing after it is the same as a key left out.
fn or_default<'de, D: serde::Deserializer<'de>, T: Default + Deserialize<'de>>(source: D) -> std::result::Result<T, D::Error> {
    Ok(Option::<T>::deserialize(source)?.unwrap_or_default())
}

/// Text, whatever the file's reader took it for: a name such as `0.4` is still a name.
fn text_or_none<'de, D: serde::Deserializer<'de>>(source: D) -> std::result::Result<Option<String>, D::Error> {
    Ok(match Option::<Value>::deserialize(source)? {
        None | Some(Value::Null) => None,
        Some(Value::String(text)) => Some(text),
        Some(other) => Some(other.to_string()),
    })
}

/// Every preset tree in a file's text. A file may hold several.
fn documents(text: &str) -> Vec<Node> {
    serde_norway::Deserializer::from_str(text).filter_map(|document| Node::deserialize(document).ok()).collect()
}

/// A preset as far as the walk has got: PrusaSlicer's `EvalPresetContext`.
#[derive(Debug, Clone, PartialEq)]
struct Reached {
    id: String,
    name: String,
    first_match: bool,
    values: BTreeMap<String, Value>,
    features: BTreeMap<String, Value>,
    conditions: Vec<String>,
    refused: Vec<String>,
}

impl Default for Reached {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            first_match: true,
            values: BTreeMap::new(),
            features: BTreeMap::new(),
            conditions: Vec::new(),
            refused: Vec::new(),
        }
    }
}

impl Reached {
    /// The same preset, however it was come by.
    fn same(&self, other: &Self) -> bool {
        self.id == other.id
            && self.name == other.name
            && self.first_match == other.first_match
            && self.values == other.values
            && self.features == other.features
    }
}

fn merged(found: Vec<Reached>) -> Vec<Reached> {
    let mut unique: Vec<Reached> = Vec::new();
    for preset in found {
        if !unique.iter().any(|other| other.same(&preset)) {
            unique.push(preset);
        }
    }
    unique
}

/// A child's name over its parent's: the child's own up to `@`, the child's `@` tags the
/// parent lacks, then the parent's. PrusaSlicer's `derive_name`.
fn derive_name(name: &str, parent: &str) -> String {
    if name.is_empty() {
        return parent.to_string();
    }
    let tags = |text: &str| -> Vec<String> { text.split('@').skip(1).map(str::to_string).collect() };
    let parent_tags = tags(parent);
    let mut result = name.split('@').next().unwrap_or_default().to_string();
    for tag in tags(name) {
        if !parent_tags.contains(&tag) {
            result.push('@');
            result.push_str(&tag);
        }
    }
    for tag in parent_tags {
        result.push('@');
        result.push_str(&tag);
    }
    result
}

#[derive(Clone, Copy, PartialEq)]
enum Walk {
    /// The node, what it inherits, and its variants.
    Down,
    /// The node and what it inherits, without its variants.
    NodeOnly,
}

/// The filament trees of one vendor, and where each id is among them.
struct Trees {
    roots: Vec<Node>,
    /// For each id, the nodes from a root down to the one that carries it.
    paths: HashMap<String, Vec<usize>>,
}

/// Why a tree gave nothing: it asks about something nobody knows, or names a preset that is not there.
struct Unreadable;

impl Trees {
    fn new(roots: Vec<Node>) -> Self {
        fn collect(node: &Node, path: &mut Vec<usize>, paths: &mut HashMap<String, Vec<usize>>) {
            let id = if node.id.is_empty() { node.name.clone().unwrap_or_default() } else { node.id.clone() };
            if !id.is_empty() {
                paths.entry(id).or_insert_with(|| path.clone());
            }
            for (index, variant) in node.variants.iter().enumerate() {
                path.push(index);
                collect(variant, path, paths);
                path.pop();
            }
        }
        let mut paths = HashMap::new();
        for (index, root) in roots.iter().enumerate() {
            collect(root, &mut vec![index], &mut paths);
        }
        Self { roots, paths }
    }

    /// The nodes from a root down to the one with this id.
    fn path(&self, id: &str) -> std::result::Result<Vec<&Node>, Unreadable> {
        let path = self.paths.get(id).ok_or(Unreadable)?;
        let mut node = self.roots.get(*path.first().ok_or(Unreadable)?).ok_or(Unreadable)?;
        let mut nodes = vec![node];
        for index in &path[1..] {
            node = node.variants.get(*index).ok_or(Unreadable)?;
            nodes.push(node);
        }
        Ok(nodes)
    }

    fn holds(condition: &str, printer: &PrinterView) -> std::result::Result<bool, Unreadable> {
        prusa::evaluate(condition, printer).ok_or(Unreadable)
    }

    /// PrusaSlicer's `PresetCollectionEvaluator::eval_preset`, for one node.
    fn walk(
        &self,
        node: &Node,
        parents: Vec<Reached>,
        printer: &PrinterView,
        mode: Walk,
        skip_condition: bool,
        depth: usize,
    ) -> std::result::Result<Vec<Reached>, Unreadable> {
        if depth > 64 {
            return Err(Unreadable);
        }
        if !skip_condition {
            if let Some(condition) = &node.condition {
                if !Self::holds(condition, printer)? {
                    return Ok(Vec::new());
                }
            }
        }

        let mut reached = parents;
        for inherited in &node.inherits {
            let path = self.path(inherited)?;
            // Only a top-level preset can be inherited.
            let [parent] = path.as_slice() else { return Err(Unreadable) };
            // A node with a condition of its own answers for the preset it inherits.
            let skip = skip_condition || node.condition.is_some();
            reached = self.walk(parent, reached, printer, Walk::Down, skip, depth + 1)?;
            if reached.is_empty() {
                return Ok(Vec::new());
            }
        }

        let mut lent_values = BTreeMap::new();
        let mut lent_features = BTreeMap::new();
        for lender in &node.unconditional_inherits {
            for step in self.path(lender)? {
                let found = self.walk(step, reached.clone(), printer, Walk::NodeOnly, true, depth + 1)?;
                let [one] = found.as_slice() else { return Err(Unreadable) };
                lent_values.extend(one.values.clone());
                lent_features.extend(one.features.clone());
            }
        }

        for preset in &mut reached {
            if !node.id.is_empty() {
                preset.id = derive_name(&node.id, &preset.id);
            }
            if let Some(name) = &node.name {
                preset.name = derive_name(name, &preset.name);
                if node.id.is_empty() {
                    preset.id = derive_name(name, &preset.id);
                }
            }
            if let Some(mode) = &node.match_mode {
                preset.first_match = mode != "all_matches";
            }
            if let Some(condition) = node.condition.as_ref().filter(|_| !skip_condition) {
                preset.conditions.push(condition.clone());
            }
            preset.values.extend(lent_values.clone());
            preset.values.extend(node.values.clone());
            preset.features.extend(lent_features.clone());
            preset.features.extend(node.features.clone());
        }
        if mode != Walk::Down {
            return Ok(merged(reached));
        }

        let first_match = reached.iter().all(|preset| preset.first_match);
        if !first_match && reached.iter().any(|preset| preset.first_match) {
            return Err(Unreadable);
        }
        let mut taken: Vec<String> = Vec::new();
        let mut refused: Vec<String> = Vec::new();
        let mut below: Vec<Reached> = Vec::new();
        for variant in &node.variants {
            if let Some(condition) = &variant.condition {
                if !Self::holds(condition, printer)? {
                    refused.push(condition.clone());
                    continue;
                }
                taken.push(condition.clone());
            }
            let start = Reached { first_match, ..Reached::default() };
            let mut found = self.walk(variant, vec![start], printer, Walk::Down, true, depth + 1)?;
            for preset in &mut found {
                preset.conditions.extend(taken.clone());
                preset.refused.extend(refused.clone());
            }
            below.extend(found);
            // The first variant whose condition holds is the one, as in a switch.
            if variant.condition.is_some() && first_match {
                break;
            }
        }
        if below.is_empty() {
            for preset in &mut reached {
                preset.refused.extend(refused.clone());
            }
            return Ok(merged(reached));
        }

        let mut product = Vec::new();
        for preset in &reached {
            for variant in &below {
                let mut joined = preset.clone();
                if !variant.id.is_empty() {
                    joined.id = derive_name(&variant.id, &joined.id);
                }
                if !variant.name.is_empty() {
                    joined.name = derive_name(&variant.name, &joined.name);
                }
                joined.first_match = variant.first_match;
                joined.conditions.extend(variant.conditions.clone());
                joined.refused.extend(variant.refused.clone());
                joined.values.extend(variant.values.clone());
                joined.features.extend(variant.features.clone());
                product.push(joined);
            }
        }
        Ok(merged(product))
    }

    /// Every preset these trees give a printer, by name. A tree that cannot be read
    /// gives none, as in PrusaSlicer.
    fn filaments(&self, printer: &PrinterView) -> Vec<Reached> {
        let mut found: Vec<Reached> = self
            .roots
            .iter()
            .filter_map(|root| self.walk(root, vec![Reached::default()], printer, Walk::Down, false, 0).ok())
            .flatten()
            .filter(|preset| !preset.name.is_empty() && !preset.name.starts_with('*'))
            .collect();
        found.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.id.cmp(&b.id)));
        found
    }
}

/// The conditions that led to a preset as one condition: each that held, and not each that did not.
fn joined_condition(preset: &Reached) -> String {
    let mut parts: Vec<String> = preset.conditions.iter().map(|condition| format!("({condition})")).collect();
    parts.extend(preset.refused.iter().map(|condition| format!("!({condition})")));
    // The same condition is often met at several depths of a tree. Once is enough.
    let mut once: Vec<String> = Vec::new();
    for part in parts {
        if !once.contains(&part) {
            once.push(part);
        }
    }
    once.join(" and ")
}

/// A value as one line of text, the way PrusaSlicer 2's files have it and the rest of
/// the library expects it.
pub(crate) fn flat(value: &Value) -> String {
    match value {
        Value::Null => "nil".to_string(),
        Value::Bool(yes) => if *yes { "1" } else { "0" }.to_string(),
        Value::Number(number) => number.to_string(),
        Value::String(text) => text.replace('\\', "\\\\").replace('\n', "\\n").replace('\r', "\\r"),
        Value::Array(items) => items.iter().map(flat).collect::<Vec<_>>().join(","),
        Value::Object(_) => value.to_string(),
    }
}

fn unescaped(text: &str) -> String {
    let mut out = String::new();
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some(other) => out.push(other),
            None => out.push(c),
        }
    }
    out
}

fn number(text: &str) -> Option<Value> {
    let text = text.trim();
    if let Ok(whole) = text.parse::<i64>() {
        return Some(Value::from(whole));
    }
    let digits = !text.is_empty() && text.chars().all(|c| c.is_ascii_digit() || matches!(c, '.' | '-' | '+' | 'e' | 'E'));
    text.parse::<f64>().ok().filter(|_| digits).and_then(serde_json::Number::from_f64).map(Value::Number)
}

/// A line of text back as the kind of value the file had for that setting. `was` is what
/// the file had; a setting it did not have is taken for a number when it reads like one.
pub(crate) fn typed(key: &str, text: &str, was: Option<&Value>) -> Value {
    if let Some(was) = was {
        if flat(was) == text {
            return was.clone();
        }
    }
    let plain = || Value::String(unescaped(text));
    match was {
        Some(Value::Bool(_)) => Value::Bool(matches!(text.trim(), "1" | "true")),
        Some(Value::String(_)) => plain(),
        Some(Value::Array(items)) => {
            Value::Array(text.split(',').map(|item| typed(key, item.trim(), items.first())).collect())
        }
        Some(Value::Object(_)) => serde_json::from_str(text).unwrap_or_else(|_| plain()),
        Some(Value::Null) if matches!(text.trim(), "nil" | "") => Value::Null,
        _ if TEXT_KEYS.contains(&key) => plain(),
        _ => number(text).unwrap_or_else(plain),
    }
}

/// What a preset kept in PrusaSlicer 3's form carries beside its settings.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Shape {
    /// The folder it lives in under the user's presets: the source and vendor of the
    /// printers it is for, such as `prusa-research-fff/PrusaResearch`.
    pub folder: String,
    /// Each setting as the file had it, so that it is written back as the same kind of value.
    pub typed: BTreeMap<String, Value>,
}

/// A stable id for a preset of this name: PrusaSlicer's own are random, and need only be unique.
fn id_for(name: &str, what: &str) -> String {
    use md5::{Digest, Md5};
    Md5::digest(format!("toona:{what}:{name}").as_bytes()).iter().map(|byte| format!("{byte:02x}")).collect()
}

/// The name of the file a filament of this name is kept in, under the user's presets.
pub(crate) fn file_name(shape: &Shape, name: &str) -> String {
    let file = format!("{FILE_PREFIX}{name}.yaml");
    if shape.folder.is_empty() {
        file
    } else {
        format!("{}/{file}", shape.folder)
    }
}

/// The file's text: a tree of one variant, as PrusaSlicer 3 saves a preset of the user's own.
pub(crate) fn file_text(name: &str, base: &str, vendor: &str, filament_type: &str, settings: &BTreeMap<String, Value>, shape: &Shape) -> String {
    let mut values = Map::new();
    let mut condition = String::new();
    let lines = settings.iter().map(|(key, value)| (key.as_str(), value.as_str().unwrap_or_default().to_string()));
    let fields = [("filament_vendor", vendor.to_string()), ("filament_type", filament_type.to_string())];
    for (key, text) in lines.chain(fields) {
        match key {
            CONDITION_KEY => condition = text,
            // PrusaSlicer 2's ways of tying a preset to printers and to its parent.
            "compatible_printers" | "inherits" => {}
            _ => drop(values.insert(key.to_string(), typed(key, &text, shape.typed.get(key)))),
        }
    }

    let mut variant = Map::new();
    if !condition.trim().is_empty() {
        variant.insert("condition".into(), Value::String(condition));
    }
    variant.insert("id".into(), Value::String(id_for(name, "preset")));
    variant.insert("name".into(), Value::String(name.to_string()));
    if !base.is_empty() {
        variant.insert("features".into(), Value::Object(Map::from_iter([(BASE_FEATURE.to_string(), Value::String(base.to_string()))])));
    }
    variant.insert("values".into(), Value::Object(values));
    let root = Map::from_iter([
        ("kind".to_string(), Value::String("filament".into())),
        ("id".to_string(), Value::String(id_for(name, "root"))),
        ("variants".to_string(), Value::Array(vec![Value::Object(variant)])),
    ]);
    let body = serde_norway::to_string(&Value::Object(root)).expect("a preset is plain data");
    format!("# generated by Toona {}\n{body}", env!("CARGO_PKG_VERSION"))
}

/// A filament read back from a file under the user's presets.
pub(crate) struct Read {
    pub name: String,
    /// The preset it was built on, when the tool wrote it.
    pub base: String,
    pub settings: BTreeMap<String, Value>,
    pub shape: Shape,
}

/// The filament in a file's text, if it holds one. `folder` is where the file is, under
/// the user's presets.
pub(crate) fn read(text: &str, folder: &str) -> Option<Read> {
    let root = documents(text).into_iter().find(|node| node.kind.as_deref() == Some("filament"))?;
    // PrusaSlicer keeps a saved preset as the one variant of a root that only names it.
    let node = match root.variants.as_slice() {
        [only] if root.values.is_empty() => only.clone(),
        _ => root.clone(),
    };
    let name = node.name.clone().or(root.name)?;
    let mut settings: BTreeMap<String, Value> = node.values.iter().map(|(key, value)| (key.clone(), Value::String(flat(value)))).collect();
    if let Some(condition) = node.condition.or(root.condition) {
        settings.insert(CONDITION_KEY.to_string(), Value::String(condition));
    }
    let base = node.features.get(BASE_FEATURE).and_then(Value::as_str).unwrap_or_default().to_string();
    Some(Read { name, base, settings, shape: Shape { folder: folder.to_string(), typed: node.values } })
}

/// The files under the user's presets that hold a filament, with the filament's name.
pub(crate) fn user_files(user_root: &Path) -> Vec<(String, PathBuf)> {
    let mut found = Vec::new();
    let mut pending = vec![user_root.to_path_buf()];
    while let Some(folder) = pending.pop() {
        let Ok(entries) = fs::read_dir(&folder) else { continue };
        for path in entries.flatten().map(|entry| entry.path()) {
            if path.is_dir() {
                pending.push(path);
            } else if path.extension().is_some_and(|ext| ext == "yaml") {
                // An unreadable file is the slicer's business; skip rather than fail.
                let Ok(text) = fs::read_to_string(&path) else { continue };
                if let Some(read) = read(&text, "") {
                    found.push((read.name, path));
                }
            }
        }
    }
    found.sort();
    found
}

/// Where a file is under the user's presets: the folders between the two.
pub(crate) fn folder_of(path: &Path) -> String {
    let parts: Vec<String> = path.parent().into_iter().flat_map(Path::components).map(|part| part.as_os_str().to_string_lossy().into_owned()).collect();
    // `<...>/presets/user/<source>/<vendor>/<file>`.
    match parts.iter().rposition(|part| part == "user") {
        Some(at) if at + 1 < parts.len() => parts[at + 1..].join("/"),
        _ => String::new(),
    }
}

/// A printer the user added to PrusaSlicer 3.
#[derive(Debug, Clone)]
pub(crate) struct Printer {
    pub name: String,
    pub model: String,
    pub model_id: String,
    pub nozzle: String,
    /// What a condition may ask about it.
    pub facts: Map<String, Value>,
    /// The source and vendor of its presets, as a folder: `prusa-research-fff/PrusaResearch`.
    pub folder: String,
}

/// Everything read from PrusaSlicer 3's settings folder.
#[derive(Debug, Default)]
pub(crate) struct Loaded {
    pub version: String,
    pub printers: Vec<Printer>,
    /// Filament presets by name, flat, with [`CONDITION_KEY`] among their settings.
    pub filaments: HashMap<String, Map<String, Value>>,
    /// Each of those as its file had it.
    pub typed: HashMap<String, BTreeMap<String, Value>>,
    /// The filaments each printer is given, sorted by name.
    pub shown: HashMap<String, Vec<String>>,
}

fn fact(value: &Value) -> Value {
    Value::String(flat(value))
}

/// The first of a printer's tools: its features, and its nozzle as PrusaSlicer 2 writes it.
fn first_tool(hardware: &Value) -> (Map<String, Value>, String) {
    let tools = hardware["tools"].as_object();
    let first = tools.and_then(|tools| {
        let mut keys: Vec<&String> = tools.keys().collect();
        keys.sort_by_key(|key| key.parse::<u32>().unwrap_or(u32::MAX));
        keys.first().and_then(|key| tools.get(*key))
    });
    let features = first.and_then(|tool| tool["features"].as_object()).cloned().unwrap_or_default();
    let diameter = features.get("nozzle_diameter").map(flat).unwrap_or_else(|| "0.4".to_string());
    let high_flow = features.get("nozzle_high_flow").and_then(Value::as_bool).unwrap_or(false);
    (features, if high_flow { format!("HF{diameter}") } else { diameter })
}

/// What a condition may ask about a printer: PrusaSlicer's `append_printer_values`.
fn facts(hardware: &Value) -> (Map<String, Value>, String) {
    let text = |value: &Value| Value::String(value.as_str().unwrap_or_default().to_string());
    let mut facts = Map::new();
    facts.insert("printer.model".into(), text(&hardware["model"]));
    facts.insert("printer.base_model".into(), text(&hardware["base_model"]));
    for (key, value) in hardware["features"].as_object().into_iter().flatten() {
        facts.insert(format!("printer.{key}"), fact(value));
    }
    facts.insert("printer.tool_count".into(), fact(&hardware["tool_count"]));

    // A material feeder such as the MMU. A printer without one is in "single mode".
    let feeder = hardware["feeders"].as_object().and_then(|feeders| feeders.values().next());
    let model = |key: &str| feeder.map(|feeder| if feeder["model"].is_object() { &feeder["model"][key] } else { &feeder[key] }).map(text);
    facts.insert("feeder.model".into(), model("model").unwrap_or_else(|| Value::String(String::new())));
    facts.insert("feeder.base_model".into(), model("base_model").unwrap_or_else(|| Value::String(String::new())));
    facts.insert("feeder.single_mode".into(), Value::String(if feeder.is_some() { "0" } else { "1" }.into()));

    for (key, value) in hardware["sheet"]["features"].as_object().into_iter().flatten() {
        facts.insert(format!("sheet.{key}"), fact(value));
    }
    facts.insert("sheet.type".into(), text(&hardware["sheet"]["type"]));

    let (tool, nozzle) = first_tool(hardware);
    for (key, value) in &tool {
        facts.insert(format!("tool.{key}"), fact(value));
    }
    (facts, nozzle)
}

/// A vendor's own description: its version, and its printers' names by id.
fn vendor_file(folder: &Path) -> (String, HashMap<String, String>) {
    let text = fs::read_to_string(folder.join("vendor.yaml")).unwrap_or_default();
    let mut version = String::new();
    let mut printers = HashMap::new();
    for document in serde_norway::Deserializer::from_str(&text) {
        let Ok(value) = Value::deserialize(document) else { continue };
        let text = |key: &str| value[key].as_str().map(str::to_string).or_else(|| value[key].as_f64().map(|n| n.to_string()));
        match value["kind"].as_str() {
            Some("vendor") => version = text("version").unwrap_or_default(),
            Some("printer") => {
                if let (Some(id), Some(name)) = (text("id"), text("name")) {
                    printers.insert(id, name);
                }
            }
            _ => {}
        }
    }
    (version, printers)
}

fn yaml_files(folder: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = fs::read_dir(folder)
        .map(|entries| entries.flatten().map(|entry| entry.path()).collect())
        .unwrap_or_default();
    files.retain(|path| path.is_file() && path.extension().is_some_and(|ext| ext == "yaml") && path.file_name().is_some_and(|name| name != "vendor.yaml"));
    files.sort();
    files
}

/// Reads the printers the user added (`physical_printer/*.json`) and, for each, the
/// filaments the presets of its vendor give it (`presets/local/<source>/<vendor>/*.yaml`).
pub(crate) fn load(config_dir: &Path) -> Result<Loaded> {
    let mut loaded = Loaded::default();
    let printers_dir = config_dir.join("physical_printer");
    let mut files: Vec<PathBuf> = fs::read_dir(&printers_dir)
        .map(|entries| entries.flatten().map(|entry| entry.path()).collect())
        .unwrap_or_default();
    files.retain(|path| path.extension().is_some_and(|ext| ext == "json"));
    files.sort();

    // For each vendor: its printers' names, its filament trees, and its printer trees.
    let mut vendors: HashMap<String, (HashMap<String, String>, Trees, Trees)> = HashMap::new();
    for path in files {
        // An unreadable printer is the slicer's business; skip rather than fail.
        let Ok(text) = fs::read_to_string(&path) else { continue };
        let Ok(printer) = serde_json::from_str::<Value>(&text) else { continue };
        let hardware = &printer["hw_config"];
        if hardware["technology"].as_str().is_some_and(|technology| !technology.eq_ignore_ascii_case("fff")) {
            continue;
        }
        let (Some(repo), Some(vendor)) = (hardware["repo_id"].as_str(), hardware["vendor_id"].as_str()) else { continue };
        let folder = format!("{repo}/{vendor}");
        if !vendors.contains_key(&folder) {
            let vendor_dir = config_dir.join("presets").join("local").join(repo).join(vendor);
            let (version, names) = vendor_file(&vendor_dir);
            if loaded.version.is_empty() {
                loaded.version = version;
            }
            let (mut filaments, mut printers) = (Vec::new(), Vec::new());
            for file in yaml_files(&vendor_dir) {
                let text = fs::read_to_string(&file).map_err(Error::read(&file))?;
                // Print presets are trees too, and far the larger part.
                if text.contains("kind: filament") || text.contains("kind: printer") {
                    for node in documents(&text) {
                        match node.kind.as_deref() {
                            Some("filament") => filaments.push(node),
                            Some("printer") => printers.push(node),
                            _ => {}
                        }
                    }
                }
            }
            vendors.insert(folder.clone(), (names, Trees::new(filaments), Trees::new(printers)));
        }
        let (names, _, printer_trees) = &vendors[&folder];

        let given = printer["physical_printer_user_given_name"].as_str().unwrap_or_default().trim();
        let set_up = hardware["config_name"].as_str().unwrap_or_default().trim();
        let mut name = if given.is_empty() { set_up.to_string() } else { given.to_string() };
        if name.is_empty() || loaded.printers.iter().any(|other| other.name == name) {
            continue;
        }
        // PrusaSlicer 2's settings are what a condition written for it asks about.
        let (mut facts, nozzle) = facts(hardware);
        let model_id = hardware["legacy_printer_model"].as_str().or(hardware["printer_id"].as_str()).unwrap_or_default().to_string();
        facts.insert("printer_model".into(), Value::String(model_id.clone()));
        facts.insert(CONFIG_NAME_FACT.into(), Value::String(set_up.to_string()));
        // The printer preset the hardware leads to carries the model's name as PrusaSlicer 2
        // has it ("Original Prusa i3 MK3S & MK3S+"), which is what people's results are filed under.
        let views = HashMap::from([(name.clone(), facts.clone())]);
        let preset = printer_trees.filaments(&PrinterView { presets: &views, name: &name }).into_iter().next();
        let model = preset
            .map(|preset| crate::system::preset_alias(&preset.name).to_string())
            .or_else(|| hardware["printer_id"].as_str().and_then(|id| names.get(id)).cloned())
            .unwrap_or_else(|| set_up.to_string());
        name.truncate(name.trim_end().len());
        loaded.printers.push(Printer { name, model, model_id, nozzle, facts, folder });
    }

    let views: HashMap<String, Map<String, Value>> =
        loaded.printers.iter().map(|printer| (printer.name.clone(), printer.facts.clone())).collect();
    for printer in &loaded.printers {
        let (_, trees, _) = &vendors[&printer.folder];
        let view = PrinterView { presets: &views, name: &printer.name };
        let mut shown = Vec::new();
        for preset in trees.filaments(&view) {
            shown.push(preset.name.clone());
            if loaded.filaments.contains_key(&preset.name) {
                continue;
            }
            let mut settings: Map<String, Value> = preset.values.iter().map(|(key, value)| (key.clone(), fact(value))).collect();
            settings.insert(CONDITION_KEY.to_string(), Value::String(joined_condition(&preset)));
            loaded.filaments.insert(preset.name.clone(), settings);
            loaded.typed.insert(preset.name.clone(), preset.values);
        }
        shown.dedup();
        loaded.shown.insert(printer.name.clone(), shown);
    }
    loaded.printers.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(loaded)
}

#[cfg(test)]
mod tests {
    use super::*;

    const TREE: &str = r#"
kind: filament
id: Generic PLA
name: Generic PLA
inherits:
- '*PLA*'
features:
  generic: true
condition: printer.base_model=~/(COREONE|MK3|MINI)/
values:
  filament_vendor: Generic
  temperature: 215
variants:
- condition: printer.base_model == "COREONE"
  id: one
  values:
    temperature: 220
  variants:
  - condition: tool.nozzle_diameter == 0.4
    name: Generic PLA @COREONE 0.4
    id: one04
    values:
      filament_max_volumetric_speed: 12
    variants:
    - condition: tool.nozzle_high_flow
      name: Generic PLA @COREONE HF0.4
      id: one04hf
      values:
        filament_max_volumetric_speed: 17
- condition: printer.base_model=~/(MK3|MK2.5)/
  id: mk3
  name: Generic PLA @MK2.5_MK3 0.4
  values:
    filament_max_volumetric_speed: 15
---
kind: filament
id: '*PLA*'
values:
  filament_type: PLA
  filament_density: 1.24
  cooling: 1
  start_filament_gcode: "M900 K0\n; two lines"
  idle_temperature:
variants:
- condition: sheet.type == "satin"
  values:
    bed_temperature: 60
- values:
    bed_temperature: 55
---
kind: filament
id: Only For An MMU
name: Only For An MMU
condition: feeder.base_model=~/.*MMU.*/ and ! feeder.single_mode
values:
  temperature: 200
---
kind: filament
id: Asks The Unknowable
name: Asks The Unknowable
condition: print.layer_height > 0.2
"#;

    fn printer(pairs: &[(&str, &str)]) -> HashMap<String, Map<String, Value>> {
        let mut facts: Map<String, Value> = pairs.iter().map(|(key, value)| (key.to_string(), Value::String(value.to_string()))).collect();
        for (key, value) in [("feeder.model", ""), ("feeder.base_model", ""), ("feeder.single_mode", "1")] {
            facts.entry(key).or_insert(Value::String(value.to_string()));
        }
        HashMap::from([("Test".to_string(), facts)])
    }

    fn given(pairs: &[(&str, &str)]) -> Vec<Reached> {
        let presets = printer(pairs);
        Trees::new(documents(TREE)).filaments(&PrinterView { presets: &presets, name: "Test" })
    }

    #[test]
    fn a_tree_gives_each_printer_the_filament_its_hardware_leads_to() {
        let high_flow = given(&[
            ("printer.base_model", "COREONE"),
            ("tool.nozzle_diameter", "0.4"),
            ("tool.nozzle_high_flow", "1"),
            ("sheet.type", "satin"),
        ]);
        let [preset] = high_flow.as_slice() else { panic!("one filament, not {}", high_flow.len()) };
        // The name gathers each variant's tag, the deepest first, as PrusaSlicer's does.
        assert_eq!(preset.name, "Generic PLA @COREONE HF0.4@COREONE 0.4");
        assert_eq!(preset.values["temperature"], 220, "a variant's value goes over its parent's");
        assert_eq!(preset.values["filament_max_volumetric_speed"], 17);
        assert_eq!(preset.values["filament_type"], "PLA", "and over what the tree inherits");
        assert_eq!(preset.values["bed_temperature"], 60);
        assert_eq!(preset.features["generic"], true);

        let old = given(&[("printer.base_model", "MK3"), ("tool.nozzle_diameter", "0.4"), ("tool.nozzle_high_flow", "0"), ("sheet.type", "pei_smooth")]);
        let [preset] = old.as_slice() else { panic!("one filament, not {}", old.len()) };
        assert_eq!(preset.name, "Generic PLA @MK2.5_MK3 0.4");
        assert_eq!(preset.values["temperature"], 215);
        assert_eq!(preset.values["bed_temperature"], 55, "the variant with no condition is what is left");
        // What it took to get here: the conditions that held, and not the ones passed over.
        let condition = joined_condition(preset);
        assert!(condition.contains("(printer.base_model=~/(COREONE|MK3|MINI)/)"), "{condition}");
        assert!(condition.contains(r#"!(printer.base_model == "COREONE")"#), "{condition}");
        let presets = printer(&[("printer.base_model", "MK3"), ("tool.nozzle_diameter", "0.4"), ("sheet.type", "pei_smooth")]);
        let view = PrinterView { presets: &presets, name: "Test" };
        assert_eq!(prusa::evaluate(&condition, &view), Some(true));
        let other = printer(&[("printer.base_model", "COREONE"), ("tool.nozzle_diameter", "0.4"), ("sheet.type", "satin")]);
        assert_eq!(prusa::evaluate(&condition, &PrinterView { presets: &other, name: "Test" }), Some(false));

        // A pattern has to match the whole model: MK3.5 is not MK3.
        assert!(given(&[("printer.base_model", "MK3.5"), ("tool.nozzle_diameter", "0.4"), ("sheet.type", "satin")]).is_empty());
        // A printer no variant is for keeps the tree's own preset.
        let mini = given(&[("printer.base_model", "MINI"), ("tool.nozzle_diameter", "0.4"), ("sheet.type", "satin")]);
        assert_eq!(mini.iter().map(|preset| preset.name.as_str()).collect::<Vec<_>>(), ["Generic PLA"]);
    }

    #[test]
    fn a_written_filament_reads_back_as_it_was_and_keeps_each_value_its_kind() {
        let found = given(&[("printer.base_model", "MK3"), ("tool.nozzle_diameter", "0.4"), ("sheet.type", "satin")]);
        let base = &found[0];
        let mut settings: BTreeMap<String, Value> = base.values.iter().map(|(key, value)| (key.clone(), Value::String(flat(value)))).collect();
        assert_eq!(settings["cooling"], "1");
        assert_eq!(settings["idle_temperature"], "nil");
        assert_eq!(settings["start_filament_gcode"], r"M900 K0\n; two lines", "one line, as PrusaSlicer 2 keeps it");
        settings.insert(CONDITION_KEY.into(), Value::String(joined_condition(base)));
        settings.insert("temperature".into(), Value::String("205".into()));
        settings.insert("filament_density".into(), Value::String("1.17".into()));
        settings.insert("filament_colour".into(), Value::String("#101012".into()));
        settings.remove("filament_vendor");
        settings.remove("filament_type");
        let shape = Shape { folder: "prusa-research-fff/PrusaResearch".into(), typed: base.values.clone() };

        let text = file_text("Test PLA @MK2.5_MK3 0.4", &base.name, "Polymaker", "PLA", &settings, &shape);
        assert_eq!(file_name(&shape, "Test PLA @MK2.5_MK3 0.4"), "prusa-research-fff/PrusaResearch/filament-Test PLA @MK2.5_MK3 0.4.yaml");
        let root: Value = serde_norway::from_str(&text).unwrap();
        let values = &root["variants"][0]["values"];
        assert_eq!(values["temperature"], 205, "a number stays a number");
        assert_eq!(values["filament_density"], 1.17);
        assert_eq!(values["cooling"], 1);
        assert_eq!(values["idle_temperature"], Value::Null);
        assert_eq!(values["start_filament_gcode"], "M900 K0\n; two lines");
        assert_eq!(values["filament_colour"], "#101012");
        assert_eq!(values["filament_vendor"], "Polymaker");
        assert!(values.get(CONDITION_KEY).is_none(), "the condition is the variant's, not a setting");

        let back = read(&text, "prusa-research-fff/PrusaResearch").unwrap();
        assert_eq!(back.name, "Test PLA @MK2.5_MK3 0.4");
        assert_eq!(back.base, "Generic PLA @MK2.5_MK3 0.4");
        assert_eq!(back.settings["temperature"], "205");
        assert_eq!(back.settings[CONDITION_KEY], settings[CONDITION_KEY]);
        // PrusaSlicer shows it for the printers its base is for, and no others.
        let trees = Trees::new(documents(&format!("{TREE}\n---\n{text}")));
        let names = |pairs: &[(&str, &str)]| -> Vec<String> {
            let presets = printer(pairs);
            trees.filaments(&PrinterView { presets: &presets, name: "Test" }).into_iter().map(|preset| preset.name).collect()
        };
        assert!(names(&[("printer.base_model", "MK3"), ("tool.nozzle_diameter", "0.4"), ("sheet.type", "satin")]).contains(&back.name));
        assert!(!names(&[("printer.base_model", "MINI"), ("tool.nozzle_diameter", "0.4"), ("sheet.type", "satin")]).contains(&back.name));
    }

    #[test]
    fn text_goes_back_to_the_kind_of_value_it_came_from() {
        assert_eq!(typed("temperature", "215", None), 215);
        assert_eq!(typed("filament_density", "1.24", None), 1.24);
        assert_eq!(typed("filament_notes", "215", None), "215", "notes are text whatever they say");
        assert_eq!(typed("filament_purge_multiplier", "100%", None), "100%");
        assert_eq!(typed("filament_cost", "25", Some(&Value::String("19.99".into()))), "25", "text in the file stays text");
        assert_eq!(typed("cooling", "0", Some(&Value::Bool(true))), false);
        assert_eq!(typed("some_list", "1,2", Some(&serde_json::json!([5, 6]))), serde_json::json!([1, 2]));
        assert_eq!(typed("idle_temperature", "nil", Some(&Value::Null)), Value::Null);
        assert_eq!(typed("idle_temperature", "70", Some(&Value::Null)), 70);
    }

    #[test]
    fn a_printer_is_described_to_conditions_as_prusaslicer_describes_it() {
        let hardware = serde_json::json!({
            "model": "MK3S", "base_model": "MK3", "tool_count": 1,
            "features": { "supports_mmu2s": true, "input_shaper": false },
            "tools": { "0": { "features": { "nozzle_high_flow": true, "nozzle_diameter": 0.6 } } },
            "sheet": { "type": "pei_smooth", "features": { "cold": false } }
        });
        let (facts, nozzle) = facts(&hardware);
        assert_eq!(nozzle, "HF0.6");
        assert_eq!(facts["printer.base_model"], "MK3");
        assert_eq!(facts["printer.supports_mmu2s"], "1");
        assert_eq!(facts["tool.nozzle_diameter"], "0.6");
        assert_eq!(facts["sheet.type"], "pei_smooth");
        assert_eq!(facts["feeder.single_mode"], "1", "no feeder: one material at a time");
        assert_eq!(facts["feeder.base_model"], "");
    }
}
