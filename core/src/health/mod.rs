//! Offline, advisory analysis. No operation or approval channel is exposed.
mod input;
mod rules;
#[cfg(test)]
mod tests;
use crate::{Error, Result, Store, transaction::hash};
pub use input::*;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

fn fingerprint(value: impl Serialize) -> String {
    hash(&serde_json::to_vec(&value).expect("serializable health data"))
}

#[derive(Serialize, Default, Debug)]
pub struct Coverage {
    status: &'static str,
    cards: usize,
    columns: BTreeMap<&'static str, usize>,
    states: BTreeMap<&'static str, usize>,
}
#[derive(Serialize, Debug, PartialEq, Eq, PartialOrd, Ord, Clone, Copy)]
pub enum Priority {
    P0,
    P1,
    P2,
    P3,
}
#[derive(Serialize, Debug)]
pub struct Finding {
    priority: Priority,
    cards: Vec<String>,
    evidence: &'static str,
    freshness: &'static str,
    confidence: &'static str,
    cause: &'static str,
    impact: &'static str,
    action: Action,
}
#[derive(Serialize, Debug)]
pub struct Action {
    id: String,
    instruction: &'static str,
    owner: &'static str,
    dependencies: Vec<String>,
    expected: &'static str,
    verification: &'static str,
    rollback: &'static str,
    authorization: &'static str,
}
#[derive(Default, Serialize, Debug)]
pub struct Report {
    pub summary: &'static str,
    pub partial: bool,
    pub coverage: BTreeMap<String, Coverage>,
    pub critical_path: Vec<String>,
    pub prerequisites: BTreeMap<String, BTreeSet<String>>,
    pub parallel_candidates: Vec<String>,
    pub findings: Vec<Finding>,
    pub deferrals: BTreeMap<String, String>,
    pub decisions: Vec<String>,
    state: String,
    #[serde(skip)]
    scope: String,
    #[serde(skip)]
    observed_at: u64,
}
#[derive(Default)]
pub struct Monitor(Option<(String, String)>);
impl Monitor {
    pub fn poll(&mut self, r: &Report) -> &'static str {
        let change = match &self.0 {
            Some((scope, state)) if scope == &r.scope && state == &r.state => "unchanged",
            Some((scope, _)) if scope == &r.scope && r.partial => "changed_incomplete",
            Some((scope, _)) if scope == &r.scope => "changed",
            _ => "baseline",
        };
        self.0 = Some((r.scope.clone(), r.state.clone()));
        change
    }
}
/// In-memory selection only. Neither serializable nor usable as a transaction receipt.
pub struct Selection {
    state: String,
    scope: String,
    selected: BTreeSet<String>,
    reviewed_at: u64,
    expires: u64,
}

impl Report {
    pub fn select(&self, selected: BTreeSet<String>, expires: u64) -> Result<Selection> {
        if self.partial
            || expires <= self.observed_at
            || selected.is_empty()
            || selected
                .iter()
                .any(|id| !self.findings.iter().any(|f| &f.action.id == id))
        {
            return Err(Error::Approval);
        }
        Ok(Selection {
            state: self.state.clone(),
            scope: self.scope.clone(),
            selected,
            reviewed_at: self.observed_at,
            expires,
        })
    }
}
impl Selection {
    /// Reopen the snapshots for each check. There is deliberately no executor.
    pub fn validate(&self, dir: &std::path::Path, names: &[String], requested: &str) -> Result<()> {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|_| Error::Invalid)?
            .as_secs();
        self.check(&Store::open(dir)?.health(names, now)?, requested)
    }
    fn check(&self, fresh: &Report, requested: &str) -> Result<()> {
        if fresh.observed_at >= self.expires || !self.selected.contains(requested) {
            return Err(Error::Approval);
        }
        if fresh.partial
            || fresh.observed_at < self.reviewed_at
            || self.scope != fresh.scope
            || self.state != fresh.state
        {
            return Err(Error::Stale);
        }
        Ok(())
    }
}
type Boards = BTreeMap<String, Option<(String, Result<Vec<Card>>)>>;
#[derive(Default)]
struct Node {
    stage: &'static str,
    freshness: &'static str,
    facts: Facts,
}
fn normalize(card: Card, now: u64) -> (Node, String) {
    let mut evidence = BTreeMap::new();
    let mut conflict = false;
    for o in card.observations {
        let key = (o.source, o.revision);
        if key.0.is_empty() || key.1.is_empty() {
            conflict = true
        }
        let entry = evidence.entry(key).or_insert((o.observed, o.facts.clone()));
        if entry.1 != o.facts {
            conflict = true;
            if fingerprint(&o.facts) < fingerprint(&entry.1) {
                entry.1 = o.facts;
            }
        }
        entry.0 = entry.0.max(o.observed);
    }
    let stage = match card.stage.as_str() {
        "To Do" => "To Do",
        "Planning" => "Planning",
        "Executing" => "Executing",
        "Code Review" => "Code Review",
        "Testing" => "Testing",
        "PR Review" => "PR Review",
        "Merge" => "Merge",
        "Done" => "Done",
        "Backlog" => "Backlog",
        _ => "Other",
    };
    let mut n = Node {
        stage,
        freshness: "missing",
        ..Default::default()
    };
    let values: Vec<_> = evidence.into_iter().collect();
    if let Some((_, (time, f))) = values.iter().max_by_key(|(_, v)| v.0) {
        n.freshness = if conflict || values.iter().any(|(_, (t, v))| t == time && v != f) {
            "conflicting"
        } else if *time > now || now - time > 3600 {
            "stale"
        } else {
            "fresh"
        };
        if n.freshness == "fresh" {
            n.facts = f.clone()
        }
    }
    // A refresh alone is not drift. Revision and material facts are.
    let digest = fingerprint((
        card.id,
        card.stage,
        n.freshness,
        &n.facts,
        values.iter().map(|(k, (_, v))| (k, v)).collect::<Vec<_>>(),
    ));
    (n, digest)
}

