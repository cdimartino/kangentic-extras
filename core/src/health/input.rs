use super::*;
use crate::storage::schema;
use rusqlite::Connection;

#[derive(Clone, Default, Debug, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(default, deny_unknown_fields)]
pub struct Facts {
    pub review: Option<Review>,
    pub head: Option<String>,
    pub reviewed: Option<String>,
    pub blockers: BTreeSet<DeliveryBlocker>,
    pub tests_passed: Option<bool>,
    pub owner_wait: bool,
    pub hold: bool,
    pub stalled: bool,
    pub failures: u32,
    pub scope_question: bool,
    pub deferred_to: Option<u64>,
    pub pr: Option<bool>,
    pub guide: Option<bool>,
    pub integrated: Option<bool>,
    pub harm: bool,
    pub resource: Option<String>,
    pub change: Option<String>,
    pub dependencies: BTreeSet<Target>,
    pub alternative_skipped: bool,
}
/// Authenticated observations from the source, never inferred from a wait.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum DeliveryBlocker {
    MissingPrerequisite,
    SkippedComparison,
    DirtyWorktree,
    MissingResults,
    IncompleteReviewedSha,
    BaseDrift,
    MissingTool,
    StartupFailed,
    NoCi,
    FailedCi,
    PendingCi,
    StaleDecision,
    ScopeConflict,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum Review {
    Verified,
    Refused,
    AttachmentFailed,
    Suspended,
    Stale,
    NoTurnText,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(deny_unknown_fields)]
pub struct Target {
    pub board: String,
    pub card: u64,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct Observation {
    pub source: String,
    pub revision: String,
    pub observed: u64,
    pub facts: Facts,
}
#[derive(Debug)]
pub struct Card {
    pub id: String,
    pub number: u64,
    pub stage: String,
    pub observations: Vec<Observation>,
}

fn rows(db: &Connection) -> Result<Vec<Card>> {
    schema(db, "tasks", &["id", "swimlane_id"], &["display_id"])?;
    schema(db, "swimlanes", &["id", "name"], &[])?;
    let mut cards = BTreeMap::<String, Card>::new();
    let mut stmt = db
        .prepare(
            "SELECT t.id, t.display_id, s.name FROM tasks t
         LEFT JOIN swimlanes s ON t.swimlane_id COLLATE BINARY=s.id",
        )
        .map_err(|_| Error::Schema)?;
    let iter = stmt
        .query_map([], |r| {
            Ok(Card {
                id: r.get(0)?,
                number: r.get(1)?,
                stage: r.get::<_, Option<_>>(2)?.unwrap_or_default(),
                observations: vec![],
            })
        })
        .map_err(|_| Error::Schema)?;
    let mut numbers = BTreeSet::new();
    for item in iter {
        let c = item.map_err(|_| Error::Schema)?;
        if let Some(previous) = cards.get(&c.id) {
            if previous.number == c.number && previous.stage == c.stage {
                continue;
            }
            return Err(Error::Conflict);
        }
        if c.number == 0 || c.id.is_empty() || !numbers.insert(c.number) {
            return Err(Error::Conflict);
        }
        cards.insert(c.id.clone(), c);
    }
    let extra: bool = db
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM main.sqlite_schema
         WHERE name='health_observations' COLLATE NOCASE)",
            [],
            |r| r.get(0),
        )
        .map_err(|_| Error::Schema)?;
    if extra {
        schema(
            db,
            "health_observations",
            &["task_id", "source", "revision", "facts"],
            &["observed"],
        )?;
        let mut stmt = db
            .prepare("SELECT task_id,source,revision,observed,facts FROM health_observations")
            .map_err(|_| Error::Schema)?;
        let mut rows = stmt.query([]).map_err(|_| Error::Schema)?;
        while let Some(r) = rows.next().map_err(|_| Error::Schema)? {
            let string = |i: usize| r.get::<_, String>(i).map_err(|_| Error::Schema);
            let c = cards.get_mut(&string(0)?).ok_or(Error::Schema)?;
            c.observations.push(Observation {
                source: string(1)?,
                revision: string(2)?,
                observed: r.get(3).map_err(|_| Error::Schema)?,
                facts: crate::config::parse(string(4)?.as_bytes()).map_err(|_| Error::Schema)?,
            });
        }
    }
    Ok(cards.into_values().collect())
}

impl Store {
    pub fn health(&self, names: &[String], now: u64) -> Result<Report> {
        let mut boards = BTreeMap::new();
        for name in names {
            if name.trim().is_empty() || boards.contains_key(name) {
                return Err(Error::Usage);
            }
            let mut matches = self.projects().iter().filter(|p| p.name == *name);
            let project = matches.next();
            if matches.next().is_some() {
                return Err(Error::Ambiguous);
            }
            let data = project.map(|p| (p.id.clone(), self.snapshot(p, rows)));
            boards.insert(name.clone(), data);
        }
        analyze(boards, now)
    }
}
