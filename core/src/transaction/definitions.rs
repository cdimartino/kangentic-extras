//! Declarative configuration. Files can request only operations implemented here.
use super::{Dir, Stamp, hash};
use crate::{
    Error, Result, config,
    preview::{Configure, Operation},
    workflow,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    env, fs,
    path::{Path, PathBuf},
};

const BUNDLED: [&[u8]; 3] = [
    include_bytes!("../../definitions/astra-delivery.json"),
    include_bytes!("../../definitions/with-plannotator-approvals.json"),
    include_bytes!("../../definitions/board-health.json"),
];

#[derive(Deserialize, Clone)]
#[serde(tag = "op", rename_all = "camelCase", deny_unknown_fields)]
pub(crate) enum Instruction {
    AstraDelivery {},
    Plannotator {},
    BoardHealth {},
    Set {
        column: String,
        field: String,
        value: Value,
    },
    Prompt {
        id: String,
        name: String,
        message: String,
    },
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Definition {
    format: u32,
    id: String,
    version: u32,
    description: String,
    #[serde(default)]
    requires: Vec<String>,
    operations: Vec<Instruction>,
}
#[derive(Serialize, Clone)]
pub struct Choice {
    pub id: String,
    pub version: u32,
    pub description: String,
    pub base: bool,
    pub local: bool,
    pub requires: Vec<String>,
    pub digest: String,
}
struct Entry {
    choice: Choice,
    ops: Vec<Instruction>,
    file: Option<(PathBuf, Stamp)>,
}
fn identifier(id: &str) -> bool {
    id.len() <= 64
        && id.starts_with(|c: char| c.is_ascii_lowercase())
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}
fn label(s: &str) -> bool {
    !s.trim().is_empty()
        && s.trim() == s
        && s.chars().count() <= 128
        && !s
            .chars()
            .any(|c| c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
}

#[derive(Default)]
struct Registry(BTreeMap<String, Entry>);

impl Registry {
    fn add(&mut self, bytes: &[u8], file: Option<(PathBuf, Stamp)>) -> Result<()> {
        if bytes.len() > 256 * 1024 || self.0.len() >= 128 {
            return Err(Error::Invalid);
        }
        let d: Definition = config::parse(bytes)?;
        if d.format != 1
            || d.version == 0
            || !identifier(&d.id)
            || !label(&d.description)
            || d.operations.is_empty()
            || d.operations.len() > 64
            || d.requires.len() > 64
            || d.requires.iter().collect::<BTreeSet<_>>().len() != d.requires.len()
        {
            return Err(Error::Schema);
        }
        let mut base = false;
        for op in &d.operations {
            match op {
                Instruction::Set {
                    column,
                    field,
                    value,
                } if label(column) => config::setting(field, value)?,
                Instruction::Prompt { id, name, message }
                    if identifier(id)
                        && label(name)
                        && name.chars().count() <= 80
                        && !message.trim().is_empty()
                        && message.encode_utf16().count() <= 20000
                        && !message
                            .chars()
                            .any(|c| c.is_control() && !matches!(c, '\n' | '\t')) => {}
                Instruction::AstraDelivery {}
                    if d.operations.len() == 1 && d.requires.is_empty() =>
                {
                    base = true
                }
                Instruction::Plannotator {} | Instruction::BoardHealth {} => (),
                _ => return Err(Error::Invalid),
            }
        }
        // Asset edits invalidate approvals even when a descriptor stays the same.
        let mut digest = hash(bytes);
        for op in &d.operations {
            let asset: &[u8] = match op {
                Instruction::AstraDelivery {} | Instruction::Plannotator {} => {
                    include_bytes!("../../presets/astra-delivery.json")
                }
                Instruction::BoardHealth {} => include_bytes!("../../../prompts/board-health.md"),
                _ => continue,
            };
            digest = hash(format!("{digest}{}", hash(asset)).as_bytes());
        }
        let choice = Choice {
            id: d.id.clone(),
            version: d.version,
            description: d.description,
            base,
            local: file.is_some(),
            requires: d.requires,
            digest,
        };
        if self
            .0
            .insert(
                d.id,
                Entry {
                    choice,
                    ops: d.operations,
                    file,
                },
            )
            .is_some()
        {
            return Err(Error::Ambiguous);
        }
        Ok(())
    }
    fn load(path: Option<&Path>) -> Result<Self> {
        let mut r = Self::default();
        for bytes in BUNDLED {
            r.add(bytes, None)?;
        }
        if let Some(path) = path {
            let dir = Dir::open(path)?;
            dir.private()?;
            for item in fs::read_dir(path).map_err(|_| Error::Storage)? {
                let file = item.map_err(|_| Error::Storage)?.path();
                if file.extension().is_none_or(|ext| ext != "json") {
                    continue;
                }
                let name = file
                    .file_name()
                    .and_then(|s| s.to_str())
                    .ok_or(Error::Invalid)?;
                let (stamp, bytes) = dir.read(name)?.ok_or(Error::Stale)?;
                if stamp.mode & 0o022 != 0 {
                    return Err(Error::Storage);
                }
                r.add(&bytes, Some((file, stamp)))?;
            }
        }
        let mut done = BTreeSet::new();
        for id in r.0.keys() {
            r.visit(id, &mut BTreeSet::new(), &mut done)?;
        }
        Ok(r)
    }
    fn visit(
        &self,
        id: &str,
        stack: &mut BTreeSet<String>,
        done: &mut BTreeSet<String>,
    ) -> Result<()> {
        if done.contains(id) {
            return Ok(());
        }
        if !stack.insert(id.into()) {
            return Err(Error::Conflict);
        }
        let entry = self.0.get(id).ok_or(Error::Schema)?;
        for dep in &entry.choice.requires {
            let (key, version) = dep.split_once('@').ok_or(Error::Schema)?;
            let parent = self.0.get(key).ok_or(Error::Schema)?;
            if parent.choice.base || parent.choice.version.to_string() != version {
                return Err(Error::Schema);
            }
            self.visit(key, stack, done)?;
        }
        stack.remove(id);
        done.insert(id.into());
        Ok(())
    }
}

pub fn directory() -> Result<Option<PathBuf>> {
    let Some(root) = env::var_os("XDG_CONFIG_HOME")
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
    else {
        return Ok(None);
    };
    let dir = root.join("kextra/layers");
    if !dir.is_absolute() {
        return Err(Error::Storage);
    }
    match dir.symlink_metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Ok(m) if m.is_dir() => Ok(Some(dir.canonicalize().map_err(|_| Error::Storage)?)),
        _ => Err(Error::Storage),
    }
}

pub fn choices(path: Option<&Path>) -> Result<Vec<Choice>> {
    let mut items: Vec<_> = Registry::load(path)?
        .0
        .into_values()
        .map(|e| e.choice)
        .collect();
    items.sort_by_key(|e| (e.local, e.id != workflow::LAYER));
    Ok(items)
}

#[derive(Default)]
pub(crate) struct Resolved {
    pub options: Configure,
    pub digests: BTreeMap<String, String>,
    pub(super) files: Vec<(PathBuf, Stamp)>,
    pub edits: Vec<(String, Instruction)>,
}
impl Resolved {
    pub fn workflow(&self) -> bool {
        self.options.preset.is_some() || !self.options.layers.is_empty()
    }
    pub fn prompts(&self) -> bool {
        self.edits
            .iter()
            .any(|(_, op)| matches!(op, Instruction::BoardHealth {} | Instruction::Prompt { .. }))
    }
}
pub(crate) fn resolve(operation: &Operation) -> Result<Resolved> {
    let mut out = Resolved::default();
    let options = match operation {
        Operation::Configure(o) => o.clone(),
        Operation::Prompts => Configure {
            layers: vec!["board-health".into()],
            ..Default::default()
        },
        _ => return Ok(out),
    };
    out.options.template = options.template;
    out.options.profile = options.profile;
    if options.layers.is_empty() && options.preset.is_none() {
        return Ok(out);
    }
    let mut registry = Registry::load(options.directory.as_deref())?;
    let mut ids = BTreeSet::new();
    if let Some(preset) = options.preset {
        let (id, v) = preset.split_once('@').ok_or(Error::Schema)?;
        let base = &registry.0.get(id).ok_or(Error::Schema)?.choice;
        if !base.base || base.version.to_string() != v {
            return Err(Error::Schema);
        }
        registry.visit(id, &mut BTreeSet::new(), &mut ids)?;
    }
    let mut explicit = BTreeSet::new();
    for layer in &options.layers {
        if !explicit.insert(layer) || registry.0.get(layer).is_none_or(|e| e.choice.base) {
            return Err(Error::Schema);
        }
        registry.visit(layer, &mut BTreeSet::new(), &mut ids)?;
    }
    let mut keys = BTreeSet::new();
    for id in ids {
        let entry = registry.0.remove(&id).ok_or(Error::Schema)?;
        let key = format!("{id}@{}", entry.choice.version);
        out.digests.insert(key.clone(), entry.choice.digest);
        if let Some(file) = entry.file {
            out.files.push(file)
        }
        for op in entry.ops {
            let target = match &op {
                Instruction::AstraDelivery {} => {
                    out.options.preset = Some(workflow::ASTRA.into());
                    continue;
                }
                Instruction::Plannotator {} => {
                    out.options.layers.push(workflow::LAYER.into());
                    continue;
                }
                Instruction::BoardHealth {} => "prompt:board-health".into(),
                Instruction::Set { column, field, .. } => format!("column:{column}:{field}"),
                Instruction::Prompt { id, .. } => format!("prompt:local-{id}"),
            };
            if !keys.insert(target) {
                return Err(Error::Conflict);
            }
            out.edits.push((format!("layer/{key}"), op));
        }
    }
    workflow::validate(&out.options)?;
    Ok(out)
}
