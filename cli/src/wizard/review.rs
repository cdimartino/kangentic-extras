use kextra_core::{
    Error, Result, Store,
    preview::{self, Operation, Preview, Request, Selection},
    transaction::{self as tx, Action, Plan},
};
use std::time::{SystemTime, UNIX_EPOCH};

pub struct Screen {
    pub lines: Vec<String>,
    pub plan: Option<Plan>,
}

fn event(stage: &str, field: &str) -> &'static str {
    match field {
        "firstMessage" => "initialization",
        "entryPrompt" => "entry",
        "turnEnd" if stage == "Planning" => "proposal completion",
        "turnEnd" => "turn completion",
        "recovery" => "retry",
        "revision" => "changes requested",
        "handoff" => "handoff",
        _ => "setting",
    }
}
fn describe(
    lines: &mut Vec<String>,
    p: &Preview,
    store: &Store,
    request: Option<&Request>,
) -> Result<()> {
    let project = store
        .projects()
        .iter()
        .find(|pr| pr.id == p.board_id)
        .ok_or(Error::Stale)?;
    let name = &project.name;
    lines.push(format!(
        "Board {name} [{}] / {} changes",
        p.board_id,
        p.changes.len()
    ));
    for (key, digest) in &p.definitions {
        lines.push(format!("Definition {key} / SHA-256 {digest}"));
    }
    if let Some(r) = request {
        if let Selection::Group(g) = &r.selection {
            lines.push(format!(
                "Group mapping / {}",
                g.get(name).ok_or(Error::Stale)?
            ));
        }
        if let Some(dest) = r.config.boards.get(name)
            && matches!(r.operation, Operation::Configure(_))
        {
            lines.push(format!(
                "Exceptions / {}",
                serde_json::json!(dest.exceptions)
            ));
            if !p.stages.is_empty()
                && let Some(inv) = &dest.inventory
            {
                lines.push(format!(
                    "Account {} / target {} / branch {}",
                    inv.account, inv.repository, inv.branch
                ));
            }
        }
    }
    if !p.stages.is_empty() {
        lines.push(format!("Mapped stages / {}", serde_json::json!(p.stages)));
    }
    for (label, items) in [
        ("Blocked", &p.blockers),
        ("Risk", &p.risks),
        ("Skipped", &p.skipped),
        ("Requires", &p.prerequisites),
    ] {
        for s in items {
            lines.push(format!("{label} / {s}"));
        }
    }
    let board = if p.stages.is_empty() {
        Some(store.inspect(name)?)
    } else {
        None
    };
    for c in p.changes.iter().chain(&p.matched) {
        let stage = p
            .stages
            .iter()
            .find(|(_, id)| **id == c.target)
            .map(|(stage, _)| stage.as_str())
            .or_else(|| {
                board
                    .as_ref()?
                    .columns
                    .iter()
                    .find(|col| col.id == c.target)
                    .map(|col| col.name.as_str())
            })
            .unwrap_or("Board");
        let field = &c.field;
        let action = if c.delete {
            "Delete"
        } else if c.current == c.proposed {
            "Unchanged"
        } else {
            "Change"
        };
        lines.push(format!(
            "{action} / {stage} [{}] / {} / {field} / {} over {:?}",
            c.target,
            event(stage, field),
            c.source,
            c.overridden
        ));
        if c.delete || c.current != c.proposed {
            lines.push(format!(
                "- {}{}",
                if c.present {
                    ""
                } else {
                    "no local override / "
                },
                c.current
            ));
            lines.push(if c.delete {
                "+ <absent>".into()
            } else {
                format!("+ {}", c.proposed)
            });
        }
    }
    Ok(())
}

