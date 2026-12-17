use kextra_core::policy::*;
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
        complete: true,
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
        RemoveStaleLink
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
    let revised = Planning { proposal: q2, ..p };
    assert_eq!(planning(l, revised), RemoveStaleLink);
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
    head: "head",
    base: "base",
    attempt: "one",
    proposal: Proposal {
        board: "board",
        task: "card",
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
                passed: true,
            }),
            tests: Some(Tests {
                revision: REV,
                format: true,
                clippy: true,
                locked: true,
                ruby: true,
                security: true,
                privacy: true,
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
    failed.evidence.tests.as_mut().unwrap().privacy = false;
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
            head: "prior",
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
        guarded_head: "head",
        merged: "merge",
        verified_on_main: "merge",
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
    assert!(matches!(
        delivery(
            l,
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
