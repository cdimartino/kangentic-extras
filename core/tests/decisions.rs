use kextra_core::policy::*;
const PLAN: &str = "<proposed_plan>\nImplement scoped changes.\n</proposed_plan>";
const REQUIRED: &[RequiredCheck] = &[
    RequiredCheck {
        command: "cargo build --workspace --locked",
        reports_count: false,
    },
    RequiredCheck {
        command: "cargo fmt --all -- --check",
        reports_count: false,
    },
    RequiredCheck {
        command: "cargo clippy --workspace --all-targets --locked -- -D warnings",
        reports_count: false,
    },
    RequiredCheck {
        command: "cargo test --workspace --locked",
        reports_count: true,
    },
    RequiredCheck {
        command: "python3 test/contract.py target/debug/kextra --validate",
        reports_count: true,
    },
    RequiredCheck {
        command: "ruby test/kextra_test.rb",
        reports_count: true,
    },
    RequiredCheck {
        command: "security",
        reports_count: false,
    },
    RequiredCheck {
        command: "privacy",
        reports_count: false,
    },
];
const RESULTS: [ResultRecord; 8] = {
    let mut rows = [ResultRecord {
        command: "",
        outcome: Checks::Passed,
        count: None,
        skipped: 0,
    }; 8];
    let mut i = 0;
    while i < rows.len() {
        rows[i].command = REQUIRED[i].command;
        i += 1;
    }
    rows[3].count = Some(12);
    rows[4].count = Some(20);
    rows[5].count = Some(8);
    rows
};
fn live(stage: Stage) -> Live {
    Live {
        stage,
        fresh: true,
        unused: true,
        now: 8,
        mode: Mode::Plannotator,
    }
}
fn approval<T>(scope: T) -> Receipt<T> {
    Receipt {
        scope,
        decision: Decision::Approve,
        mode: Mode::Plannotator,
        expires: 10,
        revoked: false,
    }
}