fn context(lines: &mut Vec<String>, r: &Request, reports: &[Preview]) {
    if let Operation::Configure(o) = &r.operation {
        if let Some(source) = &o.template {
            lines.push(format!("Template {source} / exact work-column names"));
        }
        if reports.iter().any(|p| !p.stages.is_empty()) {
            let base = o
                .preset
                .as_deref()
                .or(o.profile.as_deref())
                .unwrap_or("configured defaults");
            let plannotator = reports.iter().any(|p| {
                p.changes
                    .iter()
                    .chain(&p.matched)
                    .any(|c| c.source == "with-plannotator-approvals")
            });
            let mut selections = o.layers.clone();
            if plannotator {
                selections.retain(|id| id != "with-plannotator-approvals");
                selections.insert(0, "With Plannotator approvals @1".into());
            }
            let layer = if selections.is_empty() {
                "off".into()
            } else {
                selections.join(", ")
            };
            lines.extend([
                format!("Base {base} / Layers {layer} / managed prompts v{}",preview::PROMPT_REVISION),
                "To Do > Planning (wait) > Executing > Code Review > Testing > PR Review (wait) > Merge > Done".into(),
                "After passing Testing, PR Review automatically creates or updates one PR only for the authorized account and target. Changes return to Executing for fresh review and tests.".into(),
                "Native approval without Plannotator. With Plannotator, require a connected private guided review for the exact head and base. Hold if unavailable. Never bypass approval.".into(),
                "Locked active routes require a separately reviewed migration. Snapshot cannot enforce workflow writes.".into(),
            ]);
        }
    }
}

pub fn prepare(w: &super::Wizard, action: Action) -> Result<Screen> {
    let store = &w.store;
    let state = w.state;
    let mut lines = vec![];
    let mut request = None;
    let mut reports = vec![];
    if let Action::Apply(edit) = &action {
        let mut r = edit.request()?;
        reports = w.preview_reports(&mut r)?;
        context(&mut lines, &r, &reports);
        request = Some(r);
    }
    let blocked = reports.iter().any(|p| !p.blockers.is_empty());
    let mut plan = None;
    let mut count = 0;
    let mut restart = false;
    if blocked {
        lines.push("Blocked / resolve conflicts and prerequisites first".into());
    } else if let Some(state) = state {
        let expires = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| Error::Approval)?
            .as_secs()
            + 900;
        let review = |action| {
            #[cfg(test)]
            if let Some(engine) = w.transactions {
                return engine.review(action, expires);
            }
            tx::review(w.data, state, action, expires)
        };
        match review(action) {
            Ok(batch) => {
                if serde_json::json!(reports) != serde_json::json!(batch.previews)
                    && request.is_some()
                {
                    return Err(Error::Stale);
                }
                reports = batch.previews;
                count = batch.restores.len();
                for restore in batch.restores {
                    restart |= restore.may_start_agents;
                    lines.push(format!("Restore {} / exact file SHA-256", restore.board));
                    lines.push(format!(
                        "- {}",
                        restore.current_hash.as_deref().unwrap_or("<absent>")
                    ));
                    lines.push(format!(
                        "+ {}",
                        restore.original_hash.as_deref().unwrap_or("<absent>")
                    ));
                    for change in restore.changes {
                        lines.push(format!("Rollback / {}", change.pointer));
                        for (sign, value) in [("-", change.current), ("+", change.original)] {
                            lines.push(format!(
                                "{sign} {}",
                                value.map_or_else(|| "<absent>".into(), |v| v.to_string())
                            ));
                        }
                    }
                }
                if !batch.plan.unchanged() {
                    lines.push(format!(
                        "Digest {} / expires {} UTC Unix seconds",
                        batch.plan.digest(),
                        batch.plan.expires()
                    ));
                    plan = Some(batch.plan);
                }
            }
            Err(e @ Error::RemovalPolicy { .. }) => lines.push(format!("Blocked / {e}")),
            Err(e) if request.is_some() => lines.push(format!("Blocked / {e}")),
            Err(e) => return Err(e),
        }
    } else if request.is_none() {
        return Err(Error::Storage);
    } else {
        lines.push("Preview only / supply --state for approval".into());
    }
    if restart
        || reports.iter().any(|p| {
            p.changes
                .iter()
                .any(|c| c.field == "autoSpawn" && c.proposed == true)
        })
    {
        lines.insert(0, "Warning / automatic starts may launch agents".into());
    }
    for p in &reports {
        count += p.changes.len();
        describe(&mut lines, p, store, request.as_ref())?;
    }
    let unit = if count == 1 { "change" } else { "changes" };
    lines.insert(0, format!("{count} pending {unit}"));
    Ok(Screen { lines, plan })
}
