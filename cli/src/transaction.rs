use super::{Action, preview};
use clap::{Args, Subcommand};
use kextra_core::{
    Error, Result, config,
    transaction::{self as tx, Action as Op},
};
use serde_json::{Value, json};
use std::{
    io::Read,
    path::{Path, PathBuf},
};

#[derive(Args)]
pub struct Options {
    /// Existing private directory for receipts and backups
    #[arg(long)]
    state: PathBuf,
    /// Approval deadline in Unix seconds
    #[arg(long)]
    expires: u64,
}
#[derive(Subcommand)]
pub enum Edit {
    Set(preview::Settings),
    Configure(preview::Options),
    Copy {
        source: String,
        #[command(flatten)]
        targets: preview::Targets,
    },
    Prompts(preview::Targets),
}
impl Edit {
    fn operation(self) -> Result<Op> {
        Ok(Op::Apply(preview::edit(match self {
            Self::Set(o) => Action::Set(o),
            Self::Configure(o) => Action::ConfigureBoard {
                options: o,
                state: None,
            },
            Self::Copy { source, targets } => Action::Copy { source, targets },
            Self::Prompts(t) => Action::Prompts(t),
        })?))
    }
}
pub fn run(data: &Path, command: Action, machine: bool) -> Result<Value> {
    let plan = |o: Options, op| {
        let plan = tx::plan(data, &o.state, op, o.expires)?;
        Ok(json!({"unchanged":plan.unchanged(),"plan":plan}))
    };
    let response = |r: tx::Report| json!({"failed":r.failed(),"transaction":r});
    let result = match command {
        Action::Plan { options, edit } => plan(options, edit.operation()?)?,
        Action::RemoveLayer { options, run } => plan(options, Op::RemoveLayer(run))?,
        Action::Rollback { options, run } => plan(options, Op::Rollback(run))?,
        Action::Verify { state, run } => response(tx::verify(data, &state, &run)?),
        Action::Apply {
            state,
            closed: true,
        } => {
            let mut bytes = vec![];
            std::io::stdin()
                .take(8 * 1024 * 1024 + 1)
                .read_to_end(&mut bytes)
                .map_err(|_| Error::Approval)?;
            if bytes.len() > 8 * 1024 * 1024 {
                return Err(Error::Approval);
            }
            let receipt = config::parse(&bytes).map_err(|_| Error::Approval)?;
            response(tx::apply(data, &state, &receipt)?)
        }
        _ => return Err(Error::Usage),
    };
    if !machine {
        println!("{result:#}")
    }
    Ok(result)
}
