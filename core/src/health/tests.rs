use super::*;
use serde_json::{Value, json};

const HEAD: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

fn observation(v: Value) -> Observation {
    Observation {
        source: "fixture".into(),
        revision: "first".into(),
        observed: 5000,
        facts: serde_json::from_value(v).unwrap(),
    }
}
fn card(number: u64, stage: &str, v: Value) -> Card {
    Card {
        id: format!("task-{number}"),
        number,
        stage: stage.into(),
        observations: vec![observation(v)],
    }
}
fn report(cards: Vec<Card>, time: u64) -> Report {
    analyze(
        BTreeMap::from([("A".into(), Some(("a".into(), Ok(cards))))]),
        time,
    )
    .unwrap()
}
fn has(r: &Report, reason: &str) -> bool {
    r.findings.iter().any(|f| f.evidence == reason)
}

#[test]
fn access_requires_current_evidence() {
    for (review, label) in [
        ("refused", "connection refused"),
        ("attachment_failed", "attachment failed"),
        ("suspended", "session suspended"),
        ("stale", "stale review"),
        ("no_turn_text", "retry skipped without turn text"),
    ] {
        let r = report(vec![card(1, "Planning", json!({"review":review}))], 5000);
        assert!(has(&r, label));
        assert_eq!(r.partial, review == "no_turn_text");
        assert!(r.findings[0].action.instruction.contains("proposal"));
    }
    let r = report(
        vec![
            card(1, "Planning", json!({"alternative_skipped":true})),
            card(
                2,
                "Planning",
                json!({"review":"verified","alternative_skipped":true}),
            ),
            card(
                3,
                "PR Review",
                json!({"pr":true,"guide":true,"review":"verified","tests_passed":true,"head":HEAD,"reviewed":HEAD}),
            ),
        ],
        5001,
    );
    assert_eq!(r.coverage["B1"].states["expected owner wait"], 2);
    assert!(has(&r, "review availability unknown"));
    assert_eq!(r.summary, "Amber");
}

#[test]
fn blank_evidence_identity_cannot_establish_access() {
    for (source, revision) in [(" ", "one"), ("fixture", "\t")] {
        let mut c = card(1, "Planning", json!({"review":"verified"}));
        c.observations[0].source = source.into();
        c.observations[0].revision = revision.into();
        let r = report(vec![c], 5000);
        assert!(r.partial);
        assert!(has(&r, "review availability unknown"));
    }
}

#[test]
fn stages_and_holds() {
    let r = report(
        vec![
            card(
                1,
                "Executing",
                json!({"scope_question":true,"deferred_to":7}),
            ),
            card(2, "Executing", json!({"scope_question":true})),
            card(3, "Testing", json!({"head":"first","reviewed":"second"})),
            card(
                4,
                "Testing",
                json!({"tests_passed":true,"head":HEAD,"reviewed":HEAD,"owner_wait":true}),
            ),
            card(5, "PR Review", json!({"pr":false,"guide":false})),
            card(6, "Done", json!({})),
            card(7, "Executing", json!({"hold":true,"stalled":true})),
            card(8, "Executing", json!({"stalled":true,"failures":3})),
            card(
                9,
                "Testing",
                json!({"tests_passed":true,"head":HEAD,"reviewed":HEAD}),
            ),
        ],
        5000,
    );
    for reason in [
        "reviewed SHA drift",
        "missing required tests",
        "obsolete Testing wait",
        "missing PR",
        "missing guided review",
        "main verification missing",
        "repeated failures",
        "stalled handoff",
    ] {
        assert!(has(&r, reason), "{reason}")
    }
    assert_eq!(r.decisions, ["B1#2"]);
    assert_eq!(r.coverage["B1"].states["deferred"], 1);
    assert!(r.findings.iter().all(|f| {
        !f.cards
            .iter()
            .any(|k| matches!(k.as_str(), "B1#7" | "B1#9"))
    }));
}