#[test]
fn private_plan_revisions() {
    use PlanAction::*;
    let l = live(Stage::Planning);
    let q = Proposal {
        board: "board",
        task: "card",
        visit: "visit",
        session: "one",
        revision: "first",
    };
    let url = "http://localhost:4321/review";
    let link = Link {
        proposal: q,
        url,
        reachable: true,
        clickable_on_card: true,
        browser_opened: false,
    };
    let p = Planning {
        proposal: q,
        readonly: true,
        actual_plan_mode: true,
        suspended: false,
        retry: false,
        latest: Some(Draft {
            scope: q,
            text: PLAN,
        }),
        turn_text: Some(PLAN),
        markdown_end: None,
        connection: Connection::Verified { board: q.board },
        uncertain_write: false,
        tooling: true,
        link: Some(link),
        receipt: None,
    };
    assert_eq!(
        planning(l, p),
        AwaitOwner {
            url,
            retry_browser: true
        }
    );
    assert_eq!(planning(l, Planning { link: None, ..p }), OpenPrivate(q));
    assert_eq!(
        planning(
            l,
            Planning {
                actual_plan_mode: false,
                ..p
            }
        ),
        RetryInteractivePlanKeepingDraft
    );
    let retry = Planning {
        retry: true,
        turn_text: None,
        ..p
    };
    assert_eq!(
        planning(l, retry),
        AwaitOwner {
            url,
            retry_browser: true
        }
    );
    assert_eq!(
        planning(
            l,
            Planning {
                receipt: Some(approval(q)),
                ..retry
            }
        ),
        AwaitOwner {
            url,
            retry_browser: true
        }
    );
    assert_eq!(
        planning(
            l,
            Planning {
                link: None,
                ..retry
            }
        ),
        OpenPrivate(q)
    );
    let feedback = Planning {
        receipt: Some(Receipt {
            decision: Decision::Changes,
            ..approval(q)
        }),
        ..p
    };
    assert_eq!(
        planning(
            l,
            Planning {
                uncertain_write: true,
                ..feedback
            }
        ),
        ReconcileReview
    );
    assert_eq!(
        planning(
            l,
            Planning {
                connection: Connection::Stale,
                ..feedback
            }
        ),
        ReconcileReview
    );
    assert_eq!(
        planning(
            l,
            Planning {
                retry: true,
                ..feedback
            }
        ),
        Hold
    );
    for stale in [
        Proposal { visit: "old", ..q },
        Proposal {
            session: "old",
            ..q
        },
        Proposal {
            revision: "old",
            ..q
        },
        Proposal { task: "other", ..q },
    ] {
        assert_eq!(
            planning(
                l,
                Planning {
                    latest: Some(Draft {
                        scope: stale,
                        text: PLAN
                    }),
                    ..retry
                }
            ),
            RecoverDraft
        );
        assert_eq!(
            planning(
                l,
                Planning {
                    link: Some(Link {
                        proposal: stale,
                        ..link
                    }),
                    ..retry
                }
            ),
            ReconcileReview
        );
    }
    for bad in [
        Planning {
            latest: None,
            ..retry
        },
        Planning {
            suspended: true,
            ..retry
        },
        Planning {
            turn_text: Some("draft"),
            ..retry
        },
        Planning {
            turn_text: None,
            ..p
        },
    ] {
        assert_eq!(planning(l, bad), RecoverDraft);
        assert!(planning(l, bad).retry_instructions().is_some());
    }
    for connection in [
        Connection::Stale,
        Connection::Verified { board: "other" },
        Connection::ReadFailed { retries: 2 },
    ] {
        assert_eq!(
            planning(
                l,
                Planning {
                    connection,
                    link: None,
                    ..retry
                }
            ),
            ReconcileReview
        );
    }
    assert_eq!(
        planning(
            l,
            Planning {
                connection: Connection::ReadFailed { retries: 1 },
                ..retry
            }
        ),
        RetryRead
    );
    assert_eq!(
        planning(
            l,
            Planning {
                uncertain_write: true,
                link: None,
                ..retry
            }
        ),
        ReconcileReview
    );
    let p = Planning {
        receipt: Some(approval(q)),
        ..p
    };
    assert_eq!(planning(l, p), ExecuteOnce(q));
    for event in [
        Live { unused: false, ..l },
        Live { fresh: false, ..l },
        Live { now: 10, ..l },
        live(Stage::Executing),
    ] {
        assert_eq!(planning(event, p), Hold);
    }
    assert_eq!(
        planning(
            l,
            Planning {
                tooling: false,
                ..p
            }
        ),
        RetryLocalTool
    );
    assert_eq!(
        planning(
            l,
            Planning {
                link: Some(Link {
                    clickable_on_card: false,
                    ..link
                }),
                ..p
            }
        ),
        RetryCardLink
    );
    assert_eq!(
        planning(
            l,
            Planning {
                link: Some(Link {
                    reachable: false,
                    ..link
                }),
                ..p
            }
        ),
        ReconcileReview
    );
    for decision in [
        Decision::Dismiss,
        Decision::Cancel,
        Decision::Timeout,
        Decision::Error,
        Decision::Comment,
        Decision::Changes,
    ] {
        let action = planning(
            l,
            Planning {
                receipt: Some(Receipt {
                    decision,
                    ..approval(q)
                }),
                ..p
            },
        );
        assert_eq!(
            action,
            if decision == Decision::Changes {
                RevisePrivately(q)
            } else {
                Hold
            }
        );
    }
    let q2 = Proposal {
        revision: "second",
        ..q
    };
    let revised = Planning {
        proposal: q2,
        latest: Some(Draft {
            scope: q2,
            text: PLAN,
        }),
        ..p
    };
    assert_eq!(planning(l, revised), Hold);
    let revised = Planning {
        link: Some(Link {
            proposal: q2,
            ..link
        }),
        ..revised
    };
    assert_eq!(planning(l, revised), Hold);
    assert_eq!(
        planning(
            l,
            Planning {
                receipt: Some(approval(q2)),
                ..revised
            }
        ),
        ExecuteOnce(q2)
    );
    let native = Live {
        mode: Mode::Native,
        ..l
    };
    assert_eq!(planning(native, p), Hold);
    assert_eq!(
        planning(
            native,
            Planning {
                tooling: false,
                link: None,
                receipt: Some(Receipt {
                    mode: Mode::Native,
                    ..approval(q)
                }),
                ..p
            }
        ),
        ExecuteOnce(q)
    );
}

