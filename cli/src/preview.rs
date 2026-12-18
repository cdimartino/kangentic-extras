use clap::Args;
use kextra_core::{
    Error, Result, Store,
    preview::{self, Configure, Operation},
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
    /// Base ID@version from kextra definitions
    #[arg(long)]
    preset: Option<String>,
    /// Repeat for layer IDs from kextra definitions
    #[arg(long)]
    layer: Vec<String>,
}
#[derive(Args)]
pub struct Settings {
    #[command(flatten)]
    targets: Targets,
    #[arg(long, conflicts_with = "group")]
    column: Vec<String>,
    #[arg(long, requires = "group", conflicts_with = "config")]
    map: Option<PathBuf>,
    #[arg(long, required = true)]
    set: Vec<String>,
}
fn split(action: super::Action) -> Result<(Targets, Operation, Option<PathBuf>)> {
    use super::Action::*;
    let (t, op, map) = match action {
        ConfigureBoard {
            options: o,
            state: None,
        }
        | Audit(o) => (
            o.targets,
            Operation::Configure(Configure {
                directory: if o.preset.is_some() || !o.layer.is_empty() {
                    kextra_core::transaction::definitions::directory()?
                } else {
                    None
                },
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
        Set(o) => (o.targets, preview::settings(o.column, &o.set)?, o.map),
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
    let mut edit = edit(action)?;
    // Read-only previews historically accept repeated board names.
    if let kextra_core::transaction::Scope::Boards(names) = &mut edit.scope {
        names.sort();
        names.dedup();
    }
    let reports = preview::preview(store, &edit.request()?)?;
    if !machine {
        for p in &reports {
            println!(
                "Board {} — {} changes",
                super::clean(&p.board_id),
                p.changes.len()
            );
            for (key, digest) in &p.definitions {
                println!("  {key} SHA-256 {digest}");
            }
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

impl Options {
    pub fn interactive(&self) -> bool {
        self.targets.board.is_empty()
            && !self.targets.all
            && self.targets.group.is_none()
            && self.template.is_none()
            && self.profile.is_none()
            && self.preset.is_none()
            && self.layer.is_empty()
    }
    pub fn config(&self) -> Option<PathBuf> {
        self.targets.config.clone()
    }
}
