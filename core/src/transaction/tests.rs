use super::*;
use crate::{preview::Configure, workflow::LAYER};
use ring::signature::{Ed25519KeyPair, KeyPair};
use rusqlite::Connection;
use std::{
    cell::{Cell, RefCell},
    fs,
    os::unix::fs::{MetadataExt, PermissionsExt, symlink},
};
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
struct Fixture {
    _root: tempfile::TempDir,
    data: PathBuf,
    state: PathBuf,
    key: Ed25519KeyPair,
    time: Cell<u64>,
    live: bool,
    locked: Cell<bool>,
    supported: Cell<bool>,
    fault: Cell<&'static str>,
    effective: RefCell<BTreeMap<String, String>>,
}
fn key() -> Ed25519KeyPair {
    let seed = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).unwrap();
    Ed25519KeyPair::from_pkcs8(seed.as_ref()).unwrap()
}
fn chmod(path: &Path, mode: u32) {
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap()
}
impl Fixture {
    fn new(live: bool) -> Self {
        let root = tempfile::tempdir().unwrap();
        let data = root.path().canonicalize().unwrap();
        let state = data.join("state");
        fs::create_dir(&state).unwrap();
        chmod(&state, 0o700);
        fs::create_dir(data.join("projects")).unwrap();
        let db = Connection::open(data.join("index.db")).unwrap();
        db.execute_batch("CREATE TABLE projects(id,name,path)")
            .unwrap();
        for id in ["a", "b"] {
            let path = data.join(id);
            fs::create_dir(&path).unwrap();
            chmod(&path, 0o700);
            db.execute(
                "INSERT INTO projects VALUES(?1,?1,?2)",
                [id, path.to_str().unwrap()],
            )
            .unwrap();
            let board = Connection::open(data.join(format!("projects/{id}.db"))).unwrap();
            board.execute_batch("CREATE TABLE swimlanes(id,name,role,auto_spawn,handoff_context,max_agents,is_ghost,is_archived,position)").unwrap();
            for (idx, name) in STAGES.iter().enumerate() {
                board
                    .execute(
                        "INSERT INTO swimlanes VALUES(?1,?2,NULL,0,0,NULL,0,0,?3)",
                        (idx.to_string(), name, idx),
                    )
                    .unwrap();
            }
        }
        Self {
            _root: root,
            data,
            state,
            key: key(),
            time: Cell::new(10),
            live,
            locked: Cell::new(false),
            supported: Cell::new(true),
            fault: Cell::new(""),
            effective: RefCell::default(),
        }
    }
    fn file(&self, id: &str) -> PathBuf {
        self.data.join(id).join(self.filename())
    }
    fn engine(&self) -> Engine<'_> {
        Engine {
            data: &self.data,
            state: &self.state,
            adapter: self,
        }
    }
    fn edit(&self) -> Action {
        let operation = if self.live {
            Operation::Configure(Configure {
                preset: Some("astra-delivery@1".into()),
                layers: vec![LAYER.into()],
                ..Default::default()
            })
        } else {
            Operation::Set {
                column: Some("Planning".into()),
                fields: config::settings(&["autoSpawn=true".into()]).unwrap(),
            }
        };
        Action::Apply(Edit {
            scope: Scope::All,
            operation,
            config: None,
            map: None,
        })
    }
    fn sign(&self, action: Action) -> Receipt {
        let plan = self.engine().plan(action, 20).unwrap();
        let signature = hex(self
            .key
            .sign(format!("kextra-human-v1:{}", plan.digest).as_bytes())
            .as_ref());
        config::parse(&encode(&Receipt { plan, signature }).unwrap()).unwrap()
    }
    fn apply(&self, action: Action) -> Report {
        let report = self.engine().apply(&self.sign(action)).unwrap();
        assert!(!report.failed(), "{:?}", report.error);
        report
    }
}
impl Adapter for Fixture {
    fn key(&self) -> Result<Vec<u8>> {
        Ok(self.key.public_key().as_ref().to_vec())
    }
    fn now(&self) -> Result<u64> {
        Ok(self.time.get())
    }
    fn workflow(&self) -> bool {
        self.live
    }
    fn filename(&self) -> &str {
        if self.live {
            "synthetic.json"
        } else {
            Snapshot.filename()
        }
    }
    fn inventory(&self, board: &str, local: &Value) -> Result<config::Inventory> {
        let mut columns = config::Rules::new();
        for i in 0..8 {
            columns.insert(i.to_string(), Default::default());
        }
        columns
            .get_mut("1")
            .unwrap()
            .insert("permissions".into(), json!("read-only"));
        for row in local["columns"].as_array().into_iter().flatten() {
            let fields = columns.get_mut(row["id"].as_str().unwrap()).unwrap();
            for (k, v) in row.as_object().unwrap() {
                if !matches!(
                    k.as_str(),
                    "id" | "autoSpawn" | "maxAgents" | "handoffContext"
                ) {
                    fields.insert(k.clone(), v.clone());
                }
            }
        }
        let mut capabilities:BTreeSet<String>="routes waits readonlyPlan interactivePlan independentReview checks guardedMerge liveState privateFeedback singlePR mainVerification managedPrompts proposalHistory projectChecks reviewEvidence projectConnection writeReconciliation plannotator cardLink revisionReceipts guidedDiff agent model autoSpawn maxAgents ruleOrder".split_whitespace().map(String::from).collect();
        if !self.supported.get() {
            capabilities.remove("guardedMerge");
        }
        Ok(config::Inventory {
            board_id: board.into(),
            capabilities,
            locked: self.locked.get(),
            columns,
            account: "demo".into(),
            repository: "demo/sample".into(),
            branch: "topic".into(),
        })
    }
    fn effective(&self, t: &Target) -> Evidence {
        if !self.live {
            return Evidence::Unknown;
        }
        match self.effective.borrow().get(&t.board) {
            None => Evidence::PendingReload,
            Some(s) if Some(s) == t.after.as_ref() => Evidence::Verified,
            _ => Evidence::Mismatched,
        }
    }
    fn checkpoint(&self, i: usize, phase: &str) -> Result<()> {
        match (self.fault.get(), i, phase) {
            ("journal", 0, "after") => {
                let run = fs::read_dir(&self.state)
                    .unwrap()
                    .next()
                    .unwrap()
                    .unwrap()
                    .path();
                fs::write(run.join(".pending-0.replaced"), b"{").unwrap();
                Ok(())
            }
            ("source", 1, "after") => {
                Connection::open(self.data.join("projects/b.db"))
                    .unwrap()
                    .execute_batch("ALTER TABLE swimlanes ADD COLUMN extra")
                    .unwrap();
                Ok(())
            }
            ("stage", 0, "before") => {
                let temp = fs::read_dir(self.data.join("a"))
                    .unwrap()
                    .map(|entry| entry.unwrap().path())
                    .find(|p| {
                        p.file_name()
                            .unwrap()
                            .to_str()
                            .unwrap()
                            .starts_with(".kextra-")
                    })
                    .unwrap();
                fs::write(temp, b"{}").unwrap();
                Ok(())
            }
            ("second", 1, "before") | ("interrupt", 0, "after") => Err(Error::Storage),
            ("race", 0, "before") | ("readback", 0, "after") => {
                fs::write(self.file("a"), b"{}").unwrap();
                Ok(())
            }
            _ => Ok(()),
        }
    }
}
#[test]
fn final_source_drift_fails_apply_even_with_matching_files() {
    let f = Fixture::new(false);
    f.fault.set("source");
    let report = f.engine().apply(&f.sign(f.edit())).unwrap();
    assert_eq!(report.completed, ["a", "b"]);
    assert!(matches!(report.error, Some(Error::Stale)));
    assert!(report.failed());
}