const REV: Revision = Revision {
    board: "board",
    task: "card",
    account: "sample",
    repository: "sample/project",
    branch: "topic",
    head: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
    base: "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
    attempt: "one",
    proposal: Proposal {
        board: "board",
        task: "card",
        visit: "visit",
        session: "one",
        revision: "approved",
    },
};
const PR: PullRequest = PullRequest {
    revision: REV,
    number: 3,
    link: "https://example.org/sample/project/pull/3",
    review_revision: "guide",
};
fn passing() -> Delivery<'static> {
    Delivery {
        evidence: Evidence {
            current: REV,
            required: REQUIRED,
            work: Work {
                revision: REV,
                approved_plan: Some(REV.proposal),
                implemented: true,
                self_reviewed: true,
                tested: true,
                committed: true,
            },
            review: Some(Review {
                revision: REV,
                independent: true,
                isolated: true,
                fresh: true,
                full_branch: true,
                reconciled_plan_and_criteria: true,
                dependencies_checked: true,
                deferred: &[Deferred {
                    finding: "wizard",
                    owner_card: 4,
                    explicitly_deferred: true,
                    affects_current_gate: false,
                }],
                unresolved: false,
                risks: "closed snapshot",
                passed: true,
            }),
            tests: Some(Tests {
                revision: REV,
                clean: true,
                prerequisites_verified: true,
                results: &RESULTS,
                exclusions: &[],
                evidence: "passed",
                risks: "reviewed",
            }),
        },
        requests: &[PR],
        previous: Some(3),
        destination_verified: true,
        guide: Some(Guide {
            request: PR,
            reading_order: "start here",
            file_explanations: "changes",
            risks: "reviewed",
            tests: "passed",
            rollback: "revert",
            explicit_decision: true,
            pr_link: PR.link,
        }),
        tooling: true,
        guide_open: true,
        receipt: Some(approval(PR)),
        checks: Some((REV, Checks::Passed)),
        serialized: true,
        blocked: false,
        integration: None,
    }
}
#[test]
fn review_testing_and_publication() {
    use Action::*;
    let d = passing();
    let l = live(Stage::PrReview);
    for (from, to) in [
        (Stage::Executing, Stage::CodeReview),
        (Stage::CodeReview, Stage::Testing),
        (Stage::Testing, Stage::PrReview),
    ] {
        assert_eq!(
            delivery(live(from), Delivery { receipt: None, ..d }),
            Advance(to)
        );
    }
    let native = Live {
        mode: Mode::Native,
        ..l
    };
    let base = Delivery {
        guide: None,
        tooling: false,
        receipt: Some(Receipt {
            mode: Mode::Native,
            ..approval(PR)
        }),
        ..d
    };
    assert_eq!(delivery(native, base), Advance(Stage::Merge));
    assert_eq!(delivery(l, base), Hold);
    let mut unapproved = d;
    unapproved.evidence.work.approved_plan = None;
    assert_eq!(delivery(live(Stage::Executing), unapproved), Hold);
    let mut invalid = d;
    invalid.evidence.review.as_mut().unwrap().isolated = false;
    for stage in [
        Stage::CodeReview,
        Stage::Testing,
        Stage::PrReview,
        Stage::Merge,
    ] {
        assert_eq!(delivery(live(stage), invalid), Hold);
    }
    let mut failed = d;
    failed.evidence.tests.as_mut().unwrap().results = &RESULTS[..7];
    assert_eq!(delivery(live(Stage::Testing), failed), Hold);
    assert_eq!(delivery(l, failed), Hold);
    let unpublished = Delivery {
        requests: &[],
        previous: None,
        receipt: None,
        guide: None,
        guide_open: false,
        ..d
    };
    assert_eq!(delivery(l, unpublished), CreateOne);
    assert_eq!(
        delivery(
            l,
            Delivery {
                tooling: false,
                ..unpublished
            }
        ),
        Hold
    );
    assert_eq!(
        delivery(
            l,
            Delivery {
                blocked: true,
                ..unpublished
            }
        ),
        Hold
    );
    assert_eq!(
        delivery(
            l,
            Delivery {
                receipt: Some(approval(PR)),
                ..unpublished
            }
        ),
        Hold
    );
    assert_eq!(delivery(l, Delivery { requests: &[], ..d }), Hold);
    assert_eq!(
        delivery(
            l,
            Delivery {
                requests: &[PR, PR],
                ..d
            }
        ),
        Hold
    );
    let old = PullRequest {
        revision: Revision {
            attempt: "old",
            head: "cccccccccccccccccccccccccccccccccccccccc",
            ..REV
        },
        ..PR
    };
    assert_eq!(
        delivery(
            l,
            Delivery {
                requests: &[old],
                receipt: None,
                ..d
            }
        ),
        Update(3)
    );
    assert_eq!(
        delivery(
            l,
            Delivery {
                guide_open: false,
                receipt: None,
                ..d
            }
        ),
        OpenPrivateGuide(d.guide.unwrap())
    );
    assert_eq!(
        delivery(
            l,
            Delivery {
                receipt: Some(Receipt {
                    decision: Decision::Changes,
                    ..approval(PR)
                }),
                ..d
            }
        ),
        FixPrivately
    );
    assert_eq!(delivery(l, d), Advance(Stage::Merge));
}
#[test]
fn exact_merge_only() {
    use Action::*;
    let d = passing();
    let l = live(Stage::Merge);
    assert_eq!(delivery(l, d), MergeGuarded(PR));
    for stage in [Stage::PrReview, Stage::Merge] {
        let event = live(stage);
        for stale in [
            PullRequest {
                review_revision: "new",
                ..PR
            },
            PullRequest { number: 4, ..PR },
            PullRequest {
                revision: Revision { base: "new", ..REV },
                ..PR
            },
            PullRequest {
                revision: Revision { head: "new", ..REV },
                ..PR
            },
        ] {
            assert_eq!(
                delivery(
                    event,
                    Delivery {
                        receipt: Some(approval(stale)),
                        ..d
                    }
                ),
                Hold
            );
        }
        for receipt in [
            None,
            Some(Receipt {
                revoked: true,
                ..approval(PR)
            }),
            Some(Receipt {
                decision: Decision::Comment,
                ..approval(PR)
            }),
        ] {
            assert_eq!(delivery(event, Delivery { receipt, ..d }), Hold);
        }
        assert_eq!(
            delivery(
                Live {
                    unused: false,
                    ..event
                },
                d
            ),
            Hold
        );
        assert_eq!(
            delivery(
                event,
                Delivery {
                    tooling: false,
                    ..d
                }
            ),
            Hold
        );
    }
    for checks in [
        None,
        Some((REV, Checks::NoCi)),
        Some((REV, Checks::Failed)),
        Some((REV, Checks::Missing)),
        Some((REV, Checks::Pending)),
    ] {
        for stage in [Stage::PrReview, Stage::Merge] {
            assert_eq!(delivery(live(stage), Delivery { checks, ..d }), Hold);
        }
    }
    assert_eq!(delivery(l, Delivery { blocked: true, ..d }), Hold);
    assert_eq!(
        delivery(
            l,
            Delivery {
                serialized: false,
                ..d
            }
        ),
        Hold
    );
    let i = Integration {
        request: PR,
        guarded_head: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        merged: "dddddddddddddddddddddddddddddddddddddddd",
        verified_on_main: "dddddddddddddddddddddddddddddddddddddddd",
        dependencies_ready: true,
    };
    for integration in [
        Integration {
            dependencies_ready: false,
            ..i
        },
        Integration {
            guarded_head: "wrong",
            ..i
        },
        Integration {
            verified_on_main: "other",
            ..i
        },
    ] {
        assert_eq!(
            delivery(
                l,
                Delivery {
                    integration: Some(integration),
                    ..d
                }
            ),
            Hold
        );
    }
    assert_eq!(
        delivery(
            l,
            Delivery {
                integration: Some(i),
                ..d
            }
        ),
        Advance(Stage::Done)
    );
    assert_eq!(delivery(live(Stage::Done), d), Hold);
    assert!(matches!(
        delivery(
            live(Stage::Done),
            Delivery {
                integration: Some(i),
                ..d
            }
        ),
        Release(_)
    ));
}

