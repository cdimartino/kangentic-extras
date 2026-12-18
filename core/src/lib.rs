//! Read-only access to closed Kangentic snapshots.
#[cfg(test)]
extern crate self as kextra_core;
pub mod config;
pub mod health;
pub mod policy;
pub mod preview;
mod prompts;
mod storage;
pub mod transaction;
mod workflow;
use serde::Serialize;
use std::{collections::BTreeMap, num::NonZeroU64, path::PathBuf};
pub use storage::{Lane, Store};
use thiserror::Error;

#[derive(Debug, Error, Serialize, Clone)]
#[serde(rename_all = "snake_case")]
pub enum Error {
    #[error("Configure requires interactive input and output on a working terminal")]
    Terminal,
    #[error("Independent approval missing, invalid or expired")]
    Approval,
    #[error("Approval already consumed")]
    Replay,
    #[error("Transaction precondition changed")]
    Stale,
    #[error("Unsafe or inaccessible transaction storage")]
    Storage,
    #[error("Incomplete or unverifiable recovery evidence")]
    Recovery,
    #[error("Resolve preview blockers before applying")]
    Blocked,
    #[error("Removal violates policy on board {board} column {column} field {field}")]
    RemovalPolicy {
        board: String,
        column: String,
        field: String,
    },
    #[error("Invalid arguments or missing home directory")]
    Usage,
    #[error("Profile inheritance cycle: {0}")]
    Cycle(String),
    #[error("Missing parent profile")]
    Parent,
    #[error("Migrate legacy board prompts in Kangentic first")]
    Legacy,
    #[error("Duplicate JSON key")]
    Duplicate,
    #[error("Conflicting managed values")]
    Conflict,
    #[error("No matching board or column")]
    Missing,
    #[error("Name matches multiple entries")]
    Ambiguous,
    #[error("Database missing or inaccessible")]
    Database,
    #[error("Use a closed, checkpointed database snapshot")]
    Snapshot,
    #[error("Incompatible database schema or storage type")]
    Schema,
    #[error("Invalid identity, path or setting")]
    Invalid,
}

impl Error {
    pub fn status(&self) -> u8 {
        match self {
            Self::Usage => 2,
            Self::Missing | Self::Ambiguous => 3,
            Self::Database | Self::Snapshot => 4,
            _ => 5,
        }
    }
}
pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Serialize, Clone)]
pub struct Project {
    pub id: String,
    pub name: String,
    #[serde(skip)]
    pub local_folder: PathBuf,
}

#[derive(Debug, Serialize, PartialEq, Eq, Copy, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    pub auto_spawn: bool,
    pub handoff_context: bool,
    pub max_agents: Option<NonZeroU64>,
}

#[derive(Debug, Serialize, Clone)]
pub struct Column {
    pub id: String,
    pub name: String,
    pub settings: Settings,
}

#[derive(Debug, Serialize, Clone)]
pub struct Board {
    pub project: Project,
    pub columns: Vec<Column>,
}

pub fn exact<T>(mut matches: impl Iterator<Item = T>) -> Result<T> {
    let item = matches.next().ok_or(Error::Missing)?;
    if matches.next().is_some() {
        return Err(Error::Ambiguous);
    }
    Ok(item)
}

impl Board {
    pub fn column(&self, name: &str) -> Result<&Column> {
        exact(self.columns.iter().filter(|c| c.name == name))
    }
    fn settings(&self) -> Result<BTreeMap<&str, Settings>> {
        let mut map = BTreeMap::new();
        for c in &self.columns {
            if map.insert(c.name.as_str(), c.settings).is_some() {
                return Err(Error::Ambiguous);
            }
        }
        Ok(map)
    }
}

#[derive(Debug, Serialize, Clone)]
pub struct Difference<'a> {
    pub name: &'a str,
    pub left: Option<Settings>,
    pub right: Option<Settings>,
}

pub fn diff<'a>(left: &'a Board, right: &'a Board) -> Result<Vec<Difference<'a>>> {
    let left = left.settings()?;
    let right = right.settings()?;
    let names: std::collections::BTreeSet<_> = left.keys().chain(right.keys()).copied().collect();
    Ok(names
        .into_iter()
        .filter_map(|name| {
            let left = left.get(name).copied();
            let right = right.get(name).copied();
            (left != right).then_some(Difference { name, left, right })
        })
        .collect())
}

pub fn data_dir(
    explicit: Option<PathBuf>,
    env: Option<PathBuf>,
    home: Option<PathBuf>,
    xdg: Option<PathBuf>,
    mac: bool,
) -> Result<PathBuf> {
    let dir = explicit.or(env).unwrap_or_else(|| {
        if mac {
            PathBuf::from("~/Library/Application Support/kangentic")
        } else {
            xdg.unwrap_or_else(|| PathBuf::from("~/.config"))
                .join("kangentic")
        }
    });
    if let Ok(rest) = dir.strip_prefix("~") {
        return Ok(home.ok_or(Error::Usage)?.join(rest));
    }
    if dir.as_os_str().is_empty() {
        return Ok(".".into());
    }
    Ok(dir)
}

#[test]
fn defaults() {
    let resolve = |mac, xdg| data_dir(None, None, Some("/sample".into()), xdg, mac).unwrap();
    assert_eq!(
        resolve(true, Some("/override".into())),
        PathBuf::from("/sample/Library/Application Support/kangentic")
    );
    assert_eq!(
        resolve(false, None),
        PathBuf::from("/sample/.config/kangentic")
    );
    assert_eq!(
        resolve(false, Some("/override".into())),
        PathBuf::from("/override/kangentic")
    );
}
