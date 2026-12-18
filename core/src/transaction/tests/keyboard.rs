// Compile the keyboard path inside the private engine test boundary. No
// dependency feature or public API can install a test key or live adapter.

include!("../../../../cli/src/wizard/mod.rs");
use super::Fixture;
use crossterm::event::Event;
use ratatui_core::layout::Rect;
use std::fs;

#[test]
fn noninteractive_entry_rejects_before_opening_data() {
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        assert!(matches!(
            run(Path::new(""), None, None),
            Err(Error::Terminal)
        ));
    }
}

impl TestTransactions for Fixture {
    fn preview(
        &self,
        store: &Store,
        request: &mut kextra_core::preview::Request,
    ) -> Result<Vec<kextra_core::preview::Preview>> {
        use kextra_core::preview;
        if !self.live {
            return preview::preview(store, request);
        }
        let config = &mut request.config;
        for project in store.projects() {
            let local = config::optional(&self.file(&project.id))?;
            let inventory = super::Adapter::inventory(self, &project.id, &local)?;
            config
                .boards
                .entry(project.name.clone())
                .or_default()
                .inventory = Some(inventory);
        }
        preview::compose(store, request, true, |id, _| {
            config::optional(&self.file(id))
        })
    }
    fn review(&self, action: tx::Action, expires: u64) -> Result<tx::Review> {
        self.engine().review(action, expires)
    }
    fn apply(&self, receipt: &tx::Receipt) -> Result<tx::Report> {
        self.engine().apply(receipt)
    }
    fn verify(&self, run: &str) -> Result<tx::Report> {
        self.engine().verify(run)
    }
}

fn keys(w: &mut Wizard, input: &str) {
    for key in events(input) {
        let Event::Key(key) = key else { unreachable!() };
        assert!(w.key(key, 10).unwrap());
    }
}

fn events(input: &str) -> impl Iterator<Item = Event> + '_ {
    input.chars().map(|c| {
        Event::Key(KeyEvent::from(match c {
            '\n' => Key::Enter,
            _ => Key::Char(c),
        }))
    })
}

fn preview<'a>(f: &'a Fixture, input: &str) -> Wizard<'a> {
    let mut w = Wizard::new(&f.data, None, Some(&f.state)).unwrap();
    w.transactions = Some(f);
    keys(&mut w, input);
    assert_eq!(w.page.step, Step::Preview);
    w
}

// Sign only the on-disk copy exposed to the independent reviewer.
fn approve(f: &Fixture, w: &mut Wizard) {
    keys(w, "r");
    let path = f.state.join(w.copy.as_ref().unwrap().name());
    let plan: tx::Plan = config::read(&path).unwrap();
    let signature = super::hex(
        f.key
            .sign(format!("kextra-human-v1:{}", plan.digest()).as_bytes())
            .as_ref(),
    );
    let receipt = f.data.join("signed.json");
    fs::write(
        &receipt,
        super::encode(&tx::Receipt { plan, signature }).unwrap(),
    )
    .unwrap();
    keys(w, &format!("{}\nCLOSED\n", receipt.display()));
    assert_eq!(w.page.step, Step::Confirm);
    assert!(!path.exists());
}

fn commit_and_verify(f: &Fixture, w: &mut Wizard) -> String {
    approve(f, w);
    keys(w, "APPLY\n");
    assert_eq!(w.page.step, Step::Report);
    let report = w.report.as_ref().unwrap();
    assert!(!report.failed());
    assert_eq!(report.completed, ["a"]);
    let run = report.run.clone();
    keys(w, "v");
    let verified = w.report.as_ref().unwrap();
    assert_eq!(verified.run, run);
    assert_eq!(verified.persisted["a"], tx::Evidence::Verified);
    assert!(!verified.failed());
    assert!(!f.file("b").exists());
    run
}

#[test]
fn signed_copy_bulk_and_prompts_restore_included_board() {
    for input in ["1\n2\n2\n0\n", "2\n2\n2\n2,3\n1\n1\n", "3\n2\n2\n"] {
        let f = Fixture::new(false);
        super::Connection::open(f.data.join("projects/b.db"))
            .unwrap()
            .execute_batch("UPDATE swimlanes SET auto_spawn=1 WHERE id='1'")
            .unwrap();
        let mut w = preview(&f, input);
        commit_and_verify(&f, &mut w);
        assert!(f.file("a").exists());
        let repeat = preview(&f, input);
        assert!(repeat.plan.is_none());
        assert_eq!(repeat.lines[0], "0 pending changes");
        keys(&mut w, "u");
        assert!(
            !w.lines
                .iter()
                .any(|line| line.contains("may launch agents"))
        );
        commit_and_verify(&f, &mut w);
        assert!(!f.file("a").exists());
    }
}