#[test]
fn cross_board_graph() {
    let task = |board| {
        card(
            1,
            "Executing",
            json!({"dependencies":[{"board":board,"card":1}],"resource":"pool","change":"file"}),
        )
    };
    let r = analyze(
        BTreeMap::from([
            (
                "A".into(),
                Some((
                    "a".into(),
                    Ok(vec![
                        task("B"),
                        task("B"),
                        card(2, "Executing", json!({})),
                        card(3, "To Do", json!({"dependencies":[{"board":"A","card":2}]})),
                    ]),
                )),
            ),
            (
                "B".into(),
                Some((
                    "b".into(),
                    Ok(vec![
                        task("A"),
                        card(2, "To Do", json!({"dependencies":[{"board":"C","card":1}]})),
                    ]),
                )),
            ),
            ("C".into(), None),
        ]),
        5000,
    )
    .unwrap();
    assert!(r.partial);
    assert_eq!(r.coverage["B1"].cards, 3);
    assert_eq!(r.coverage["B2"].cards, 2);
    for reason in [
        "board unavailable",
        "unavailable prerequisite",
        "dependency cycle",
        "shared resource",
        "conflicting work",
    ] {
        assert!(has(&r, reason))
    }
    assert_eq!(r.parallel_candidates, ["B1#2"]);
    assert_eq!(r.critical_path, ["B1#2", "B1#3"]);
    assert_eq!(r.prerequisites["B1#3"], BTreeSet::from(["B1#2".into()]));
    assert_eq!(r.summary, "Red");
}

#[test]
fn selection_and_drift() {
    let make = |rev: &str, reverse: bool, time| {
        let mut c = card(1, "Executing", json!({"stalled":true}));
        c.observations[0].revision = rev.into();
        let mut cards = vec![c, card(2, "Executing", json!({"harm":true}))];
        if reverse {
            cards[0]
                .observations
                .push(observation(json!({"stalled":true})));
            cards.reverse()
        }
        report(cards, time)
    };
    let r = make("first", false, 5000);
    let same = make("first", true, 5001);
    let changed = make("second", false, 5002);
    let id = &r.findings[0].action.id;
    assert_eq!(id, &changed.findings[0].action.id);
    assert!(r.select(BTreeSet::from(["unknown".into()]), 5010).is_err());
    let s = r.select(BTreeSet::from([id.clone()]), 5010).unwrap();
    s.check(&same, id).unwrap();
    assert!(s.check(&same, &r.findings[1].action.id).is_err());
    assert!(s.check(&changed, id).is_err());
    let mut replacement = card(2, "Executing", json!({"harm":true}));
    replacement.id = "replacement".into();
    let replaced = report(
        vec![replacement, card(1, "Executing", json!({"stalled":true}))],
        5002,
    );
    assert_ne!(id, &replaced.findings[0].action.id);
    assert!(s.check(&replaced, id).is_err());
    assert!(s.check(&make("first", false, 5010), id).is_err());
    let scope = analyze(
        BTreeMap::from([("B".into(), Some(("b".into(), Ok(vec![]))))]),
        5002,
    )
    .unwrap();
    assert!(s.check(&scope, id).is_err());
    let mut m = Monitor::default();
    assert_eq!(m.poll(&r), "baseline");
    assert_eq!(m.poll(&same), "unchanged");
    assert_eq!(m.poll(&changed), "changed");
    assert_eq!(m.poll(&changed), "unchanged");
    let stale = make("second", false, 9000);
    assert!(stale.partial);
    assert!(!has(&stale, "stalled handoff"));
    assert_eq!(m.poll(&stale), "changed_incomplete");
    let mut c = card(1, "Planning", json!({"review":"verified"}));
    c.observations
        .push(observation(json!({"review":"refused"})));
    assert_eq!(report(vec![c], 5000).findings[0].freshness, "conflicting");
}

