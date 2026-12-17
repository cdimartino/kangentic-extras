use crate::{
    Error, Result,
    config::{self, Destination, Fields},
    preview::{Configure, Plan},
    storage::Lane,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

const STAGES: [&str; 8] = [
    "To Do",
    "Planning",
    "Executing",
    "Code Review",
    "Testing",
    "PR Review",
    "Merge",
    "Done",
];
const ROLES: [&str; 8] = [
    "todo",
    "planning",
    "executing",
    "code_review",
    "testing",
    "pr_review",
    "merge",
    "done",
];
const ASTRA: &str = "astra-delivery@1";
pub(crate) const LAYER: &str = "with-plannotator-approvals";
const SURFACES: [&str; 6] = [
    "entryPrompt",
    "firstMessage",
    "turnEnd",
    "recovery",
    "revision",
    "handoff",
];
const BEGIN: &str = "<!-- kextra:begin -->";
const END: &str = "<!-- kextra:end -->";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Preset {
    name: String,
    version: u32,
    agent: String,
    model: String,
    route: Vec<String>,
    instructions: BTreeMap<String, String>,
}
fn preset() -> Result<Preset> {
    let p: Preset = config::parse(include_bytes!("../presets/astra-delivery.json"))?;
    if p.name != "astra-delivery"
        || p.version != 1
        || p.route != STAGES
        || p.agent != "codex"
        || p.model != "gpt-6.3-astra"
        || p.instructions.len() != 6
        || STAGES[1..7]
            .iter()
            .any(|s| p.instructions.get(*s).is_none_or(|i| i.trim().is_empty()))
    {
        return Err(Error::Schema);
    }
    Ok(p)
}
pub fn validate(options: &Configure) -> Result<()> {
    if options.preset.as_deref().is_some_and(|s| s != ASTRA)
        || options.layers.len() > 1
        || options.layers.iter().any(|s| s != LAYER)
    {
        return Err(Error::Schema);
    }
    Ok(())
}

fn resolve<'a>(lanes: &'a [Lane], dest: &Destination) -> Result<Vec<&'a Lane>> {
    let mut seen = BTreeSet::new();
    let mut labels = BTreeSet::from(STAGES);
    for (stage, aliases) in &dest.aliases {
        if !STAGES.contains(&stage.as_str())
            || aliases
                .iter()
                .any(|s| s.trim().is_empty() || !labels.insert(s))
        {
            return Err(Error::Conflict);
        }
    }
    let mut route = vec![];
    for (stage, role) in STAGES.into_iter().zip(ROLES) {
        let aliases = dest.aliases.get(stage);
        let lane = crate::exact(lanes.iter().filter(|l| {
            l.role.as_deref() == Some(role)
                || l.column.name == stage
                || aliases.is_some_and(|a| a.contains(&l.column.name))
        }))?;
        if lane.role.as_deref().is_some_and(|r| r != role) || !seen.insert(&lane.column.id) {
            return Err(Error::Conflict);
        }
        route.push(lane);
    }
    Ok(route)
}

// Only return the managed range. Never echo the surrounding private prompt.
pub(crate) fn section(text: &str) -> Result<(Option<Value>, bool)> {
    let (managed, other) = match text.split_once(BEGIN) {
        None => (None, text.to_owned()),
        Some((prefix, tail)) => {
            let (body, suffix) = tail.split_once(END).ok_or(Error::Conflict)?;
            if body.contains(BEGIN) {
                return Err(Error::Conflict);
            }
            (
                Some(json!(format!("{BEGIN}{body}{END}"))),
                format!("{prefix}{suffix}"),
            )
        }
    };
    if other.contains("<!-- kextra:") {
        return Err(Error::Conflict);
    }
    // Arbitrary human instructions cannot be proven compatible by keyword matching.
    Ok((managed, !other.trim().is_empty()))
}