#[test]
fn signed_delivery_undo_and_removal() {
    for (base, layer) in [(true, false), (false, true), (true, true)] {
        let f = Fixture::new(true);
        let original = br#"{"columns":[{"id":"1","agent":"codex"},{"id":"4","next":"6","wait":"native"}],"keep":"custom"}"#;
        fs::write(f.file("a"), original).unwrap();
        let input = format!("4\n2\n2\n{}\n{}\n", 1 + u8::from(base), 1 + u8::from(layer));
        let mut w = preview(&f, &input);
        let tx::Action::Apply(mut edit) = f.edit() else {
            unreachable!()
        };
        edit.scope = tx::Scope::Boards(vec!["a".into()]);
        let super::Operation::Configure(options) = &mut edit.operation else {
            unreachable!()
        };
        if !base {
            options.preset = None;
        }
        if !layer {
            options.layers.clear();
        }
        assert!(w.lines.iter().any(|line| line.contains("demo/sample")));
        let plan = w.plan.as_ref().unwrap();
        let reference = f
            .engine()
            .plan(tx::Action::Apply(edit), plan.expires())
            .unwrap();
        let mut body = json!(&reference.body);
        body["nonce"] = json!(plan.body.nonce);
        assert_eq!(json!(&plan.body), body);
        let run = commit_and_verify(&f, &mut w);
        let applied: Value = config::read(&f.file("a")).unwrap();
        assert_eq!(applied["keep"], "custom");
        assert_eq!(
            applied["columns"][0]
                .to_string()
                .matches("Start interactive native /plan")
                .count(),
            1
        );
        assert_eq!(applied["columns"][1]["wait"], "none");
        let repeat = preview(&f, &input);
        assert!(repeat.plan.is_none());
        assert_eq!(repeat.lines[0], "0 pending changes");
        assert!(!repeat.lines.iter().any(|line| line.starts_with("Blocked")));
        keys(&mut w, "u");
        assert!(w.lines.iter().any(|line| line.contains("Restore a")));
        assert_ne!(run, commit_and_verify(&f, &mut w));
        assert_eq!(fs::read(f.file("a")).unwrap(), original);
        if layer {
            let mut w = preview(&f, &input);
            commit_and_verify(&f, &mut w);
            keys(&mut w, "l");
            assert!(w.plan.is_some());
            commit_and_verify(&f, &mut w);
            let local: Value = config::read(&f.file("a")).unwrap();
            if !base {
                assert_eq!(local, serde_json::from_slice::<Value>(original).unwrap());
                continue;
            }
            assert!(
                local["columns"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|row| row["id"] == "5" && row["wait"] == "native")
            );
        }
    }
}