#[test]
fn changed_staging_file_never_reaches_destination() {
    let f = Fixture::new(false);
    f.fault.set("stage");
    let report = f.engine().apply(&f.sign(f.edit())).unwrap();
    assert!(report.failed());
    assert!(!f.file("a").exists());
    assert!(!f.file("b").exists());
}

#[test]
fn destination_cannot_be_the_private_profile() {
    let f = Fixture::new(false);
    fs::write(f.file("a"), br#"{"version":1}"#).unwrap();
    let Action::Apply(mut edit) = f.edit() else {
        unreachable!()
    };
    edit.config = Some(f.file("a"));
    assert!(matches!(
        f.engine().plan(Action::Apply(edit), 20),
        Err(Error::Conflict)
    ));
}

#[test]
fn reject_partial_routes_with_intact_prompts() {
    for layered in [false, true] {
        let f = Fixture::new(true);
        let Action::Apply(mut edit) = f.edit() else {
            unreachable!()
        };
        if !layered && let Operation::Configure(options) = &mut edit.operation {
            options.layers.clear();
        }
        let action = Action::Apply(edit);
        f.apply(action.clone());
        assert!(f.sign(action.clone()).plan.unchanged());
        let mut local: Value = config::read(&f.file("a")).unwrap();
        let row = local["columns"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|r| r["id"] == "5")
            .unwrap();
        row.as_object_mut().unwrap().remove("changes");
        fs::write(f.file("a"), encode(&local).unwrap()).unwrap();
        assert!(f.engine().plan(action, 20).is_err());
    }
}

#[test]
fn binding_expiry_replay_and_scope() {
    let f = Fixture::new(false);
    let e = f.engine();
    let mut r = f.sign(f.edit());
    r.plan.body.targets.pop();
    assert!(e.apply(&r).is_err());
    let mut r = f.sign(f.edit());
    r.signature = hex(key()
        .sign(format!("kextra-human-v1:{}", r.plan.digest).as_bytes())
        .as_ref());
    assert!(matches!(e.apply(&r), Err(Error::Approval)));
    let mut r = f.sign(f.edit());
    r.plan.body.action = Action::Rollback("other".into());
    assert!(e.apply(&r).is_err());
    let r = f.sign(f.edit());
    f.time.set(20);
    assert!(e.apply(&r).is_err());
    assert_eq!(fs::read_dir(&f.state).unwrap().count(), 0);
    assert!(!f.file("a").exists());
    f.time.set(11);
    let lock = e.state().unwrap();
    lock.lock().unwrap();
    assert!(e.apply(&r).is_err());
    drop(lock);
    assert!(!e.apply(&r).unwrap().failed());
    assert!(matches!(e.apply(&r), Err(Error::Replay)));
}
#[test]
fn exact_backups_noop_recovery_and_drift() {
    let f = Fixture::new(false);
    let original = br#"{ "z":null, "columns":[{"id":"1","maxAgents":null,"other":42}],"a":0 }"#;
    fs::write(f.file("a"), original).unwrap();
    chmod(&f.file("a"), 0o400);
    let applied = f.apply(f.edit());
    assert_eq!(applied.effective["a"], Evidence::Unknown);
    let dir = f.state.join(&applied.run);
    assert_eq!(dir.metadata().unwrap().mode() & 0o777, 0o700);
    for entry in fs::read_dir(&dir).unwrap() {
        assert_eq!(entry.unwrap().metadata().unwrap().mode() & 0o777, 0o600)
    }
    assert_eq!(fs::read(dir.join("0.json")).unwrap(), original);
    let manifest: Value =
        serde_json::from_slice(&fs::read(dir.join("manifest.json")).unwrap()).unwrap();
    assert_eq!(
        manifest,
        json!([{"path":f.file("a"),"original":"0.json"},{"path":f.file("b"),"original":null}])
    );
    assert_eq!(f.file("a").metadata().unwrap().mode() & 0o777, 0o400);
    let local: Value = config::read(&f.file("a")).unwrap();
    assert_eq!(
        local["columns"][0],
        json!({"id":"1","maxAgents":null,"other":42,"autoSpawn":true})
    );
    assert_eq!(
        local.as_object().unwrap().keys().collect::<Vec<_>>(),
        ["z", "columns", "a"]
    );
    let noop = f.sign(f.edit());
    assert!(noop.plan.unchanged());
    assert!(f.engine().apply(&noop).unwrap().run.is_empty());
    assert_eq!(fs::read_dir(&f.state).unwrap().count(), 1);
    let undo = Action::Rollback(applied.run);
    fs::write(dir.join("0.json"), b"{}").unwrap();
    assert!(f.engine().plan(undo.clone(), 20).is_err());
    fs::write(dir.join("0.json"), original).unwrap();
    f.apply(undo);
    assert_eq!(fs::read(f.file("a")).unwrap(), original);
    assert!(!f.file("b").exists());
}
#[test]
fn partial_and_interrupted() {
    for live in [true, false] {
        for fault in ["second", "interrupt"] {
            let f = Fixture::new(live);
            f.fault.set(fault);
            let result = f.engine().apply(&f.sign(f.edit())).unwrap();
            assert!(result.failed());
            assert_eq!(result.completed, ["a"]);
            assert_eq!(result.untouched, ["b"]);
            f.fault.set("");
            f.apply(Action::Rollback(result.run));
            assert!(!f.file("a").exists() && !f.file("b").exists());
        }
    }
}
#[test]
fn stale_schema_registrations_and_readback() {
    for fault in ["race", "readback", "schema", "registration", "invalid"] {
        let f = Fixture::new(false);
        let r = f.sign(f.edit());
        match fault {
            "schema" => Connection::open(f.data.join("projects/b.db"))
                .unwrap()
                .execute_batch("ALTER TABLE swimlanes ADD COLUMN extra")
                .unwrap(),
            "registration" => Connection::open(f.data.join("index.db"))
                .unwrap()
                .execute_batch("UPDATE projects SET name='new' WHERE id='b'")
                .unwrap(),
            "invalid" => fs::write(f.file("b"), b"[]").unwrap(),
            _ => {
                f.fault.set(fault);
                let report = f.engine().apply(&r).unwrap();
                assert!(report.failed());
                assert_eq!(report.uncertain, ["a"]);
                assert_eq!(fs::read(f.file("a")).unwrap(), b"{}");
                assert!(f.engine().plan(Action::Rollback(report.run), 20).is_err());
                continue;
            }
        }
        assert!(f.engine().apply(&r).is_err());
        assert!(!f.file("a").exists());
        assert_eq!(fs::read_dir(&f.state).unwrap().count(), 0);
    }
}
#[test]
fn rejects_aliases_special_files_and_repositories() {
    for case in [
        "hard",
        "symlink",
        "repository",
        "directory",
        "duplicate",
        "parent",
        "backup",
        "fifo",
        "traversal",
    ] {
        let f = Fixture::new(false);
        let path = f.file("a");
        let db = Connection::open(f.data.join("index.db")).unwrap();
        if case == "fifo" {
            assert!(
                std::process::Command::new("mkfifo")
                    .arg(&path)
                    .status()
                    .unwrap()
                    .success()
            );
        }
        match case {
            "hard" => {
                fs::write(&path, b"{}").unwrap();
                fs::hard_link(&path, f.file("b")).unwrap();
            }
            "symlink" => symlink(f.file("b"), &path).unwrap(),
            "repository" => fs::write(f.data.join("a/.git"), "gitdir: elsewhere").unwrap(),
            "directory" => fs::create_dir(&path).unwrap(),
            "duplicate" => {
                let query = "UPDATE projects SET path=(SELECT path FROM projects WHERE id='a') WHERE id='b'";
                db.execute_batch(query).unwrap();
            }
            "parent" | "traversal" => {
                symlink(f.data.join("a"), f.data.join("link")).unwrap();
                let name = if case == "parent" { "link" } else { "b/../a" };
                db.execute(
                    "UPDATE projects SET path=? WHERE id='a'",
                    [f.data.join(name).to_str().unwrap()],
                )
                .unwrap();
            }
            "backup" => chmod(&f.state, 0o755),
            _ => (),
        }
        assert!(f.engine().plan(f.edit(), 20).is_err(), "{case}");
    }
}
#[test]
fn health_preserves_other_entries_and_local_metadata() {
    let f = Fixture::new(false);
    let original = json!({"prompts":[{"id":"unrelated","message":"text"},{"id":"kextra-board-health","name":"old","other":true}],"columns":[]});
    fs::write(f.file("a"), encode(&original).unwrap()).unwrap();
    let op = Action::Apply(Edit {
        scope: Scope::Boards(vec!["a".into()]),
        operation: Operation::Prompts,
        config: None,
        map: None,
    });
    let run = f.apply(op.clone());
    let current: Value = config::read(&f.file("a")).unwrap();
    assert_eq!(current["prompts"][0], original["prompts"][0]);
    assert_eq!(current["prompts"][1]["other"], true);
    assert!(f.sign(op).plan.unchanged());
    fs::write(f.file("a"), b"{}").unwrap();
    assert!(f.engine().verify(&run.run).unwrap().failed());
    assert!(f.engine().plan(Action::Rollback(run.run), 20).is_err());
}
#[test]
fn delivery_scopes_effective_state_and_removal() {
    for scope in [
        Scope::Boards(vec!["a".into()]),
        Scope::Group("pair".into()),
        Scope::All,
    ] {
        let f = Fixture::new(true);
        let Action::Apply(mut edit) = f.edit() else {
            unreachable!()
        };
        edit.scope = scope;
        let path = f.data.join("profiles.json");
        fs::write(&path,br#"{"version":1,"groups":{"pair":{"a":"Planning","b":"Planning"}},"boards":{"a":{"exceptions":{"Testing":{"handoffContext":true}}}}}"#).unwrap();
        edit.config = Some(path);
        let op = Action::Apply(edit);
        let original=br#"{"columns":[{"id":"4","next":"6","wait":"native","entryPrompt":"  "}],"keep":"value"}"#;
        fs::write(f.file("a"), original).unwrap();
        let receipt = f.sign(op.clone());
        assert_eq!(fs::read(f.file("a")).unwrap(), original);
        let e = f.engine();
        let report = e.apply(&receipt).unwrap();
        assert_eq!(report.effective["a"], Evidence::PendingReload);
        let read = || config::read::<Value>(&f.file("a")).unwrap();
        let applied = read();
        assert_eq!(applied["keep"], "value");
        let row = |v: &Value, id: &str| {
            v["columns"]
                .as_array()
                .unwrap()
                .iter()
                .find(|r| r["id"] == id)
                .unwrap()
                .clone()
        };
        assert_eq!(row(&applied, "4")["next"], "5");
        assert_eq!(row(&applied, "4")["wait"], "none");
        assert_eq!(row(&applied, "4")["handoffContext"], true);
        assert_eq!(row(&applied, "5")["wait"], "plannotator");
        assert_eq!(
            row(&applied, "0")["ruleOrder"],
            json!(["0", "1", "2", "3", "4", "5", "6", "7"])
        );
        assert_eq!(row(&applied, "6")["maxAgents"], 1);
        assert!(
            row(&applied, "4")["entryPrompt"]
                .as_str()
                .unwrap()
                .starts_with("  <!-- kextra:begin -->")
        );
        f.effective.borrow_mut().insert("a".into(), "other".into());
        assert_eq!(
            e.verify(&report.run).unwrap().effective["a"],
            Evidence::Mismatched
        );
        f.effective
            .borrow_mut()
            .insert("a".into(), hash(&fs::read(f.file("a")).unwrap()));
        assert_eq!(
            e.verify(&report.run).unwrap().effective["a"],
            Evidence::Verified
        );
        assert!(f.sign(op).plan.unchanged());
        f.effective.borrow_mut().clear();
        let remove = f.apply(Action::RemoveLayer(report.run));
        let native = read();
        assert_eq!(row(&native, "1")["wait"], "native");
        assert_eq!(row(&native, "5")["wait"], "native");
        assert_eq!(row(&native, "4")["wait"], "none");
        assert!(
            !row(&native, "4")["entryPrompt"]
                .as_str()
                .unwrap()
                .contains(LAYER)
        );
        f.apply(Action::Rollback(remove.run));
        assert_eq!(read(), applied);
    }
}
#[test]
fn workflow_guards_and_rollback() {
    let f = Fixture::new(true);
    let e = f.engine();
    let receipt = f.sign(f.edit());
    assert!(matches!(
        Engine::snapshot(&f.data, &f.state).plan(f.edit(), u64::MAX),
        Err(Error::Blocked)
    ));
    f.locked.set(true);
    assert!(e.apply(&receipt).is_err());
    f.locked.set(false);
    f.supported.set(false);
    assert!(e.apply(&receipt).is_err());
    f.supported.set(true);
    assert!(!f.file("a").exists());
    let run = f.apply(f.edit());
    f.locked.set(true);
    assert!(e.plan(Action::Rollback(run.run.clone()), 20).is_err());
    f.locked.set(false);
    f.apply(Action::Rollback(run.run));
    assert!(!f.file("a").exists());
    let run = f.apply(f.edit());
    let mut value: Value = config::read(&f.file("a")).unwrap();
    value["columns"][1]["entryPrompt"] = json!("<!-- kextra:begin -->drift<!-- kextra:end -->");
    fs::write(f.file("a"), encode(&value).unwrap()).unwrap();
    assert!(e.plan(f.edit(), 20).is_err());
    assert!(e.plan(Action::RemoveLayer(run.run.clone()), 20).is_err());
    assert!(e.plan(Action::Rollback(run.run), 20).is_err());
}

#[test]
fn competing_consumers_only_one_can_commit() {
    struct Reader(Vec<u8>);
    impl Adapter for Reader {
        fn key(&self) -> Result<Vec<u8>> {
            Ok(self.0.clone())
        }
        fn now(&self) -> Result<u64> {
            Ok(10)
        }
    }
    let f = Fixture::new(false);
    let reader = Reader(f.key().unwrap());
    let receipt = f.sign(f.edit());
    let gate = std::sync::Barrier::new(2);
    let data = &f.data;
    let state = &f.state;
    let consume = || {
        gate.wait();
        Engine {
            data,
            state,
            adapter: &reader,
        }
        .apply(&receipt)
        .is_ok_and(|report| !report.failed())
    };
    std::thread::scope(|scope| {
        let other = scope.spawn(consume);
        assert_ne!(consume(), other.join().unwrap());
    });
    assert_eq!(fs::read_dir(state).unwrap().count(), 1);
}

#[test]
fn standalone_layer_undo_restores_old_gate() {
    let f = Fixture::new(true);
    let original = json!({"columns":[{"id":"1","agent":"codex","entryPrompt":"  "},{"id":"4","next":"6","wait":"native"}]});
    fs::write(f.file("a"), encode(&original).unwrap()).unwrap();
    let action = Action::Apply(Edit {
        scope: Scope::Boards(vec!["a".into()]),
        operation: Operation::Configure(Configure {
            layers: vec![LAYER.into()],
            ..Default::default()
        }),
        config: None,
        map: None,
    });
    let run = f.apply(action.clone());
    assert!(f.sign(action).plan.unchanged());
    f.apply(Action::RemoveLayer(run.run));
    let local: Value = config::read(&f.file("a")).unwrap();
    assert_eq!(local, original);
}

#[test]
fn event_prompts_are_versioned_reversible_and_scoped() {
    for (base, layer) in [(true, false), (false, true), (true, true)] {
        let f = Fixture::new(true);
        let original = br#"{"columns":[{"id":"1","agent":"codex","recovery":"  "}],"keep":null}"#;
        fs::write(f.file("a"), original).unwrap();
        let action = Action::Apply(Edit {
            scope: Scope::Boards(vec!["a".into()]),
            operation: Operation::Configure(Configure {
                preset: base.then(|| "astra-delivery@1".into()),
                layers: if layer { vec![LAYER.into()] } else { vec![] },
                ..Default::default()
            }),
            config: None,
            map: None,
        });
        let mut stale = f.sign(action.clone());
        assert_eq!(stale.plan.body.layer_version, 2);
        stale.plan.body.layer_version = 1;
        stale.plan = Plan::new(stale.plan.body).unwrap();
        stale.signature = hex(f
            .key
            .sign(format!("kextra-human-v1:{}", stale.plan.digest).as_bytes())
            .as_ref());
        assert!(matches!(f.engine().apply(&stale), Err(Error::Stale)));
        assert_eq!(fs::read(f.file("a")).unwrap(), original);
        let applied = f.apply(action.clone());
        assert!(!f.file("b").exists());
        assert!(f.sign(action.clone()).plan.unchanged());
        let data: Value = config::read(&f.file("a")).unwrap();
        for (stage, name) in STAGES.iter().enumerate().take(7).skip(1) {
            let id = stage.to_string();
            let row = data["columns"]
                .as_array()
                .unwrap()
                .iter()
                .find(|r| r["id"] == id)
                .unwrap();
            let text = |field: &str| row[field].as_str().unwrap();
            assert!(text("firstMessage").contains("Do not start work"));
            assert!(!text("firstMessage").contains("Start interactive"));
            assert!(text("recovery").contains("replay entry"));
            assert!(text("revision").contains("scope"));
            assert!(text("handoff").contains("scope"));
            let bodies: BTreeSet<_> = [
                "entryPrompt",
                "firstMessage",
                "turnEnd",
                "recovery",
                "revision",
                "handoff",
            ]
            .map(|field| {
                let value = text(field);
                assert_eq!(value.matches("prompts v2").count(), 1);
                assert_eq!(value.matches("<!-- kextra:begin -->").count(), 1);
                assert!(value.contains(&format!(" / {name} / {field}\n")));
                assert_eq!(value.contains(LAYER), layer);
                value.lines().nth(2).unwrap()
            })
            .into_iter()
            .collect();
            assert_eq!(bodies.len(), 6);
            match stage {
                1 => {
                    assert_eq!(
                        bodies
                            .iter()
                            .map(|s| s.matches("Start interactive native /plan").count())
                            .sum::<usize>(),
                        1
                    );
                    assert!(text("turnEnd").contains("</proposed_plan>"));
                    assert!(text("recovery").contains("without turn text"));
                    assert_eq!(text("turnEnd").contains("native owner approval"), !layer);
                    assert_eq!(text("turnEnd").contains("project connection"), layer);
                    assert!(text("recovery").starts_with("  <!--"));
                }
                3 => assert!(text("handoff").contains("owning cards")),
                4 => assert!(text("turnEnd").contains("skipped")),
                _ => (),
            }
        }
        f.apply(Action::Rollback(applied.run));
        assert_eq!(fs::read(f.file("a")).unwrap(), original);
        let mut previous = data.clone();
        for row in previous["columns"].as_array_mut().unwrap() {
            let stage = row["id"].as_str().unwrap().parse::<usize>().unwrap();
            if (1..=6).contains(&stage) {
                for field in crate::workflow::SURFACES {
                    row[field] = crate::workflow::legacy_prompt(STAGES[stage], base, layer);
                    if stage == 1 && field == "recovery" {
                        row[field] = json!(format!("  {}", row[field].as_str().unwrap()));
                    }
                }
            }
        }
        let old = encode(&previous).unwrap();
        fs::write(f.file("a"), &old).unwrap();
        let upgrade = f.apply(action.clone());
        assert!(f.sign(action.clone()).plan.unchanged());
        let installed: Value = config::read(&f.file("a")).unwrap();
        for row in installed["columns"].as_array().unwrap() {
            let id = row["id"].as_str().unwrap();
            let expected = data["columns"]
                .as_array()
                .unwrap()
                .iter()
                .find(|v| v["id"] == id)
                .unwrap();
            for field in crate::workflow::SURFACES {
                assert_eq!(row[field], expected[field]);
            }
            match id {
                "1" | "5" => assert_eq!(row["wait"], if layer { "plannotator" } else { "native" }),
                "4" => assert_eq!(row["wait"], "none"),
                _ => (),
            }
        }
        if layer {
            let remove = Action::RemoveLayer(upgrade.run.clone());
            let current = fs::read(f.file("a")).unwrap();
            assert!(f.engine().plan(remove.clone(), 20).is_err());
            assert_eq!(fs::read(f.file("a")).unwrap(), current);
        }
        f.apply(Action::Rollback(upgrade.run));
        assert_eq!(fs::read(f.file("a")).unwrap(), old);
        previous["columns"][0]["turnEnd"] = data["columns"][0]["turnEnd"].clone();
        fs::write(f.file("a"), encode(&previous).unwrap()).unwrap();
        assert!(f.engine().plan(action.clone(), 20).is_err());
        if layer {
            fs::write(f.file("a"), old).unwrap();
            let upgrade = f.apply(action);
            let remove = Action::RemoveLayer(upgrade.run.clone());
            let mut edited = installed.clone();
            edited["columns"][0]["turnEnd"] = json!("user edit");
            let bytes = encode(&edited).unwrap();
            fs::write(f.file("a"), &bytes).unwrap();
            assert!(f.engine().plan(remove, 20).is_err());
            assert!(
                f.engine()
                    .plan(Action::Rollback(upgrade.run.clone()), 20)
                    .is_err()
            );
            assert_eq!(fs::read(f.file("a")).unwrap(), bytes);
        }
        assert_eq!(data["keep"], Value::Null);
    }
}

#[test]
fn unrelated_numbers_must_round_trip_without_loss() {
    let f = Fixture::new(false);
    for token in [
        "18446744073709551617",
        "-9223372036854775809",
        "0.123456789012345678901",
        "1e-500",
    ] {
        let original = format!(r#"{{"other":[{token}]}}"#);
        fs::write(f.file("a"), &original).unwrap();
        assert!(matches!(f.engine().plan(f.edit(), 20), Err(Error::Invalid)));
        assert_eq!(fs::read(f.file("a")).unwrap(), original.as_bytes());
    }
    fs::write(
        f.file("a"),
        br#"{"other":[1.00,1e-10,18446744073709551615,"escaped\"18446744073709551617"]}"#,
    )
    .unwrap();
    f.apply(f.edit());
}

#[test]
fn interrupted_journal_publication_leaves_completed_targets_recoverable() {
    let f = Fixture::new(false);
    f.fault.set("journal");
    let report = f.engine().apply(&f.sign(f.edit())).unwrap();
    assert!(report.failed());
    assert_eq!(report.completed, ["a"]);
    assert_eq!(report.untouched, ["b"]);
    assert!(!f.state.join(&report.run).join("0.replaced").exists());
    f.fault.set("");
    f.apply(Action::Rollback(report.run));
    assert!(!f.file("a").exists() && !f.file("b").exists());
}

#[test]
fn signed_group_survives_replacement_and_restore() {
    let f = Fixture::new(false);
    let path = f.file("a");
    fs::write(&path, b"{}").unwrap();
    chmod(&path, 0o640);
    let original = path.metadata().unwrap().gid();
    let check = || {
        let current = path.metadata().unwrap();
        assert_eq!(current.gid(), original);
        assert_eq!(current.mode() & 0o777, 0o640);
    };
    let receipt = f.sign(f.edit());
    assert_eq!(receipt.plan.body.targets[0].group, Some(original));
    let applied = f.engine().apply(&receipt).unwrap();
    assert!(!applied.failed());
    check();
    let mut altered = f.sign(Action::Rollback(applied.run));
    assert_eq!(altered.plan.body.targets[0].group, Some(original));
    altered.plan.body.targets[0].group = None;
    assert!(matches!(f.engine().apply(&altered), Err(Error::Approval)));
    check();
    f.apply(altered.plan.body.action);
    check();
    assert_eq!(fs::read(&path).unwrap(), b"{}");
}

#[test]
fn orphan_approval_wait_blocks_layer_before_writes() {
    for id in ["1", "5"] {
        let f = Fixture::new(true);
        let original = encode(&json!({"columns":[{"id":id,"wait":"plannotator"}]})).unwrap();
        fs::write(f.file("a"), &original).unwrap();
        assert!(matches!(
            f.engine().plan(f.edit(), 20),
            Err(Error::Conflict)
        ));
        assert_eq!(fs::read(f.file("a")).unwrap(), original);
        assert_eq!(fs::read_dir(&f.state).unwrap().count(), 0);
    }
}

#[test]
fn interactive_batches_are_exact_scoped_and_reversible() {
    for live in [false, true] {
        let f = Fixture::new(live);
        let e = f.engine();
        let Action::Apply(mut edit) = f.edit() else {
            unreachable!()
        };
        let cfg = f.data.join("profile.json");
        fs::write(
            &cfg,
            br#"{"version":1,"groups":{"pair":{"a":"Planning","b":"Executing"}}}"#,
        )
        .unwrap();
        edit.config = Some(cfg);
        edit.scope = Scope::GroupBoards {
            group: "pair".into(),
            boards: vec!["a".into()],
        };
        if !live {
            edit.operation = Operation::SetColumns {
                columns: vec!["Planning".into(), "Executing".into()],
                fields: config::settings(&["autoSpawn=true".into()]).unwrap(),
            };
        }
        let op = Action::Apply(edit);
        let approve = |review: Review| {
            let copy = review.plan.review_copy(&f.state).unwrap();
            let path = f.state.join(copy.name());
            let plan: Plan = config::read(&path).unwrap();
            drop(copy);
            assert!(!path.exists());
            let signature = hex(f
                .key
                .sign(format!("kextra-human-v1:{}", plan.digest()).as_bytes())
                .as_ref());
            let receipt = Receipt { plan, signature };
            assert!(receipt.matches(&review.plan));
            let report = e.apply(&receipt).unwrap();
            assert!(!report.failed());
            assert_eq!(report.completed, ["a"]);
            assert_eq!(
                e.verify(report.run_id()).unwrap().persisted["a"],
                Evidence::Verified
            );
            assert!(!f.file("b").exists());
            report.run
        };
        let batch = e.review(op.clone(), 20).unwrap();
        assert_eq!(batch.previews.len(), 1);
        if !live {
            assert_eq!(batch.previews[0].changes.len(), 2);
        }
        let run = approve(batch);
        assert!(e.review(op.clone(), 20).unwrap().plan.unchanged());
        let undo = e.review(Action::Rollback(run.clone()), 20).unwrap();
        assert!(undo.restores[0].original_hash.is_none());
        assert_eq!(
            undo.restores[0].current_hash.as_ref().unwrap(),
            &hash(&fs::read(f.file("a")).unwrap())
        );
        approve(undo);
        assert!(!f.file("a").exists());
        if live {
            let id = approve(e.review(op, 20).unwrap());
            let removal = e.review(Action::RemoveLayer(id), 20).unwrap();
            assert!(
                removal.previews[0]
                    .changes
                    .iter()
                    .any(|c| c.proposed == "native")
            );
            approve(removal);
        }
    }
}

// Exercise the actual stdio dispatcher with the test-only adapter. No trust
// key, live inventory or clock override is exposed by the executable.
impl Fixture {
    fn rpc(&self, name: &str, mut args: Value) -> Value {
        args["version"] = json!(1);
        let frames = [
            json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"test","version":"1"}}}),
            json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
            json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":name,"arguments":args}}),
        ];
        let mut input = Vec::new();
        for frame in frames {
            input.extend(encode(&frame).unwrap());
            input.push(b'\n');
        }
        let mut output = vec![];
        mcp::Server {
            engine: self.engine(),
            root: &self.data,
            config: None,
            writes: true,
        }
        .run(input.as_slice(), &mut output)
        .unwrap();
        let text = String::from_utf8(output).unwrap();
        for private in [
            "signature",
            "nonce",
            "kextra:begin",
            self.data.to_str().unwrap(),
            "canary",
        ] {
            assert!(!text.contains(private));
        }
        let result: Value = serde_json::from_str(text.lines().nth(1).unwrap()).unwrap();
        assert!(
            result["result"]["structuredContent"].is_object(),
            "{result}"
        );
        result["result"]["structuredContent"].clone()
    }
    fn submit(&self, name: &str, r: &Receipt) -> Value {
        fs::write(self.state.join("approved.json"), encode(r).unwrap()).unwrap();
        chmod(&self.state.join("approved.json"), 0o600);
        self.rpc(name, json!({"digest":r.plan.digest}))
    }
    fn scoped_delivery(&self) -> Action {
        let Action::Apply(mut edit) = self.edit() else {
            unreachable!()
        };
        edit.scope = Scope::Boards(vec!["a".into()]);
        Action::Apply(edit)
    }
}