#[test]
fn holds_preserve_review_diagnostics() {
    for (stage, mut facts, expected, partial) in [
        (
            "Planning",
            json!({"review":"refused"}),
            vec!["connection refused"],
            false,
        ),
        (
            "PR Review",
            json!({"tests_passed":true,"head":HEAD,"reviewed":HEAD,"pr":false,"guide":false,"review":"attachment_failed"}),
            vec!["attachment failed", "missing PR", "missing guided review"],
            false,
        ),
        (
            "PR Review",
            json!({"tests_passed":true,"head":HEAD,"reviewed":HEAD}),
            vec![
                "PR unknown",
                "guided review unknown",
                "review availability unknown",
            ],
            true,
        ),
        ("Planning", json!({"review":"verified"}), vec![], false),
    ] {
        facts["hold"] = json!(true);
        facts["stalled"] = json!(true);
        let r = report(vec![card(1, stage, facts)], 5000);
        assert_eq!(r.coverage["B1"].states["hold"], 1);
        assert_eq!(r.partial, partial);
        assert_eq!(
            r.findings.iter().map(|f| f.evidence).collect::<Vec<_>>(),
            expected
        );
        assert!(
            r.findings
                .iter()
                .all(|f| f.action.authorization.contains("Advisory"))
        );
    }
}

#[test]
fn assignments_survive_concurrent_diagnostics() {
    let snapshot = |owner| {
        report(
            vec![
                card(
                    1,
                    "Executing",
                    json!({"scope_question":true,"deferred_to":1}),
                ),
                card(2, "Executing", json!({"scope_question":true})),
                card(
                    3,
                    "Planning",
                    json!({"scope_question":true,"deferred_to":owner,"review":"verified"}),
                ),
                card(
                    4,
                    "Planning",
                    json!({"scope_question":true,"deferred_to":7,"hold":true,"review":"refused"}),
                ),
                card(
                    5,
                    "Executing",
                    json!({"scope_question":true,"deferred_to":7,"stalled":true}),
                ),
            ],
            5000,
        )
    };
    let r = snapshot(7);
    assert_eq!(r.decisions, ["B1#1", "B1#2"]);
    assert_eq!(r.coverage["B1"].states["expected owner wait"], 1);
    assert_eq!(r.coverage["B1"].states["hold"], 1);
    assert_eq!(
        serde_json::to_value(&r).unwrap()["deferrals"],
        json!({"B1#3":"B1#7","B1#4":"B1#7","B1#5":"B1#7"})
    );
    let mut monitor = Monitor::default();
    assert_eq!(monitor.poll(&r), "baseline");
    assert_eq!(monitor.poll(&snapshot(8)), "changed");
    assert_eq!(monitor.poll(&snapshot(8)), "unchanged");
}

#[test]
fn only_verified_done_clears_cross_board_chain() {
    let valid = json!({"integrated":true,"tests_passed":true,"head":HEAD,"reviewed":HEAD});
    for (patch, stale, cleared) in [
        (json!({"tests_passed":false}), false, false),
        (json!({"tests_passed":null}), false, false),
        (json!({"head":null,"reviewed":null}), false, false),
        (json!({"head":"","reviewed":""}), false, false),
        (json!({"head":"  ","reviewed":"  "}), false, false),
        (json!({"head":"abc","reviewed":"abc"}), false, false),
        (json!({"blockers":["missing_results"]}), false, false),
        (json!({"reviewed":"b"}), false, false),
        (json!({"integrated":false}), false, false),
        (json!({}), true, false),
        (json!({}), false, true),
    ] {
        let mut facts = valid.clone();
        facts
            .as_object_mut()
            .unwrap()
            .extend(patch.as_object().unwrap().clone());
        let mut done = card(2, "Done", facts);
        if stale {
            done.observations[0].observed = 1;
        }
        let chain = vec![
            card(1, "To Do", json!({"dependencies":[{"board":"B","card":2}]})),
            card(3, "To Do", json!({"dependencies":[{"board":"A","card":1}]})),
        ];
        let r = analyze(
            BTreeMap::from([
                ("A".into(), Some(("a".into(), Ok(chain)))),
                ("B".into(), Some(("b".into(), Ok(vec![done])))),
            ]),
            5000,
        )
        .unwrap();
        assert_eq!(r.prerequisites.contains_key("B1#1"), !cleared);
        if cleared {
            assert_eq!(r.parallel_candidates, ["B1#1"]);
            assert_eq!(r.critical_path, ["B1#1", "B1#3"]);
        } else {
            assert!(r.parallel_candidates.is_empty());
            assert_eq!(r.critical_path, ["B2#2", "B1#1", "B1#3"]);
            assert!(
                r.findings
                    .iter()
                    .any(|f| f.cards == ["B1#1"] && f.action.dependencies == ["B2#2"])
            );
        }
    }
}