#[test]
fn undo_warns_for_direct_and_inherited_start_before_approval() {
    for inherited in [false, true] {
        let f = Fixture::new(false);
        let file = f.file("a");
        if inherited {
            super::Connection::open(f.data.join("projects/a.db"))
                .unwrap()
                .execute_batch("UPDATE swimlanes SET auto_spawn=1 WHERE id='1'")
                .unwrap();
        } else {
            fs::write(&file, br#"{"columns":[{"id":"1","autoSpawn":true}]}"#).unwrap();
        }
        let original = fs::read(&file).ok();
        let mut w = preview(&f, "2\n2\n2\n2\n1\n2\n");
        let run = commit_and_verify(&f, &mut w);
        let disabled = fs::read(&file).unwrap();
        keys(&mut w, "u");
        assert!(w.lines[1].contains("may launch agents"));
        assert!(!w.key(KeyEvent::from(Key::Esc), 10).unwrap());
        assert_eq!(fs::read(&file).unwrap(), disabled);
        let mut w = preview(&f, &format!("6\n{run}\n"));
        assert!(w.lines[1].contains("may launch agents"));
        commit_and_verify(&f, &mut w);
        assert_eq!(fs::read(&file).ok(), original);
    }
}

#[test]
fn trailing_tab_does_not_confirm_a_signed_plan() {
    let f = Fixture::new(false);
    let mut w = preview(&f, "2\n2\n2\n2\n1\n1\n");
    approve(&f, &mut w);
    keys(&mut w, "APPLY");
    assert!(w.key(KeyEvent::from(Key::Tab), 10).unwrap());
    assert!(!w.key(KeyEvent::from(Key::Enter), 10).unwrap());
    assert!(!f.file("a").exists());
    assert_eq!(fs::read_dir(&f.state).unwrap().count(), 0);
}

#[test]
fn stale_after_closed_rejected_on_apply() {
    let f = Fixture::new(false);
    let mut w = preview(&f, "2\n2\n2\n2\n1\n1\n");
    approve(&f, &mut w);
    fs::write(f.file("a"), b"{}").unwrap();
    keys(&mut w, "APPLY");
    assert!(matches!(
        w.key(KeyEvent::from(Key::Enter), 10),
        Err(Error::Stale)
    ));
    assert_eq!(fs::read(f.file("a")).unwrap(), b"{}");
    assert_eq!(fs::read_dir(&f.state).unwrap().count(), 0);
}

#[test]
fn post_write_failures_preserve_recovery_after_cleanup() {
    use terminal::Mode::*;
    for partial in [false, true] {
        for fault in ["render", "cleanup", "input", "stdout", "none"] {
            let f = Fixture::new(false);
            if partial {
                f.fault.set("second");
            }
            let mut w = preview(&f, "2\n2\n0\n2\n1\n1\n");
            approve(&f, &mut w);
            let mut input = events("APPLY\n");
            let mut restored = vec![];
            let result = terminal::scoped(
                |mode, on| {
                    if !on {
                        restored.push(mode);
                        if mode == Hidden && fault == "cleanup" {
                            return Err(io::Error::other("cleanup"));
                        }
                    }
                    Ok(())
                },
                || {
                    terminal::drive(
                        &mut w,
                        |w| {
                            if w.report.is_some() && fault == "render" {
                                return Err(io::ErrorKind::BrokenPipe.into());
                            }
                            Ok(Rect::new(0, 0, 80, 24))
                        },
                        || {
                            input.next().ok_or_else(|| {
                                if fault == "input" {
                                    io::ErrorKind::BrokenPipe
                                } else {
                                    io::ErrorKind::UnexpectedEof
                                }
                                .into()
                            })
                        },
                    )
                },
            );
            assert_eq!(restored, [Hidden, Alternate, Raw]);
            let report = w.report.as_ref().unwrap();
            assert_eq!(report.failed(), partial);
            assert_eq!(report.persisted["a"], tx::Evidence::Verified);
            assert_eq!(f.file("b").exists(), !partial);
            if partial {
                assert!(matches!(report.error, Some(Error::Storage)));
                assert_eq!(report.untouched, ["b"]);
            }
            let mut err = vec![];
            let mut out = vec![];
            let status = if fault == "stdout" {
                finish(result, Some(report), &mut [][..], &mut err)
            } else {
                finish(result, Some(report), &mut out, &mut err)
            };
            if fault == "none" {
                assert_eq!(status.unwrap()["failed"], partial);
                assert_eq!(
                    serde_json::from_slice::<Value>(&out).unwrap(),
                    json!(report)
                );
            } else {
                assert!(matches!(status, Err(Error::Terminal)));
                let message = String::from_utf8(err).unwrap();
                let (hint, body) = message.split_once('\n').unwrap();
                assert!(hint.contains(&format!("Verify run {}", report.run_id())));
                assert_eq!(serde_json::from_str::<Value>(body).unwrap(), json!(report));
                assert_eq!(
                    f.engine().verify(report.run_id()).unwrap().persisted,
                    report.persisted
                );
            }
        }
    }
}

fn local_layer(f: &Fixture) -> PathBuf {
    let path = f.data.join("layers");
    fs::create_dir(&path).unwrap();
    super::chmod(&path, 0o700);
    let sample = include_str!("../../../../examples/review-notes.json")
        .replace("\"Review\"", "\"Code Review\"");
    fs::write(path.join("notes.json"), sample).unwrap();
    path
}
fn local_preview<'a>(f: &'a Fixture, dir: &Path) -> Wizard<'a> {
    let mut w = Wizard::new(&f.data, None, Some(&f.state)).unwrap();
    w.draft.directory = Some(dir.into());
    w.transactions = Some(f);
    keys(&mut w, "4\n2\n2\n1\n");
    assert!(w.page.choices[3].contains("review-notes"));
    keys(&mut w, "4\n");
    assert_eq!(w.page.step, Step::Preview);
    assert!(w.lines.iter().any(|s| s.contains("review-notes@1")));
    assert!(w.lines.iter().any(|s| s.contains("board-health@1")));
    w
}