fn instructions(stage: &str) -> &'static str {
    match stage {
        "Planning" => {
            "Verify interactive native /plan and read-only mode. Preserve completed plans. Automatically open each original or revised proposal privately in local Plannotator. Remove stale links. Require reachable clickable card link, show it on launch failure and offer retry. Only explicit current board/task/session/revision approval advances once. Return private feedback to this same agent. No second native confirmation."
        }
        "Executing" => {
            "Accept the exact approved plan only. Private revision requests invalidate delivery evidence. Repeat independent review and Testing."
        }
        "Code Review" => "Require a fresh isolated independent review after fixes.",
        "Testing" => "Pass only tested revisions automatically to PR Review without owner wait.",
        "PR Review" => {
            "Automatically open a private Plannotator guided diff with reading order, file explanations, risks, tests, rollback and PR link. Require explicit current board/task/repository/PR/head/base/review revision approval. Reuse the PR after changes. Return private feedback to Executing."
        }
        _ => {
            "Recheck the live guided approval and exact tested PR before guarded merge. Verify integration before Done."
        }
    }
}

pub fn compose(
    plan: &mut Plan,
    lanes: &[Lane],
    dest: &Destination,
    options: &Configure,
    live: bool,
) -> Result<()> {
    let route = resolve(lanes, dest)?;
    let layer = !options.layers.is_empty();
    let base = options.preset.as_ref().map(|_| preset()).transpose()?;
    let inv = dest.inventory.as_ref();
    if let Some(i) = inv {
        if i.board_id != plan.report.board_id
            || !crate::policy::destination(&i.account, &i.repository, &i.branch)
            || i.columns
                .keys()
                .any(|id| !lanes.iter().any(|l| l.column.id == *id))
        {
            return Err(Error::Conflict);
        }
        for row in i.columns.values() {
            for (field, value) in row {
                if live && field == "ruleOrder" && value.is_array() {
                    continue;
                }
                if !SURFACES.contains(&field.as_str())
                    && !matches!(
                        field.as_str(),
                        "next" | "changes" | "agent" | "model" | "mode" | "permissions" | "wait"
                    )
                {
                    plan.report
                        .blockers
                        .insert("unsupported workflow inventory field".into());
                } else if !value.is_string() {
                    return Err(Error::Invalid);
                }
            }
        }
        if i.locked {
            plan.report.blockers.insert("Locked route. Preview an editable copy and migrate tasks with owner review. Keep original tasks intact.".into());
        }
    } else {
        plan.report
            .blockers
            .insert("Missing verified workflow inventory and destination mapping".into());
    }
    let mut required = BTreeSet::from([
        "routes",
        "waits",
        "readonlyPlan",
        "interactivePlan",
        "independentReview",
        "checks",
        "guardedMerge",
        "liveState",
        "privateFeedback",
        "singlePR",
        "mainVerification",
        "managedPrompts",
    ]);
    if layer {
        required.extend(["plannotator", "cardLink", "revisionReceipts", "guidedDiff"]);
    }
    if base.is_some() {
        required.extend(["agent", "model", "autoSpawn", "maxAgents"]);
    }
    for feature in required {
        plan.report.prerequisites.insert(feature.into());
        if !inv.is_some_and(|i| i.capabilities.contains(feature)) {
            plan.report
                .blockers
                .insert(format!("unsupported {feature}"));
        }
    }
    if !live {
        plan.report
            .blockers
            .insert("Live enforcement unavailable in snapshot mode".into());
    } else {
        plan.report.prerequisites.insert("ruleOrder".into());
        if !inv.is_some_and(|i| i.capabilities.contains("ruleOrder")) {
            return Err(Error::Blocked);
        }
        let order: Vec<_> = route.iter().map(|l| &l.column.id).collect();
        let current: Vec<_> = lanes
            .iter()
            .filter(|l| order.contains(&&l.column.id))
            .map(|l| &l.column.id)
            .collect();
        let existing = inv
            .and_then(|i| i.columns.get(&route[0].column.id))
            .and_then(|row| row.get("ruleOrder"));
        if existing.is_some_and(|v| v != &json!(order) && v != &json!(current)) {
            return Err(Error::Conflict);
        }
        plan.propose(
            &route[0].column.id,
            "ruleOrder",
            existing,
            json!(order),
            if base.is_some() { ASTRA } else { LAYER },
        );
    }
    // A mixed collection of managed prompts can indicate an interrupted
    // migration. A new plan must not silently claim or repair that state.
    let mut managed_versions = BTreeSet::new();
    let empty = Fields::new();
    for (idx, lane) in route.iter().enumerate() {
        let stage = STAGES[idx];
        let col = &lane.column;
        let id = &col.id;
        plan.report.stages.insert(stage.into(), id.clone());
        let evidence = inv.and_then(|i| i.columns.get(id));
        if evidence.is_none() {
            plan.report
                .blockers
                .insert(format!("missing inventory {stage}"));
        }
        let row = evidence.unwrap_or(&empty);
        if idx == 7 && row.contains_key("next")
            || !matches!(stage, "PR Review" | "Code Review") && row.contains_key("changes")
        {
            plan.report
                .blockers
                .insert(format!("unexpected route {stage}"));
        }
        if matches!(idx, 0 | 7) {
            // Endpoint automation can bypass the reviewed route. Keep it
            // intact and surface it for inspection without echoing its text.
            for field in SURFACES {
                if row
                    .get(field)
                    .and_then(Value::as_str)
                    .is_some_and(|s| !s.trim().is_empty())
                {
                    plan.report
                        .blockers
                        .insert(format!("review endpoint {stage} {field}"));
                }
            }
        }
        if idx == 7 {
            continue;
        }
        let source = if base.is_some() { ASTRA } else { LAYER };
        let next = &route[idx + 1].column.id;
        if let Some(existing) = row.get("next")
            && existing != next
            && !(live
                && stage == "Testing"
                && existing == &route[6].column.id
                && row.get("wait") == Some(&json!("native")))
        {
            plan.report
                .blockers
                .insert(format!("conflicting route {stage}"));
        }
        plan.propose(id, "next", row.get("next"), json!(next), source);
        if idx == 0 {
            continue;
        }
        if let Some(p) = &base {
            plan.set(col, "autoSpawn", json!(true), ASTRA)?;
            if stage == "Merge" {
                plan.set(col, "maxAgents", json!(1), ASTRA)?;
            }
            plan.propose(id, "agent", row.get("agent"), json!(p.agent), ASTRA);
            plan.propose(id, "model", row.get("model"), json!(p.model), ASTRA);
        }
        if stage == "Planning" {
            if base.is_none() && row.get("agent") != Some(&json!("codex")) {
                plan.report
                    .blockers
                    .insert("Verify Codex Planning agent".into());
            }
            plan.propose(id, "mode", row.get("mode"), json!("plan"), source);
            if row.get("permissions") != Some(&json!("read-only")) {
                plan.report
                    .blockers
                    .insert("Verify read-only Planning permissions".into());
            }
        }
        if matches!(stage, "Code Review" | "PR Review") {
            let back = &route[2].column.id;
            if row.get("changes").is_some_and(|v| v != back) {
                plan.report
                    .blockers
                    .insert(format!("conflicting revision route {stage}"));
            }
            plan.propose(id, "changes", row.get("changes"), json!(back), source);
        }
        if matches!(stage, "Planning" | "PR Review" | "Testing") {
            let wait = row.get("wait");
            if wait.is_some_and(|v| {
                !matches!(v.as_str(), Some("none" | "native" | "plannotator"))
                    || (stage == "Testing"
                        && v != "none"
                        && !(live
                            && v == "native"
                            && row.get("next") == Some(&json!(route[6].column.id))))
                    || (!layer && v == "plannotator")
            }) {
                plan.report
                    .blockers
                    .insert(format!("conflicting wait {stage}"));
            }
            if base.is_some() {
                plan.propose(
                    id,
                    "wait",
                    wait,
                    json!(if stage == "Testing" { "none" } else { "native" }),
                    ASTRA,
                );
            }
            if layer {
                plan.propose(
                    id,
                    "wait",
                    wait,
                    json!(if stage == "Testing" {
                        "none"
                    } else {
                        "plannotator"
                    }),
                    LAYER,
                );
            }
        }
        for field in SURFACES {
            let text = match row.get(field) {
                Some(v) => v.as_str().ok_or(Error::Invalid)?,
                None => "",
            };
            let (managed, conflict) = section(text)?;
            if !layer
                && managed
                    .as_ref()
                    .and_then(Value::as_str)
                    .is_some_and(|m| m.contains(instructions(stage)))
            {
                plan.report.blockers.insert(format!(
                    "remove layer with verified receipt {stage} {field}"
                ));
            }
            if live {
                managed_versions.insert(match &managed {
                    None => 0,
                    Some(value)
                        if value
                            .as_str()
                            .is_some_and(|v| v.contains(instructions(stage))) =>
                    {
                        2
                    }
                    Some(_) => 1,
                });
                if managed_versions.len() > 1 {
                    return Err(Error::Conflict);
                }
            }
            if live
                && let Some(value) = &managed
                && let Some(p) = &base
            {
                let native = format!("{BEGIN}\n{}\n{END}", p.instructions[stage]);
                let layered = format!(
                    "{BEGIN}\n{}\n{}\n{END}",
                    p.instructions[stage],
                    instructions(stage)
                );
                if value != &native && value != &layered {
                    return Err(Error::Conflict);
                }
            }
            if conflict {
                plan.report
                    .blockers
                    .insert(format!("review unmanaged {stage} {field}"));
            }
            let mut body = String::new();
            if let Some(p) = &base {
                body.push_str(&p.instructions[stage]);
                plan.propose(
                    id,
                    field,
                    managed.as_ref(),
                    json!(format!("{BEGIN}\n{body}\n{END}")),
                    ASTRA,
                );
            }
            if layer {
                let standalone = format!("{BEGIN}\n{}\n{END}", instructions(stage));
                if base.is_none() && managed.as_ref().is_some_and(|m| m != &standalone) {
                    plan.report
                        .blockers
                        .insert(format!("verify managed base {stage} {field}"));
                    continue;
                }
                if !body.is_empty() {
                    body.push('\n');
                }
                body.push_str(instructions(stage));
                plan.propose(
                    id,
                    field,
                    managed.as_ref(),
                    json!(format!("{BEGIN}\n{body}\n{END}")),
                    LAYER,
                );
            }
        }
    }
    if live && !managed_versions.contains(&0) {
        let inventory = inv.ok_or(Error::Blocked)?;
        let gate = if managed_versions.contains(&2) {
            "plannotator"
        } else {
            "native"
        };
        for (idx, wait) in [(1, gate), (4, "none"), (5, gate)] {
            if inventory
                .columns
                .get(&route[idx].column.id)
                .and_then(|r| r.get("wait"))
                != Some(&json!(wait))
            {
                return Err(Error::Conflict);
            }
        }
        for idx in [3, 5] {
            if inventory
                .columns
                .get(&route[idx].column.id)
                .and_then(|r| r.get("changes"))
                != Some(&json!(route[2].column.id))
            {
                return Err(Error::Conflict);
            }
        }
        for pair in route.windows(2) {
            if inventory
                .columns
                .get(&pair[0].column.id)
                .and_then(|r| r.get("next"))
                != Some(&json!(pair[1].column.id))
            {
                return Err(Error::Conflict);
            }
        }
        if inventory
            .columns
            .get(&route[0].column.id)
            .and_then(|r| r.get("ruleOrder"))
            != Some(&json!(
                route.iter().map(|lane| &lane.column.id).collect::<Vec<_>>()
            ))
        {
            return Err(Error::Conflict);
        }
    }
    for lane in lanes {
        if !plan.report.stages.values().any(|id| id == &lane.column.id) {
            plan.report.skipped.insert(lane.column.name.clone());
        }
    }
    Ok(())
}

pub fn audit(plan: &mut Plan, lanes: &[Lane], options: &Configure) {
    if options.preset.is_none() {
        return;
    }
    for lane in lanes {
        let col = &lane.column;
        for stage in &STAGES[1..7] {
            if plan.report.stages.get(*stage) == Some(&col.id) {
                plan.audit(col, "autoSpawn", &json!(true));
                if *stage == "Merge" {
                    plan.audit(col, "maxAgents", &json!(1));
                }
            }
        }
    }
}

#[test]
fn managed_boundaries() {
    let block = format!("{BEGIN}keep{END}");
    assert_eq!(section(&block).unwrap(), (Some(json!(block)), false));
    assert_eq!(
        section(&format!("human gate{block}private")).unwrap(),
        (Some(json!(block)), true)
    );
    for invalid in [
        BEGIN.into(),
        END.into(),
        format!("{block}{block}"),
        format!("{BEGIN}{block}"),
    ] {
        assert!(section(&invalid).is_err());
    }
}

pub(crate) fn surface(field: &str) -> bool {
    SURFACES.contains(&field)
}
