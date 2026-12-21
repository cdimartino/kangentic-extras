//! Shared Configure Board contract. No operation here applies a change.
pub use crate::workflow::PROMPT_REVISION;
use crate::{
    Board, Column, Error, Result, Store,
    config::{self, Config, Fields, Rules},
    prompts,
    transaction::definitions::{self, Instruction},
    workflow,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    os::unix::fs::MetadataExt,
    path::PathBuf,
};

#[derive(Clone, Serialize, Deserialize)]
pub enum Selection {
    All,
    Boards(Vec<String>),
    Group(BTreeMap<String, String>),
}
#[derive(Clone, Serialize, Deserialize, Default)]
pub struct Configure {
    pub template: Option<String>,
    pub profile: Option<String>,
    pub preset: Option<String>,
    pub layers: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub directory: Option<PathBuf>,
}
#[derive(Clone, Serialize, Deserialize)]
pub enum Operation {
    Configure(Configure),
    Set {
        column: Option<String>,
        fields: Fields,
    },
    SetColumns {
        columns: Vec<String>,
        fields: Fields,
    },
    Prompts,
}
pub fn settings(columns: Vec<String>, values: &[String]) -> Result<Operation> {
    let fields = config::settings(values)?;
    Ok(if columns.len() > 1 {
        Operation::SetColumns { columns, fields }
    } else {
        Operation::Set {
            column: columns.into_iter().next(),
            fields,
        }
    })
}

pub struct Request {
    pub selection: Selection,
    pub operation: Operation,
    pub config: Config,
}

#[derive(Deserialize, Serialize, Clone, Debug, PartialEq)]
pub struct Change {
    pub target: String,
    pub field: String,
    pub current: Value,
    pub proposed: Value,
    /// A missing override must be deleted on restore, even for a null effective value.
    pub present: bool,
    pub delete: bool,
    pub source: String,
    pub overridden: Vec<String>,
    /// The layer may override a base setting proposed in the same preview.
    pub base_value: Option<Value>,
}
#[derive(Deserialize, Serialize, Clone, Default)]
pub struct Preview {
    pub board_id: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub definitions: BTreeMap<String, String>,
    pub changes: Vec<Change>,
    pub matched: Vec<Change>,
    pub skipped: BTreeSet<String>,
    pub risks: BTreeSet<String>,
    pub prerequisites: BTreeSet<String>,
    pub blockers: BTreeSet<String>,
    pub confirmation_required: bool,
    pub stages: BTreeMap<String, String>,
}
#[derive(Default)]
pub(crate) struct Plan {
    pub report: Preview,
    pub local: Rules,
    edits: BTreeMap<(String, String), Change>,
}
impl Plan {
    pub fn propose(
        &mut self,
        id: &str,
        key: &str,
        current: Option<&Value>,
        value: Value,
        source: &str,
    ) {
        let entry = self
            .edits
            .entry((id.into(), key.into()))
            .or_insert_with(|| Change {
                target: id.into(),
                field: key.into(),
                current: current.cloned().unwrap_or_default(),
                proposed: Value::Null,
                present: current.is_some(),
                delete: false,
                source: String::new(),
                overridden: vec![],
                base_value: None,
            });
        if !entry.source.is_empty() {
            entry.base_value = Some(entry.proposed.clone());
            entry.overridden.push(entry.source.clone());
        }
        entry.source = source.into();
        entry.proposed = value;
    }
    pub fn set(&mut self, col: &Column, key: &str, value: Value, source: &str) -> Result<()> {
        config::setting(key, &value)?;
        let local = self.local.get(&col.id).and_then(|r| r.get(key)).cloned();
        let effective = local
            .clone()
            .unwrap_or_else(|| json!(col.settings)[key].clone());
        self.propose(&col.id, key, Some(&effective), value, source);
        if let Some(change) = self.edits.get_mut(&(col.id.clone(), key.into())) {
            change.present = local.is_some();
        }
        Ok(())
    }
    fn rules(&mut self, board: &Board, rules: &Rules, source: &str) -> Result<()> {
        for (name, fields) in rules {
            let col = board.column(name)?;
            for (k, v) in fields {
                self.set(col, k, v.clone(), source)?;
            }
        }
        Ok(())
    }
    pub fn audit(&mut self, col: &Column, k: &str, required: &Value) {
        let key = (col.id.clone(), k.into());
        let snapshot = json!(col.settings);
        let current = self
            .local
            .get(&col.id)
            .and_then(|r| r.get(k))
            .unwrap_or(&snapshot[k]);
        if current != required {
            self.report
                .risks
                .insert(format!("policy drift {} {k}", col.id));
        }
        if self.edits.get(&key).map_or(current, |c| &c.proposed) != required {
            self.report
                .blockers
                .insert(format!("policy violation {} {k}", col.id));
        }
    }
    fn finish(mut self) -> Preview {
        for c in self.edits.into_values() {
            if c.current == c.proposed {
                self.report.matched.push(c);
            } else {
                if c.field == "autoSpawn" && c.proposed == true {
                    self.report
                        .risks
                        .insert(format!("automatic start {}", c.target));
                }
                self.report.changes.push(c);
            }
        }
        self.report.confirmation_required = !self.report.changes.is_empty();
        self.report
    }
}

