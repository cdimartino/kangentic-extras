use clap::Args;
use kextra_core::{
    Error, Result, Store,
    config::{self, Groups},
    preview::{self, Configure, Operation, Request, Selection},
};
use serde_json::{Value, json};
use std::path::PathBuf;

#[derive(Args)]
pub struct Targets {
    #[arg(long,conflicts_with_all=["all","group"])]
    board: Vec<String>,
    #[arg(long, conflicts_with = "group")]
    all: bool,
    #[arg(long)]
    group: Option<String>,
    /// External private profile configuration
    #[arg(long)]
    config: Option<PathBuf>,
}
#[derive(Args)]
pub struct Options {
    #[command(flatten)]
    targets: Targets,
    #[arg(long)]
    template: Option<String>,
    #[arg(long, conflicts_with = "preset")]
    profile: Option<String>,
    /// Explicitly select astra-delivery@1
    #[arg(long)]
    preset: Option<String>,
    /// Opt in to with-plannotator-approvals
    #[arg(long)]
    layer: Vec<String>,
}
#[derive(Args)]
pub struct Settings {
    #[command(flatten)]
    targets: Targets,
    #[arg(long, conflicts_with = "group")]
    column: Option<String>,
    #[arg(long, requires = "group", conflicts_with = "config")]
    map: Option<PathBuf>,
    #[arg(long, required = true)]
    set: Vec<String>,
}
fn split(action: super::Action) -> Result<(Targets, Operation, Option<PathBuf>)> {
    use super::Action::*;
    let (t, op, map) = match action {
        ConfigureBoard(o) | Audit(o) => (
            o.targets,
            Operation::Configure(Configure {
                template: o.template,
                profile: o.profile,
                preset: o.preset,
                layers: o.layer,
            }),
            None,
        ),
        Copy { source, targets } => (
            targets,
            Operation::Configure(Configure {
                template: Some(source),
                ..Default::default()
            }),
            None,
        ),
        Set(o) => (
            o.targets,
            Operation::Set {
                column: o.column,
                fields: config::settings(&o.set)?,
            },
            o.map,
        ),
        Prompts(t) => (t, Operation::Prompts, None),
        _ => return Err(Error::Usage),
    };
    Ok((t, op, map))
}
pub fn edit(action: super::Action) -> Result<kextra_core::transaction::Edit> {
    use kextra_core::transaction::{Edit, Scope};
    let (t, operation, map) = split(action)?;
    let scope = if let Some(group) = t.group {
        Scope::Group(group)
    } else if t.all {
        Scope::All
    } else if !t.board.is_empty() {
        Scope::Boards(t.board)
    } else {
        return Err(Error::Usage);
    };
    Ok(Edit {
        scope,
        operation,
        map,
        config: t.config,
    })
}

pub fn run(store: &Store, action: super::Action, machine: bool) -> Result<Value> {
    let (t, op, map) = split(action)?;
    let config: config::Config = t
        .config
        .as_deref()
        .map(config::read)
        .transpose()?
        .unwrap_or_default();
    let selection = if let Some(group) = t.group {
        config.validate()?;
        let external: Groups = map
            .as_deref()
            .map(config::read)
            .transpose()?
            .unwrap_or_default();
        let groups = if map.is_some() {
            &external
        } else {
            &config.groups
        };
        Selection::Group(groups.get(&group).ok_or(Error::Missing)?.clone())
    } else if t.all {
        Selection::All
    } else if !t.board.is_empty() {
        Selection::Boards(t.board)
    } else {
        return Err(Error::Usage);
    };
    let reports = preview::preview(
        store,
        &Request {
            selection,
            operation: op,
            config,
        },
    )?;
    if !machine {
        for p in &reports {
            println!(
                "Board {} — {} changes",
                super::clean(&p.board_id),
                p.changes.len()
            );
            for c in &p.changes {
                println!(
                    "  {} / {}  {} -> {}  [{} over {}]",
                    super::clean(&c.target),
                    c.field,
                    c.current,
                    c.proposed,
                    c.source,
                    json!(c.overridden)
                );
            }
            for (label, items) in [
                ("Skip", &p.skipped),
                ("Risk", &p.risks),
                ("Requires", &p.prerequisites),
                ("Blocked", &p.blockers),
            ] {
                for item in items {
                    println!("  {label} {}", super::clean(item));
                }
            }
        }
        println!("Preview only. No changes written.");
    }
    Ok(json!({"preview":reports}))
}