#[test]
fn closing_the_guide_must_not_drop_feedback_or_reopen_a_dismissal() {
    let event = live(Stage::PrReview);
    for (decision, expected) in [
        (
            Decision::Approve,
            Action::OpenPrivateGuide(passing().guide.unwrap()),
        ),
        (Decision::Changes, Action::FixPrivately),
        (Decision::Dismiss, Action::Hold),
        (Decision::Timeout, Action::Hold),
    ] {
        let d = Delivery {
            guide_open: false,
            receipt: Some(Receipt {
                decision,
                ..approval(PR)
            }),
            ..passing()
        };
        assert_eq!(delivery(event, d), expected);
    }
}

#[test]
fn only_current_independent_findings_can_return_work() {
    let mut d = passing();
    let event = live(Stage::CodeReview);
    d.evidence.review.as_mut().unwrap().passed = false;
    assert_eq!(delivery(event, d), Action::FixPrivately);
    d.evidence.review.as_mut().unwrap().fresh = false;
    assert_eq!(delivery(event, d), Action::Hold);
}

#[test]
fn completion_requires_a_real_final_line() {
    let marker = Some("PROPOSAL_READY");
    assert!(complete_proposal(
        "# Plan\n````text\n```\n`````\nPROPOSAL_READY",
        marker
    ));
    for good in [PLAN, "# Plan\nDo the scoped work.\nPROPOSAL_READY\r\n"] {
        assert!(complete_proposal(good, marker));
    }
    for bad in [
        "PROPOSAL_READY",
        "Plan mentions PROPOSAL_READY",
        "draft\nPROPOSAL_READY\nmore",
        "draft\nPROPOSAL_READY\n\n",
        "draft\n PROPOSAL_READY",
        "example\n```\nPROPOSAL_READY",
        "# Plan\n````text\n```\nPROPOSAL_READY",
        "# Plan\n~~~\n    ~~~\nPROPOSAL_READY",
        "<proposed_plan>\npartial\nPROPOSAL_READY",
        "<proposed_plan>\n</proposed_plan>",
        "example\n<proposed_plan>\ntext\n</proposed_plan>",
        "<proposed_plan>\ntext\n</proposed_plan>\ncomment",
    ] {
        assert!(!complete_proposal(bad, marker));
    }
    assert!(!complete_proposal("draft\nPROPOSAL_READY", None));
}