/// Construct an inverse patch from a trusted, confirmed application receipt.
/// Recompute the same preview first to bind each managed value to its current ID.
pub fn remove_layer(applied: &Preview, observed: &Preview) -> Result<Vec<Change>> {
    if applied.board_id.is_empty()
        || applied.board_id != observed.board_id
        || applied.definitions != observed.definitions
        || (applied.stages.is_empty() && applied.definitions.is_empty())
        || applied.stages != observed.stages
    {
        return Err(Error::Conflict);
    }
    // A prompt upgrade does not authorize restoring pre-existing private gates.
    // Removing only the prompts would leave approval behavior inconsistent.
    if applied
        .changes
        .iter()
        .any(|c| c.source == workflow::LAYER && workflow::surface(&c.field))
        && applied
            .matched
            .iter()
            .any(|c| c.source == workflow::LAYER && c.field == "wait" && c.current == "plannotator")
    {
        return Err(Error::Conflict);
    }
    let mut undo = vec![];
    for edit in applied.changes.iter().chain(&applied.matched).filter(|c| {
        c.source == workflow::LAYER || c.source.starts_with("layer/") || c.source == "board-health"
    }) {
        let now = crate::exact(
            observed
                .matched
                .iter()
                .filter(|c| c.target == edit.target && c.field == edit.field),
        )?;
        if (!now.present && (edit.present || edit.current != edit.proposed))
            || now.current != edit.proposed
            || now.source != edit.source
            || now.base_value != edit.base_value
        {
            return Err(Error::Conflict);
        }
        if edit.current == edit.proposed {
            // Validate pre-existing layer values without claiming ownership.
            continue;
        }
        let previous = edit
            .base_value
            .clone()
            .unwrap_or_else(|| edit.current.clone());
        if previous != now.current {
            undo.push(Change {
                current: now.current.clone(),
                proposed: previous,
                present: true,
                source: "remove-layer".into(),
                overridden: vec![],
                base_value: None,
                delete: !edit.present && edit.base_value.is_none(),
                ..edit.clone()
            });
        }
    }
    Ok(undo)
}

fn folder(board: &Board) -> Result<PathBuf> {
    let path = &board.project.local_folder;
    let real = path.canonicalize().map_err(|_| Error::Invalid)?;
    if !real.is_dir()
        || real.parent().is_none()
        || real
            .ancestors()
            .any(|p| p.join("core/src/lib.rs").is_file() && p.join("bin/kextra").is_file())
        || std::fs::symlink_metadata(path)
            .map_err(|_| Error::Invalid)?
            .is_symlink()
        || path
            .components()
            .any(|c| c == std::path::Component::ParentDir)
    {
        return Err(Error::Invalid);
    }
    Ok(real)
}
/// Audit the rendered inverse against the same snapshot used for composition.
/// Deleted overrides inherit the column setting, just as in a forward preview.
pub(crate) fn audit_removal(board: &Board, policy: &Rules, local: &Value) -> Result<()> {
    let restored = overrides(local)?;
    for (label, fields) in policy {
        let column = board.column(label)?;
        let defaults = json!(column.settings);
        for (field, required) in fields {
            if restored
                .get(&column.id)
                .and_then(|row| row.get(field))
                .unwrap_or(&defaults[field])
                != required
            {
                return Err(Error::RemovalPolicy {
                    board: board.project.id.clone(),
                    column: column.id.clone(),
                    field: field.clone(),
                });
            }
        }
    }
    Ok(())
}

pub(crate) fn overrides(local: &Value) -> Result<Rules> {
    let mut rows = Rules::new();
    if let Some(cols) = local.get("columns") {
        for row in cols.as_array().ok_or(Error::Invalid)? {
            let id = row["id"]
                .as_str()
                .filter(|s| !s.is_empty())
                .ok_or(Error::Invalid)?;
            let mut values = Fields::new();
            for key in ["autoSpawn", "handoffContext", "maxAgents"] {
                if let Some(v) = row.get(key) {
                    config::setting(key, v)?;
                    values.insert(key.into(), v.clone());
                }
            }
            if rows.insert(id.into(), values).is_some() {
                return Err(Error::Ambiguous);
            }
        }
    }
    Ok(rows)
}
pub fn preview(store: &Store, request: &Request) -> Result<Vec<Preview>> {
    compose(store, request, false, |_, dir| {
        config::optional(&dir.join("kangentic.local.json"))
    })
}