fn analyze(boards: Boards, now: u64) -> Result<Report> {
    if boards.is_empty() {
        return Err(Error::Usage);
    }
    let mut r = Report {
        scope: fingerprint(boards.keys().collect::<Vec<_>>()),
        observed_at: now,
        ..Default::default()
    };
    let mut nodes = BTreeMap::new();
    let mut material = BTreeMap::new();
    let mut identities = BTreeMap::new();
    let mut aliases = BTreeMap::new();
    for (i, (name, data)) in boards.into_iter().enumerate() {
        let alias = format!("B{}", i + 1);
        aliases.insert(name, alias.clone());
        let mut c = Coverage::default();
        let cards = match data {
            Some((id, Ok(cards))) => {
                identities.insert(alias.clone(), fingerprint(&id));
                material.insert(alias.clone(), fingerprint(id));
                c.status = "available";
                cards
            }
            _ => {
                c.status = "unavailable";
                r.partial = true;
                r.gap(&alias, "board unavailable", "unknown");
                vec![]
            }
        };
        for card in cards {
            let key = format!("{alias}#{}", card.number);
            identities.insert(key.clone(), fingerprint((&identities[&alias], &card.id)));
            let (n, digest) = normalize(card, now);
            if let Some(previous) = material.insert(key.clone(), digest.clone()) {
                if previous != digest {
                    return Err(Error::Conflict);
                }
                continue;
            }
            c.cards += 1;
            *c.columns.entry(n.stage).or_default() += 1;
            let state = r.diagnose(&alias, &key, &n);
            *c.states.entry(state).or_default() += 1;
            nodes.insert(key, n);
        }
        r.coverage.insert(alias, c);
    }
    r.decisions.sort();
    r.graph(&nodes, &aliases);
    for finding in &mut r.findings {
        finding.action.dependencies = finding
            .cards
            .iter()
            .filter_map(|k| r.prerequisites.get(k))
            .flatten()
            .filter(|k| !finding.cards.contains(k))
            .cloned()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let targets = finding
            .cards
            .iter()
            .map(|key| (key, identities.get(key)))
            .collect::<Vec<_>>();
        finding.action.id = fingerprint((
            &r.scope,
            targets,
            finding.evidence,
            finding.action.instruction,
        ));
    }
    r.findings.sort_by(|a, b| {
        (a.priority, &a.cards, a.evidence).cmp(&(b.priority, &b.cards, b.evidence))
    });
    r.summary = match r.findings.first().map(|f| f.priority) {
        Some(Priority::P0 | Priority::P1) => "Red",
        Some(_) => "Amber",
        None => "Green",
    };
    r.state = fingerprint((material, &r.findings));
    Ok(r)
}

impl std::fmt::Display for Report {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        writeln!(
            out,
            "{}  {} coverage",
            self.summary,
            if self.partial { "partial" } else { "snapshot" }
        )?;
        if let Some(top) = self.findings.first() {
            writeln!(
                out,
                "Top priority {:?}  {}. {}",
                top.cards, top.evidence, top.action.instruction
            )?;
        }
        for (board, c) in &self.coverage {
            writeln!(
                out,
                "{board}  {}  {} cards  {:?}  {:?}",
                c.status, c.cards, c.columns, c.states
            )?;
        }
        writeln!(
            out,
            "Critical path {:?}  Prerequisites {:?}  Parallel candidates {:?}",
            self.critical_path, self.prerequisites, self.parallel_candidates
        )?;
        for f in &self.findings {
            let a = &f.action;
            writeln!(
                out,
                "{:?} {:?}  {} ({}, {}, {} confidence). {}.\n  {}  {}  {}. Requires {:?}. {}. {}. {}. {}",
                f.priority,
                f.cards,
                f.evidence,
                f.freshness,
                f.cause,
                f.confidence,
                f.impact,
                a.id,
                a.owner,
                a.instruction,
                a.dependencies,
                a.expected,
                a.verification,
                a.rollback,
                a.authorization
            )?;
        }
        for (source, owner) in &self.deferrals {
            writeln!(out, "{source} deferred to {owner}")?;
        }
        write!(out, "Scope decisions {:?}", self.decisions)
    }
}
