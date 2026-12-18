//! Closed-snapshot transactions. No public caller can install a verifier,
//! supply "live" capabilities, or skip re-planning.
mod build;
mod engine;
mod files;
pub mod mcp;
mod patch;
#[cfg(test)]
mod tests;
use crate::{
    Error, Result, Store, config,
    preview::{self, Operation, Preview, Selection},
};
use files::{Dir, Id, Stamp};
use ring::{
    digest,
    rand::{SecureRandom, SystemRandom},
    signature,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Serialize, Deserialize, Clone)]
pub enum Scope {
    Boards(Vec<String>),
    Group(String),
    All,
}
#[derive(Serialize, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Edit {
    pub scope: Scope,
    pub operation: Operation,
    pub config: Option<PathBuf>,
    pub map: Option<PathBuf>,
}
#[derive(Serialize, Deserialize, Clone)]
pub enum Action {
    Apply(Edit),
    RemoveLayer(String),
    Rollback(String),
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
struct Target {
    board: String,
    path: PathBuf,
    parent: Id,
    before: Option<Stamp>,
    after: Option<String>,
    mode: u32,
    group: Option<u32>,
    preview: Value,
    capabilities: Option<String>,
}
impl Target {
    fn changed(&self) -> bool {
        self.before.as_ref().map(|s| &s.hash) != self.after.as_ref()
    }
    fn dir(&self) -> Result<Dir> {
        let dir = Dir::open(self.path.parent().ok_or(Error::Storage)?)?;
        dir.destination()?;
        if dir.id()? != self.parent {
            return Err(Error::Stale);
        }
        Ok(dir)
    }
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
struct Body {
    version: u32,
    action: Action,
    nonce: String,
    expires: u64,
    data: PathBuf,
    state: PathBuf,
    state_id: Id,
    adapter: String,
    layer_version: u32,
    sources: BTreeMap<PathBuf, Value>,
    targets: Vec<Target>,
}
#[derive(Serialize, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Plan {
    body: Body,
    digest: String,
}
impl Plan {
    fn new(body: Body) -> Result<Self> {
        let mut value = serde_json::to_value(&body).map_err(|_| Error::Invalid)?;
        value.sort_all_objects();
        Ok(Self {
            digest: hash(&encode(&value)?),
            body,
        })
    }
    pub fn unchanged(&self) -> bool {
        !self.body.targets.iter().any(Target::changed)
    }
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Receipt {
    plan: Plan,
    signature: String,
}

#[derive(Serialize, PartialEq, Debug)]
#[serde(rename_all = "snake_case")]
pub enum Evidence {
    Verified,
    Mismatched,
    PendingReload,
    Unknown,
}
#[derive(Serialize, Default)]
pub struct Report {
    run: String,
    completed: Vec<String>,
    untouched: Vec<String>,
    uncertain: Vec<String>,
    persisted: BTreeMap<String, Evidence>,
    effective: BTreeMap<String, Evidence>,
    error: Option<Error>,
}
impl Report {
    pub fn failed(&self) -> bool {
        self.error.is_some()
            || !self.uncertain.is_empty()
            || self
                .persisted
                .values()
                .chain(self.effective.values())
                .any(|v| *v == Evidence::Mismatched)
    }
}
fn encode<T: Serialize>(v: &T) -> Result<Vec<u8>> {
    serde_json::to_vec(v).map_err(|_| Error::Invalid)
}
fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
pub(crate) fn hash(bytes: &[u8]) -> String {
    hex(digest::digest(&digest::SHA256, bytes).as_ref())
}
fn validate_id(s: &str) -> Result<()> {
    if s.len() != 64 || !s.bytes().all(|b| matches!(b,b'a'..=b'f'|b'0'..=b'9')) {
        return Err(Error::Invalid);
    }
    Ok(())
}
fn authenticate(r: &Receipt, key: &[u8]) -> Result<()> {
    validate_id(&r.plan.body.nonce)?;
    if r.plan.body.version != 1
        || Plan::new(r.plan.body.clone())?.digest != r.plan.digest
        || r.signature.len() != 128
        || !r.signature.is_ascii()
    {
        return Err(Error::Approval);
    }
    let sig = (0..128)
        .step_by(2)
        .map(|i| u8::from_str_radix(&r.signature[i..i + 2], 16).map_err(|_| Error::Approval))
        .collect::<Result<Vec<_>>>()?;
    signature::UnparsedPublicKey::new(&signature::ED25519, key)
        .verify(
            format!("kextra-human-v1:{}", r.plan.digest).as_bytes(),
            &sig,
        )
        .map_err(|_| Error::Approval)
}
fn trust() -> Result<Vec<u8>> {
    use std::os::unix::fs::MetadataExt;
    let path = Path::new(if cfg!(target_os = "macos") {
        "/private/etc/kextra/approver.pub"
    } else {
        "/etc/kextra/approver.pub"
    });
    for p in path.ancestors() {
        let m = p.symlink_metadata().map_err(|_| Error::Approval)?;
        if m.uid() != 0
            || m.mode() & 0o022 != 0
            || m.is_symlink()
            || (p == path && (!m.is_file() || m.nlink() != 1 || m.len() != 32))
        {
            return Err(Error::Approval);
        }
    }
    std::fs::read(path).map_err(|_| Error::Approval)
}

trait Adapter {
    fn name(&self) -> &str {
        "snapshot"
    }
    fn filename(&self) -> &str {
        "kangentic.local.json"
    }
    fn workflow(&self) -> bool {
        false
    }
    fn inventory(&self, _board: &str, _local: &Value) -> Result<config::Inventory> {
        Err(Error::Blocked)
    }
    fn effective(&self, _target: &Target) -> Evidence {
        Evidence::Unknown
    }
    fn now(&self) -> Result<u64> {
        Ok(SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| Error::Approval)?
            .as_secs())
    }
    fn key(&self) -> Result<Vec<u8>> {
        trust()
    }
    #[cfg(test)]
    fn checkpoint(&self, _index: usize, _phase: &str) -> Result<()> {
        Ok(())
    }
}
struct Snapshot;
impl Adapter for Snapshot {}
struct Engine<'a> {
    data: &'a Path,
    state: &'a Path,
    adapter: &'a dyn Adapter,
}
impl<'a> Engine<'a> {
    fn snapshot(data: &'a Path, state: &'a Path) -> Self {
        Self {
            data,
            state,
            adapter: &Snapshot,
        }
    }
    fn state(&self) -> Result<Dir> {
        let dir = Dir::open(self.state)?;
        dir.private()?;
        Ok(dir)
    }
    fn check(&self, r: &Receipt, live: bool) -> Result<()> {
        authenticate(r, &self.adapter.key()?)?;
        let b = &r.plan.body;
        if b.state != self.state
            || b.data != self.data
            || b.adapter != self.adapter.name()
            || b.state_id != self.state()?.id()?
            || (live && b.expires <= self.adapter.now()?)
        {
            return Err(Error::Approval);
        }
        Ok(())
    }
    fn load(&self, id: &str) -> Result<(Dir, Receipt)> {
        let dir = self.state()?.run(id, false)?;
        let r: Receipt = config::parse(&dir.required("receipt.json")?)?;
        self.check(&r, false)?;
        if r.plan.body.nonce != id {
            return Err(Error::Recovery);
        }
        Ok((dir, r))
    }
    fn plan(&self, action: Action, expires: u64) -> Result<Plan> {
        if expires <= self.adapter.now()? {
            return Err(Error::Approval);
        }
        let mut nonce = [0; 32];
        SystemRandom::new()
            .fill(&mut nonce)
            .map_err(|_| Error::Storage)?;
        Ok(self.build(action, expires, hex(&nonce))?.plan)
    }
}
pub fn plan(data: &Path, state: &Path, action: Action, expires: u64) -> Result<Plan> {
    Engine::snapshot(data, state).plan(action, expires)
}
pub fn apply(data: &Path, state: &Path, receipt: &Receipt) -> Result<Report> {
    Engine::snapshot(data, state).apply(receipt)
}
pub fn verify(data: &Path, state: &Path, run: &str) -> Result<Report> {
    Engine::snapshot(data, state).verify(run)
}

fn evidence(inv: &config::Inventory) -> Result<String> {
    if inv.locked {
        return Err(Error::Blocked);
    }
    Ok(hash(&encode(&(
        &inv.board_id,
        &inv.capabilities,
        &inv.account,
        &inv.repository,
        &inv.branch,
    ))?))
}