#[test]
fn local_definition_signed_install_remove_and_undo() {
    for remove in [true, false] {
        let f = Fixture::new(false);
        let dir = local_layer(&f);
        let original = br#"{"keep":"custom","prompts":[
            {"id":"kextra-board-health","name":"old","other":true}
        ]}"#;
        fs::write(f.file("a"), original).unwrap();
        let mut w = local_preview(&f, &dir);
        let plan = w.plan.as_ref().unwrap();
        let reference = f
            .engine()
            .plan(
                tx::Action::Apply(tx::Edit {
                    scope: tx::Scope::Boards(vec!["a".into()]),
                    operation: super::Operation::Configure(super::Configure {
                        directory: Some(dir.clone()),
                        layers: vec!["review-notes".into()],
                        ..Default::default()
                    }),
                    config: None,
                    map: None,
                }),
                plan.expires(),
            )
            .unwrap();
        assert_eq!(json!(reference.body.targets), json!(plan.body.targets));
        let run = commit_and_verify(&f, &mut w);
        let applied: Value = config::read(&f.file("a")).unwrap();
        assert_eq!(applied["prompts"][1]["id"], "kextra-local-notes");
        assert_eq!(applied["columns"][0]["maxAgents"], 1);
        assert!(local_preview(&f, &dir).plan.is_none());
        keys(&mut w, if remove { "l" } else { "u" });
        assert_ne!(commit_and_verify(&f, &mut w), run);
        let restored: Value = config::read(&f.file("a")).unwrap();
        assert_eq!(restored, serde_json::from_slice::<Value>(original).unwrap());
    }
}

#[test]
fn local_definition_changed_or_missing_after_signing() {
    for missing in [true, false] {
        let f = Fixture::new(false);
        let dir = local_layer(&f);
        let mut w = local_preview(&f, &dir);
        approve(&f, &mut w);
        let file = dir.join("notes.json");
        if missing {
            fs::remove_file(file).unwrap()
        } else {
            let text = fs::read_to_string(&file).unwrap();
            fs::write(file, format!("{text}\n")).unwrap();
        }
        keys(&mut w, "APPLY");
        assert!(w.key(KeyEvent::from(Key::Enter), 10).is_err());
        assert!(!f.file("a").exists() && !f.file("b").exists());
        assert_eq!(fs::read_dir(&f.state).unwrap().count(), 0);
    }
}

#[test]
fn removal_keeps_matching_defaults_and_warns_before_exposing_automatic_starts() {
    let f = Fixture::new(false);
    let dir = local_layer(&f);
    super::Connection::open(f.data.join("projects/a.db"))
        .unwrap()
        .execute_batch("UPDATE swimlanes SET auto_spawn=1, max_agents=1 WHERE id='3'")
        .unwrap();
    let file = dir.join("notes.json");
    let mut layer: Value = config::read(&file).unwrap();
    layer["operations"]
        .as_array_mut()
        .unwrap()
        .push(json!({"op":"set","column":"Code Review","field":"autoSpawn","value":false}));
    fs::write(file, layer.to_string()).unwrap();
    let mut w = local_preview(&f, &dir);
    commit_and_verify(&f, &mut w);
    keys(&mut w, "l");
    assert!(w.lines[1].contains("may launch agents"));
    commit_and_verify(&f, &mut w);
    assert_eq!(config::read::<Value>(&f.file("a")).unwrap(), json!({}));
}

#[test]
fn combined_local_and_delivery_removal_keeps_astra() {
    let f = Fixture::new(true);
    let dir = local_layer(&f);
    let mut w = Wizard::new(&f.data, None, Some(&f.state)).unwrap();
    w.draft.directory = Some(dir);
    w.transactions = Some(&f);
    keys(&mut w, "4\n2\n2\n2\n2,4\n");
    assert!(
        w.lines
            .iter()
            .any(|s| s.contains("With Plannotator approvals"))
    );
    commit_and_verify(&f, &mut w);
    keys(&mut w, "l");
    commit_and_verify(&f, &mut w);
    let local: Value = config::read(&f.file("a")).unwrap();
    assert!(local.get("prompts").is_none());
    assert!(local.to_string().contains("astra-delivery@1"));
    assert!(!local.to_string().contains("with-plannotator-approvals"));
    assert!(
        local["columns"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["id"] == "3" && c.get("maxAgents").is_none() && c["autoSpawn"] == true)
    );
}