#[test]
fn required_results_and_review_findings_are_bound_to_this_revision() {
    use Action::Hold;
    let testing = live(Stage::Testing);
    let d = passing();
    let t = d.evidence.tests.unwrap();
    for invalid in [
        Tests { clean: false, ..t },
        Tests {
            prerequisites_verified: false,
            ..t
        },
        Tests {
            results: &[],
            evidence: "passed",
            ..t
        },
        Tests {
            revision: Revision {
                base: "changed",
                ..REV
            },
            ..t
        },
        Tests {
            revision: Revision {
                head: "changed",
                ..REV
            },
            ..t
        },
        Tests {
            exclusions: &[("optional", "")],
            ..t
        },
        Tests {
            exclusions: &[("security", "unavailable")],
            ..t
        },
    ] {
        let mut bad = d;
        bad.evidence.tests = Some(invalid);
        assert_eq!(delivery(testing, bad), Hold);
    }
    for record in [
        ResultRecord {
            outcome: Checks::Missing,
            ..RESULTS[4]
        },
        ResultRecord {
            outcome: Checks::Failed,
            ..RESULTS[4]
        },
        ResultRecord {
            skipped: 1,
            ..RESULTS[4]
        },
        ResultRecord {
            count: None,
            ..RESULTS[4]
        },
        ResultRecord {
            count: Some(0),
            ..RESULTS[4]
        },
        RESULTS[3],
    ] {
        let mut results = RESULTS;
        results[4] = record;
        let mut bad = d;
        bad.evidence.tests.as_mut().unwrap().results = &results;
        assert_eq!(delivery(testing, bad), Hold);
    }
    let finding = d.evidence.review.unwrap().deferred[0];
    for invalid in [
        Deferred {
            owner_card: 0,
            ..finding
        },
        Deferred {
            explicitly_deferred: false,
            ..finding
        },
        Deferred {
            affects_current_gate: true,
            ..finding
        },
    ] {
        let findings = [invalid];
        let mut bad = d;
        bad.evidence.review.as_mut().unwrap().deferred = &findings;
        assert_eq!(delivery(live(Stage::CodeReview), bad), Hold);
    }
    let mut bad = d;
    bad.evidence.review.as_mut().unwrap().unresolved = true;
    assert_eq!(delivery(live(Stage::CodeReview), bad), Hold);
}