pub(crate) fn compose(
    store: &Store,
    request: &Request,
    live: bool,
    read: impl FnMut(&str, &std::path::Path) -> Result<Value>,
) -> Result<Vec<Preview>> {
    let resolved = definitions::resolve(&request.operation)?;
    Ok(compose_resolved(store, request, &resolved, live, read)?
        .into_iter()
        .map(|(_, report)| report)
        .collect())
}

pub(crate) fn compose_resolved(
    store: &Store,
    request: &Request,
    resolved: &definitions::Resolved,
    live: bool,
    mut read: impl FnMut(&str, &std::path::Path) -> Result<Value>,
) -> Result<Vec<(Board, Preview)>> {
    let config = &request.config;
    config.validate()?;
    let names: BTreeSet<_> = match &request.selection {
        Selection::All => store.projects().iter().map(|p| p.name.clone()).collect(),
        Selection::Boards(v) => v.iter().cloned().collect(),
        Selection::Group(g) => g.keys().cloned().collect(),
    };
    if names.is_empty() {
        return Err(Error::Missing);
    }

    let mut reports = vec![];
    let mut template = None;
    if let Some(name) = &resolved.options.template {
        let source = store.inspect(name)?;
        source.settings()?;
        folder(&source)?;
        template = Some(source);
    }
    for name in names {
        let workflow = resolved.workflow();
        let inventory = workflow.then(|| store.inventory(&name)).transpose()?;
        let board = if let Some(lanes) = &inventory {
            Board {
                project: crate::exact(store.projects().iter().filter(|p| p.name == name))?.clone(),
                columns: lanes
                    .iter()
                    .filter(|l| l.role.is_none())
                    .map(|l| l.column.clone())
                    .collect(),
            }
        } else {
            store.inspect(&name)?
        };
        let dir = folder(&board)?;
        // A shared local file also affects registrations outside the selection.
        let target = dir.metadata().map_err(|_| Error::Invalid)?;
        if template
            .as_ref()
            .is_some_and(|t| t.project.id == board.project.id)
            || store.projects().iter().any(|other| {
                other.id != board.project.id
                    && other
                        .local_folder
                        .metadata()
                        .is_ok_and(|m| (m.dev(), m.ino()) == (target.dev(), target.ino()))
            })
        {
            return Err(Error::Conflict);
        }
        let local = read(&board.project.id, &dir)?;
        let mut plan = Plan {
            local: overrides(&local)?,
            ..Plan::default()
        };
        plan.report.board_id = board.project.id.clone();
        match &request.operation {
            Operation::Prompts => (),
            Operation::Set { column, fields } => {
                let label = match (&request.selection, column) {
                    (Selection::Group(g), None) => &g[&name],
                    (_, Some(c)) => c,
                    _ => return Err(Error::Usage),
                };
                if fields.is_empty() {
                    return Err(Error::Usage);
                }
                let col = board.column(label)?;
                for (k, v) in fields {
                    plan.set(col, k, v.clone(), "explicit")?;
                }
            }
            Operation::SetColumns { columns, fields } => {
                if columns.is_empty()
                    || fields.is_empty()
                    || columns.iter().collect::<BTreeSet<_>>().len() != columns.len()
                {
                    return Err(Error::Usage);
                }
                for label in columns {
                    let col = board.column(label)?;
                    for (key, value) in fields {
                        plan.set(col, key, value.clone(), "explicit")?;
                    }
                }
            }
            Operation::Configure(_) => {
                let options = &resolved.options;
                let default = Default::default();
                let dest = config.boards.get(&name).unwrap_or(&default);
                if let Some(source) = &template {
                    board.settings()?;
                    for col in &source.columns {
                        match board.column(&col.name) {
                            Ok(target) => {
                                for (k, v) in json!(col.settings).as_object().expect("settings") {
                                    plan.set(
                                        target,
                                        k,
                                        v.clone(),
                                        &format!("template/{}", source.project.id),
                                    )?;
                                }
                            }
                            Err(Error::Missing) => {
                                plan.report.skipped.insert(col.name.clone());
                            }
                            Err(e) => return Err(e),
                        }
                    }
                }
                if let Some(profile) = options.profile.as_ref().or(dest.profile.as_ref()) {
                    if options.preset.is_some() {
                        return Err(Error::Conflict);
                    }
                    for p in config.order(profile)? {
                        plan.rules(&board, &config.profiles[p].columns, &format!("profile/{p}"))?;
                    }
                }
                if let Some(lanes) = &inventory {
                    workflow::compose(&mut plan, lanes, dest, options, live)?;
                }
                plan.rules(&board, &dest.exceptions, "exception")?;
                if let Some(lanes) = inventory {
                    workflow::audit(&mut plan, &lanes, options);
                }
            }
        }
        plan.report.definitions.clone_from(&resolved.digests);
        for (source, op) in &resolved.edits {
            match op {
                Instruction::BoardHealth {} => prompts::health(&mut plan, &dir, &local)?,
                Instruction::Prompt { id, name, message } => {
                    let desired =
                        json!({"id":format!("kextra-local-{id}"),"name":name,"message":message});
                    prompts::sync(&mut plan, &dir, &local, desired, source)?;
                }
                Instruction::Set {
                    column,
                    field,
                    value,
                } => {
                    let col = board.column(column)?;
                    if plan.edits.contains_key(&(col.id.clone(), field.clone())) {
                        return Err(Error::Conflict);
                    }
                    plan.set(col, field, value.clone(), source)?;
                }
                Instruction::AstraDelivery {} | Instruction::Plannotator {} => {
                    return Err(Error::Schema);
                }
            }
        }
        let mut prompt_names = BTreeSet::new();
        for change in plan.edits.values().filter(|c| c.field == "prompts") {
            if !prompt_names.insert(change.proposed["name"].as_str().ok_or(Error::Invalid)?) {
                return Err(Error::Conflict);
            }
        }
        for (label, rules) in &config.policy {
            for (k, v) in rules {
                plan.audit(board.column(label)?, k, v);
            }
        }
        reports.push((board, plan.finish()));
    }
    Ok(reports)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Lane, Settings,
        config::{Destination, Inventory},
    };

    fn workflow_preview(dest: &Destination, base: bool) -> Preview {
        let lanes = [
            "To Do",
            "Planning",
            "Executing",
            "Code Review",
            "Testing",
            "PR Review",
            "Merge",
            "Done",
        ]
        .into_iter()
        .enumerate()
        .map(|(idx, name)| Lane {
            role: None,
            column: Column {
                id: idx.to_string(),
                name: name.into(),
                settings: Settings {
                    auto_spawn: false,
                    handoff_context: false,
                    max_agents: None,
                },
            },
        })
        .collect::<Vec<_>>();
        let options = Configure {
            preset: base.then(|| "astra-delivery@1".into()),
            layers: vec![workflow::LAYER.into()],
            ..Default::default()
        };
        let mut plan = Plan::default();
        plan.report.board_id = "sample".into();
        workflow::compose(&mut plan, &lanes, dest, &options, false).unwrap();
        plan.finish()
    }

    #[test]
    fn reversible_only_with_verified_current_values() {
        for base in [false, true] {
            let inventory = Inventory {
                board_id: "sample".into(),
                account: "demo".into(),
                repository: "demo/fixture".into(),
                branch: "topic".into(),
                capabilities: BTreeSet::new(),
                locked: false,
                columns: Rules::new(),
            };
            let mut dest = Destination {
                inventory: Some(inventory),
                ..Default::default()
            };
            let first = workflow_preview(&dest, base);
            for change in &first.changes {
                if !matches!(change.field.as_str(), "autoSpawn" | "maxAgents") {
                    dest.inventory
                        .as_mut()
                        .unwrap()
                        .columns
                        .entry(change.target.clone())
                        .or_default()
                        .insert(change.field.clone(), change.proposed.clone());
                }
            }
            let mut observed = workflow_preview(&dest, base);
            assert!(observed.changes.iter().all(|c| c.source != workflow::LAYER));
            let undo = remove_layer(&first, &observed).unwrap();
            let wait = undo
                .iter()
                .find(|c| c.target == "1" && c.field == "wait")
                .unwrap();
            if base {
                assert_eq!(wait.proposed, "native");
                assert!(undo.iter().all(|c| !c.delete));
            } else {
                assert!(wait.delete);
                assert!(undo.iter().all(|c| c.delete));
            }
            let repeated = workflow_preview(&dest, base);
            assert!(remove_layer(&repeated, &observed).unwrap().is_empty());
            observed.board_id = "another".into();
            assert!(remove_layer(&first, &observed).is_err());
            dest.inventory
                .as_mut()
                .unwrap()
                .columns
                .get_mut("1")
                .unwrap()
                .insert("wait".into(), json!("manual"));
            let drift = workflow_preview(&dest, base);
            assert!(remove_layer(&first, &drift).is_err());
            assert!(remove_layer(&repeated, &drift).is_err());
        }
    }
}