fn snapshot(dir: &Path) -> std::collections::BTreeMap<PathBuf, Vec<u8>> {
    let mut files = std::collections::BTreeMap::new();
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            files.extend(snapshot(&path));
            files.insert(path, vec![]);
        } else {
            files.insert(path.clone(), fs::read(path).unwrap());
        }
    }
    files
}

#[test]
fn removal_policy_checks_effective_settings_before_review() {
    for case in ["inherited", "explicit", "automatic", "mixed", "permitted"] {
        let f = Fixture::new(false);
        let dir = local_layer(&f);
        let field = if case == "automatic" {
            super::Connection::open(f.data.join("projects/a.db"))
                .unwrap()
                .execute_batch("UPDATE swimlanes SET auto_spawn=1 WHERE id='3'")
                .unwrap();
            let file = dir.join("notes.json");
            let mut layer: Value = config::read(&file).unwrap();
            layer["operations"][0] =
                json!({"op":"set","column":"Code Review","field":"autoSpawn","value":false});
            fs::write(file, layer.to_string()).unwrap();
            "autoSpawn"
        } else {
            "maxAgents"
        };
        if case == "explicit" {
            fs::write(f.file("a"), br#"{"columns":[{"id":"3","maxAgents":2}]}"#).unwrap();
        }
        if matches!(case, "mixed" | "permitted") {
            super::Connection::open(f.data.join("projects/a.db"))
                .unwrap()
                .execute_batch("UPDATE swimlanes SET max_agents=1 WHERE id='3'")
                .unwrap();
        }
        let policy = f.data.join("policy.json");
        let required = if case == "automatic" {
            json!(false)
        } else {
            json!(1)
        };
        fs::write(
            &policy,
            json!({"version":1,"policy":{"Code Review":{(field):required}}}).to_string(),
        )
        .unwrap();
        let mut w = Wizard::new(&f.data, Some(policy), Some(&f.state)).unwrap();
        w.draft.directory = Some(dir);
        w.transactions = Some(&f);
        keys(
            &mut w,
            if case == "mixed" {
                "4\n2\n0\n1\n4\n"
            } else {
                "4\n2\n2\n1\n4\n"
            },
        );
        approve(&f, &mut w);
        keys(&mut w, "APPLY\nv");
        let report = w.report.as_ref().unwrap();
        assert!(!report.failed());
        let action = tx::Action::RemoveLayer(report.run.clone());
        let before = snapshot(&f.data);
        if case == "permitted" {
            f.engine().plan(action, 20).unwrap();
            keys(&mut w, "l");
            commit_and_verify(&f, &mut w);
            assert_eq!(config::read::<Value>(&f.file("a")).unwrap(), json!({}));
            continue;
        }
        assert!(
            matches!(
                f.engine().plan(action.clone(), 20),
                Err(Error::RemovalPolicy { .. })
            ),
            "{case}"
        );
        // A signed request for the inverse must still fail policy during rebuild.
        // Rollback remains separately available and supplies a fresh nonce.
        let mut body = f
            .engine()
            .plan(tx::Action::Rollback(report.run.clone()), 20)
            .unwrap()
            .body;
        body.action = action;
        let plan = tx::Plan::new(body).unwrap();
        let signature = super::hex(
            f.key
                .sign(format!("kextra-human-v1:{}", plan.digest()).as_bytes())
                .as_ref(),
        );
        assert!(matches!(
            f.engine().apply(&tx::Receipt { plan, signature }),
            Err(Error::RemovalPolicy { .. })
        ));
        keys(&mut w, "l");
        let board = if case == "mixed" { "b" } else { "a" };
        assert!(
            w.lines
                .iter()
                .any(|line| line.contains(&format!("board {board} ")) && line.contains(field)),
            "{:?}",
            w.lines
        );
        assert!(w.plan.is_none());
        assert_eq!(snapshot(&f.data), before);
    }
}