#[test]
fn mcp_independent_delivery_and_recovery() {
    for (tool, operation) in [
        ("remove_layer", Action::RemoveLayer as fn(String) -> Action),
        ("rollback", Action::Rollback),
    ] {
        let f = Fixture::new(true);
        let r = f.sign(f.scoped_delivery());
        assert_eq!(f.submit(tool, &r)["error"], "approval");
        let result = f.submit("apply", &r);
        assert_eq!(result["completed"], 1, "{result}");
        assert!(!f.file("b").exists());
        assert_eq!(f.submit("apply", &r)["error"], "replay");
        let run = result["run"].as_str().unwrap();
        let check = f.rpc("verify", json!({"run":run}));
        assert_eq!(check["persisted"], json!(["verified"]));
        assert_eq!(check["effective"], json!(["pending_reload"]));
        let summary = f.rpc(&format!("plan_{tool}"), json!({"expires":20,"run":run}));
        assert_eq!(summary["unchanged"], false, "{summary}");
        let recovery = f.sign(operation(run.into()));
        assert_eq!(f.submit("apply", &recovery)["error"], "approval");
        assert_eq!(f.submit(tool, &recovery)["completed"], 1);
        assert_eq!(f.submit(tool, &recovery)["error"], "replay");
        if tool == "rollback" {
            assert!(!f.file("a").exists())
        } else {
            let data = fs::read_to_string(f.file("a")).unwrap();
            assert!(!data.contains(LAYER));
            assert!(data.contains("astra-delivery@1"));
        }
    }
}