#[test]
fn conflicting_facts_change_once() {
    let mut monitor = Monitor::default();
    for (harm, refresh, expected) in [
        (false, false, "baseline"),
        (true, false, "changed_incomplete"),
        (true, true, "unchanged"),
    ] {
        let mut c = card(1, "Executing", json!({}));
        c.observations
            .push(observation(json!({"failures":2,"harm":harm})));
        if refresh {
            c.observations.reverse();
            c.observations.push(observation(json!({})));
            c.observations[0].observed += 1;
        }
        let r = report(vec![c], 5002);
        assert!(r.partial);
        assert_eq!(monitor.poll(&r), expected);
        assert!(!serde_json::to_string(&r).unwrap().contains("harm"));
    }
}

#[test]
fn blockers_are_never_an_ordinary_owner_wait() {
    for blocker in [
        "missing_prerequisite",
        "skipped_comparison",
        "dirty_worktree",
        "missing_results",
        "incomplete_reviewed_sha",
        "base_drift",
        "missing_tool",
        "startup_failed",
        "no_ci",
        "failed_ci",
        "pending_ci",
        "stale_decision",
        "scope_conflict",
    ] {
        let r = report(
            vec![card(
                1,
                "Planning",
                json!({"review":"verified","blockers":[blocker]}),
            )],
            5000,
        );
        assert_eq!(r.coverage["B1"].states["attention"], 1);
        assert_eq!(r.findings.len(), 1);
        assert_eq!(r.findings[0].priority, Priority::P1);
    }
}

#[test]
fn partial_approval_then_reassessment_and_a_new_request() {
    let initial = report(
        vec![
            card(1, "Executing", json!({"harm":true})),
            card(2, "Executing", json!({"stalled":true})),
        ],
        5000,
    );
    let approved = &initial.findings[0].action.id;
    let selection = initial
        .select(BTreeSet::from([approved.clone()]), 5010)
        .unwrap();
    selection.check(&initial, approved).unwrap();
    assert!(
        selection
            .check(&initial, &initial.findings[1].action.id)
            .is_err()
    );
    let reassess = |new_harm, stalled, time| {
        report(
            vec![
                card(1, "Executing", json!({})),
                card(2, "Executing", json!({"stalled":stalled})),
                card(3, "Executing", json!({"harm":new_harm})),
            ],
            time,
        )
    };
    let after = reassess(false, true, 5001);
    assert_eq!(after.findings.len(), 1);
    assert!(has(&after, "stalled handoff"));
    assert!(selection.check(&after, approved).is_err());
    let fresh = reassess(true, true, 5002);
    assert_eq!(fresh.findings[0].cards, ["B1#3"]);
    assert_eq!(fresh.findings[0].priority, Priority::P0);
    for finding in &fresh.findings {
        assert!(selection.check(&fresh, &finding.action.id).is_err());
    }
    assert!(
        fresh
            .select(
                fresh.findings.iter().map(|f| f.action.id.clone()).collect(),
                5020
            )
            .is_ok()
    );
    let clear = reassess(false, false, 5003);
    assert!(clear.findings.is_empty());
    assert!(clear.select(BTreeSet::new(), 5020).is_err());
}