#[test]
fn one_private_link_per_revision_then_one_pr_through_rework() {
    use PlanAction::*;
    let event = live(Stage::Planning);
    let mut card = None;
    let mut previous = None;
    for (revision, text, url) in [
        ("first", PLAN, "http://localhost:4321/one"),
        (
            "second",
            "# Revision two\nREADY",
            "http://localhost:4321/two",
        ),
        (
            "approved",
            "# Final proposal\nREADY",
            "http://localhost:4321/three",
        ),
    ] {
        let q = Proposal {
            revision,
            ..REV.proposal
        };
        let mut p = Planning {
            proposal: q,
            readonly: true,
            actual_plan_mode: false,
            suspended: false,
            retry: false,
            latest: Some(Draft { scope: q, text }),
            turn_text: Some(text),
            markdown_end: Some("READY"),
            connection: Connection::Verified { board: q.board },
            uncertain_write: false,
            tooling: false,
            link: card.take(),
            receipt: None,
        };
        assert_eq!(planning(event, p), RetryInteractivePlanKeepingDraft);
        p.actual_plan_mode = true;
        assert_eq!(planning(event, p), RetryLocalTool);
        p.tooling = true;
        assert_eq!(planning(event, p), OpenPrivate(q));
        let mut link = Link {
            proposal: q,
            url,
            reachable: true,
            clickable_on_card: false,
            browser_opened: false,
        };
        p.link = Some(link);
        assert_eq!(planning(event, p), RetryCardLink);
        link.clickable_on_card = true;
        card = Some(link);
        p.link = card;
        let retry = Planning {
            turn_text: None,
            retry: true,
            ..p
        };
        assert_eq!(
            planning(
                event,
                Planning {
                    suspended: true,
                    ..retry
                }
            ),
            RecoverDraft
        );
        assert_eq!(
            planning(
                event,
                Planning {
                    connection: Connection::Stale,
                    ..retry
                }
            ),
            ReconcileReview
        );
        for _ in 0..2 {
            assert_eq!(
                planning(event, retry),
                AwaitOwner {
                    url,
                    retry_browser: true
                }
            );
        }
        if let Some(old) = previous {
            assert_eq!(
                planning(
                    event,
                    Planning {
                        receipt: Some(approval(old)),
                        ..p
                    }
                ),
                Hold
            );
        }
        if q == REV.proposal {
            p.receipt = Some(approval(q));
            assert_eq!(planning(event, p), ExecuteOnce(q));
            assert_eq!(
                planning(
                    Live {
                        unused: false,
                        ..event
                    },
                    p
                ),
                Hold
            );
        } else {
            p.receipt = Some(Receipt {
                decision: Decision::Changes,
                ..approval(q)
            });
            assert_eq!(planning(event, p), RevisePrivately(q));
            assert_eq!(card.take().unwrap().proposal, q);
            previous = Some(q);
        }
    }

    use Action::{
        Advance, CreateOne, FixPrivately, MergeGuarded, OpenPrivateGuide, Release, Update,
    };
    let mut requests = vec![];
    let mut prior = None;
    for (attempt, head) in [
        ("first", "cccccccccccccccccccccccccccccccccccccccc"),
        (REV.attempt, REV.head),
    ] {
        let mut d = passing();
        let rev = Revision {
            attempt,
            head,
            ..REV
        };
        d.evidence.current = rev;
        d.evidence.work.revision = rev;
        d.checks = Some((rev, Checks::Passed));
        d.receipt = None;
        d.previous = prior.map(|p: PullRequest| p.number);
        d.requests = &requests;
        d.guide_open = false;
        let review = live(Stage::PrReview);
        assert_eq!(
            delivery(live(Stage::Executing), d),
            Advance(Stage::CodeReview)
        );
        if let Some(old) = prior {
            d.evidence.review.as_mut().unwrap().revision = old.revision;
            d.evidence.tests.as_mut().unwrap().revision = old.revision;
            assert_eq!(delivery(live(Stage::CodeReview), d), Action::Hold);
        }
        d.evidence.review.as_mut().unwrap().revision = rev;
        assert_eq!(
            delivery(live(Stage::CodeReview), d),
            Advance(Stage::Testing)
        );
        if prior.is_some() {
            assert_eq!(delivery(live(Stage::Testing), d), Action::Hold);
        }
        d.evidence.tests.as_mut().unwrap().revision = rev;
        assert_eq!(delivery(live(Stage::Testing), d), Advance(Stage::PrReview));
        let request = PullRequest {
            revision: rev,
            review_revision: attempt,
            ..PR
        };
        let mut next = requests.clone();
        match delivery(review, d) {
            CreateOne => next.push(request),
            Update(n) if n == PR.number => next[0] = request,
            other => panic!("unexpected request action {other:?}"),
        }
        assert_eq!(next.len(), 1);
        d.requests = &next;
        let guide = Guide {
            request,
            ..d.guide.unwrap()
        };
        d.guide = Some(guide);
        assert_eq!(delivery(review, d), OpenPrivateGuide(guide));
        d.guide_open = true;
        if let Some(old) = prior {
            d.receipt = Some(approval(old));
            assert_eq!(delivery(review, d), Action::Hold);
            d.receipt = Some(approval(request));
            assert_eq!(delivery(review, d), Advance(Stage::Merge));
            assert_eq!(delivery(live(Stage::Merge), d), MergeGuarded(request));
            d.integration = Some(Integration {
                request,
                guarded_head: head,
                merged: head,
                verified_on_main: head,
                dependencies_ready: true,
            });
            assert_eq!(delivery(live(Stage::Merge), d), Advance(Stage::Done));
            assert!(matches!(delivery(live(Stage::Done), d), Release(_)));
        } else {
            d.receipt = Some(Receipt {
                decision: Decision::Changes,
                ..approval(request)
            });
            assert_eq!(delivery(review, d), FixPrivately);
        }
        prior = Some(request);
        requests = next;
    }
}