#[test]
fn restored_values_omit_unrelated_settings_and_distinguish_absence() {
    let f = Fixture::new(false);
    let file = f.file("a");
    fs::write(
        &file,
        br#"{"keep":"unrelated","columns":[{"id":"1","other":true}]}"#,
    )
    .unwrap();
    let applied = f.apply(f.edit());
    let batch = f
        .engine()
        .review(Action::Rollback(applied.run), 20)
        .unwrap();
    let changes = &batch.restores[0].changes;
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].pointer, "/columns/0/autoSpawn");
    assert_eq!(changes[0].current, Some(json!(true)));
    assert!(changes[0].original.is_none());
}

mod keyboard;

#[test]
fn mcp_rejects_changed_authority_target_and_state() {
    let f = Fixture::new(true);
    let broad = f.sign(f.edit());
    assert_eq!(f.submit("apply", &broad)["error"], "storage");
    let sign = || f.sign(f.scoped_delivery());
    let mut forged = sign();
    forged.signature = "0".repeat(128);
    assert_eq!(f.submit("apply", &forged)["error"], "approval");
    let mut swapped = sign();
    swapped.plan.body.targets[0].path = f.file("b");
    assert_eq!(f.submit("apply", &swapped)["error"], "approval");
    let r = sign();
    assert_eq!(
        f.rpc("apply", json!({"digest":r.plan.digest}))["error"],
        "approval"
    );
    f.time.set(20);
    assert_eq!(f.submit("apply", &r)["error"], "approval");
    f.time.set(11);
    f.supported.set(false);
    assert_eq!(f.submit("apply", &r)["error"], "blocked");
    f.supported.set(true);
    assert!(!f.file("a").exists() && !f.file("b").exists());
    fs::write(f.file("a"), br#"{"keep":"canary"}"#).unwrap();
    assert_eq!(f.submit("apply", &r)["error"], "stale");
    assert_eq!(fs::read(f.file("a")).unwrap(), br#"{"keep":"canary"}"#);
}

#[test]
fn signed_prompt_sync_round_trips_ruby_files_and_backups() {
    for upgrade in [false, true] {
        let f = Fixture::new(false);
        let ruby = |args: &[&str]| {
            let out = std::process::Command::new("../bin/kextra")
                .args(args)
                .env("HOME", &f.data)
                .env("KANGENTIC_DATA", &f.data)
                .output()
                .unwrap();
            assert!(out.status.success(), "Ruby fixture failed");
            String::from_utf8(out.stdout).unwrap()
        };
        let custom = json!({"id":"notes","name":"Notes","message":"user text"});
        if upgrade {
            fs::write(
                f.file("a"),
                encode(&json!({"prompts":[custom,{"id":"kextra-board-health","message":"old"}]}))
                    .unwrap(),
            )
            .unwrap();
            ruby(&[
                "set",
                "--board",
                "a",
                "--column",
                "Planning",
                "--set",
                "maxAgents=2",
                "--apply",
            ]);
        }
        let backups = f.data.join(".local/state/kangentic-extras/backups");
        let backup = upgrade.then(|| {
            fs::read_dir(&backups)
                .unwrap()
                .next()
                .unwrap()
                .unwrap()
                .path()
                .join("0.json")
        });
        let saved = backup.as_ref().map(|p| fs::read(p).unwrap());
        let before = fs::read(f.file("a")).ok();
        let op = Action::Apply(Edit {
            scope: Scope::Boards(vec!["a".into()]),
            operation: Operation::Prompts,
            config: None,
            map: None,
        });
        let run = f.apply(op.clone());
        let data: Value = config::read(&f.file("a")).unwrap();
        let entries = data["prompts"].as_array().unwrap();
        let managed: Vec<_> = entries
            .iter()
            .filter(|v| v["id"] == "kextra-board-health")
            .collect();
        assert_eq!(managed.len(), 1);
        assert_eq!(
            managed[0]["message"],
            include_str!("../../../prompts/board-health.md")
                .split_once('\n')
                .unwrap()
                .1
                .trim()
        );
        if upgrade {
            assert!(entries.contains(&custom));
        }
        assert!(f.sign(op).plan.unchanged());
        assert!(ruby(&["prompts", "--board", "a"]).contains("Already up to date"));
        f.apply(Action::Rollback(run.run));
        assert_eq!(fs::read(f.file("a")).ok(), before);
        assert_eq!(backup.map(|p| fs::read(p).unwrap()), saved);
    }
}
