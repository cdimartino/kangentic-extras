use super::*;
use crate::policy::full_sha;
use Priority::*;

const REVIEW: &str =
    "Check current proposal, revision, owner access and link before considering a retry";
const VERIFY: &str = "Compare required checks and integration receipts with the current revision";
const CHECK: &str = "Confirm current evidence and prerequisite status with the responsible owner";
impl Report {
    pub(super) fn gap(&mut self, key: &str, reason: &'static str, age: &'static str) {
        self.partial = true;
        self.issue(
            vec![key.into()],
            P2,
            reason,
            age,
            "Delivery status remains uncertain",
            CHECK,
        )
    }
    fn issue(
        &mut self,
        cards: Vec<String>,
        priority: Priority,
        evidence: &'static str,
        freshness: &'static str,
        impact: &'static str,
        instruction: &'static str,
    ) {
        let uncertain = freshness != "fresh" || priority >= P2;

        self.findings.push(Finding {
            priority,
            cards,
            evidence,
            freshness,
            confidence: if uncertain { "limited" } else { "high" },
            cause: if uncertain {
                "hypothesis"
            } else {
                "confirmed observation"
            },
            impact,
            action: Action {
                id: String::new(),
                instruction,
                owner: "delivery owner",
                dependencies: vec![],
                expected: match instruction {
                    REVIEW => "Current review accessible",
                    VERIFY => "Required receipts match HEAD",
                    _ => "Constraint resolved or documented",
                },
                verification: "Re-read independent evidence and reassess the whole scope",
                rollback: "Read-only check, no rollback needed",
                authorization: "Advisory only. Any change requires separate approval.",
            },
        })
    }
    pub(super) fn diagnose(&mut self, board: &str, k: &str, n: &Node) -> &'static str {
        let f = &n.facts;
        if n.freshness != "fresh" {
            self.gap(k, "current evidence unavailable", n.freshness);
            if matches!(n.stage, "Planning" | "PR Review") {
                self.issue(
                    vec![k.into()],
                    P2,
                    "review availability unknown",
                    n.freshness,
                    "Owner access uncertain",
                    REVIEW,
                )
            }
            return "unknown";
        }
        let start = self.findings.len();
        if n.stage == "Other" {
            self.gap(k, "unknown column", "unknown")
        }
        let add = |r: &mut Self, p, reason, impact, fix| {
            r.issue(vec![k.into()], p, reason, "fresh", impact, fix)
        };
        for blocker in &f.blockers {
            use DeliveryBlocker::*;
            let reason = match blocker {
                MissingPrerequisite => "missing prerequisite",
                SkippedComparison => "skipped differential test",
                DirtyWorktree => "dirty worktree",
                MissingResults => "missing recorded results",
                IncompleteReviewedSha => "incomplete reviewed SHA",
                BaseDrift => "base drift",
                MissingTool => "missing review tooling",
                StartupFailed => "review startup failed",
                NoCi => "no CI configured",
                FailedCi => "CI failed",
                PendingCi => "CI pending",
                StaleDecision => "stale approval",
                ScopeConflict => "scope conflict",
            };
            add(
                self,
                P1,
                reason,
                "Advancement blocked",
                match blocker {
                    MissingTool | StartupFailed | StaleDecision => REVIEW,
                    ScopeConflict => CHECK,
                    _ => VERIFY,
                },
            );
        }
        if f.harm {
            add(
                self,
                P0,
                "immediate harm",
                "Ongoing damage",
                "Verify impact and seek immediate owner intervention",
            )
        }
        if f.scope_question {
            let owner = f
                .deferred_to
                .filter(|&id| id > 0)
                .map(|id| format!("{board}#{id}"));
            if let Some(owner) = owner.filter(|id| id != k) {
                self.deferrals.insert(k.into(), owner);
            } else {
                add(
                    self,
                    P2,
                    "unresolved scope",
                    "Delivery boundary unclear",
                    "Confirm assignment before expanding scope",
                );
                self.decisions.push(k.into());
            }
        }
        if matches!(n.stage, "Testing" | "PR Review" | "Merge" | "Done") {
            if f.tests_passed != Some(true) {
                add(
                    self,
                    if f.tests_passed == Some(false) {
                        P1
                    } else {
                        P2
                    },
                    if f.tests_passed.is_none() {
                        "missing required tests"
                    } else {
                        "checks failed"
                    },
                    "Verification incomplete",
                    VERIFY,
                );
                self.partial |= f.tests_passed.is_none()
            }
            match (&f.head, &f.reviewed) {
                (Some(h), Some(v)) if !h.trim().is_empty() && !v.trim().is_empty() => {
                    if h != v {
                        add(
                            self,
                            P1,
                            "reviewed SHA drift",
                            "Prior review no longer applies",
                            VERIFY,
                        )
                    } else if !full_sha(h)
                        && !f.blockers.contains(&DeliveryBlocker::IncompleteReviewedSha)
                    {
                        add(
                            self,
                            P1,
                            "incomplete reviewed SHA",
                            "Review cannot be validated",
                            VERIFY,
                        );
                        self.partial = true;
                    }
                }
                _ => {
                    add(
                        self,
                        P2,
                        "missing revision",
                        "Review cannot be validated",
                        VERIFY,
                    );
                    self.partial = true
                }
            }
        }
        if n.stage == "Done" && f.integrated != Some(true) {
            add(
                self,
                P2,
                "main verification missing",
                "Dependents may start prematurely",
                VERIFY,
            );
            self.partial = true
        }
        if n.stage == "PR Review" {
            for (flag, label, unknown) in [
                (f.pr, "missing PR", "PR unknown"),
                (f.guide, "missing guided review", "guided review unknown"),
            ] {
                if flag != Some(true) {
                    add(
                        self,
                        if flag.is_none() { P2 } else { P1 },
                        if flag.is_none() { unknown } else { label },
                        "Approval cannot be established",
                        REVIEW,
                    );
                    self.partial |= flag.is_none()
                }
            }
        }
        if matches!(n.stage, "Planning" | "PR Review") {
            use Review::*;
            match f.review {
                Some(Verified) => {}
                problem => {
                    let label = match problem {
                        Some(Refused) => "connection refused",
                        Some(AttachmentFailed) => "attachment failed",
                        Some(Suspended) => "session suspended",
                        Some(Stale) => "stale review",
                        Some(NoTurnText) => "retry skipped without turn text",
                        _ => "review availability unknown",
                    };
                    let unknown = matches!(problem, None | Some(NoTurnText));
                    self.partial |= unknown;
                    add(
                        self,
                        if unknown { P2 } else { P1 },
                        label,
                        "Owner may lack access",
                        REVIEW,
                    )
                }
            }
        }
        if f.hold {
            return "hold";
        }
        if f.failures >= 2 {
            add(
                self,
                P1,
                "repeated failures",
                "Work may be stuck in a loop",
                CHECK,
            )
        }
        if f.stalled {
            add(
                self,
                P1,
                "stalled handoff",
                "Downstream work blocked",
                CHECK,
            )
        }
        if n.stage == "Testing"
            && self.findings.len() == start
            && f.owner_wait
            && f.tests_passed == Some(true)
        {
            add(
                self,
                P2,
                "obsolete Testing wait",
                "Passing work delayed",
                "Check automatic Testing transition and current checks",
            )
        }
        if self.findings.len() != start {
            "attention"
        } else if matches!(n.stage, "Planning" | "PR Review") {
            "expected owner wait"
        } else if f.scope_question {
            "deferred"
        } else if n.stage == "Done" {
            "complete"
        } else {
            "active"
        }
    }
}

impl Node {
    fn verified_done(&self) -> bool {
        let f = &self.facts;
        self.stage == "Done"
            && self.freshness == "fresh"
            && f.blockers.is_empty()
            && f.integrated == Some(true)
            && f.tests_passed == Some(true)
            && f.head.as_deref().is_some_and(full_sha)
            && f.head == f.reviewed
    }
}

impl Report {
    pub(super) fn graph(
        &mut self,
        nodes: &BTreeMap<String, Node>,
        aliases: &BTreeMap<String, String>,
    ) {
        let mut groups = BTreeMap::new();

        let mut invalid = BTreeSet::new();
        let mut ready = BTreeSet::new();
        for (k, n) in nodes {
            if n.stage == "Done" {
                continue;
            }
            let mut deps = BTreeSet::new();
            let mut missing = false;
            for t in &n.facts.dependencies {
                let Some(board) = aliases.get(&t.board) else {
                    missing = true;
                    continue;
                };
                let target = format!("{board}#{}", t.card);
                match nodes.get(&target) {
                    Some(d) if d.verified_done() => continue,
                    None => missing = true,
                    _ => (),
                }
                deps.insert(target);
            }
            if missing {
                invalid.insert(k.clone());
                invalid.extend(deps.iter().filter(|d| !nodes.contains_key(*d)).cloned());
                self.gap(k, "unavailable prerequisite", "unknown");
            }
            if !deps.is_empty() {
                self.prerequisites.insert(k.clone(), deps);
                if !n.facts.hold {
                    self.issue(
                        vec![k.clone()],
                        P3,
                        "waiting on prerequisites",
                        "fresh",
                        "Dependent delivery must wait",
                        "Check dependency sequence and integration evidence",
                    )
                }
            } else if !missing
                && n.freshness == "fresh"
                && !n.facts.hold
                && matches!(n.stage, "To Do" | "Executing")
            {
                ready.insert(k.clone());
            }
            if !n.facts.hold {
                for (kind, value) in [
                    ("shared resource", &n.facts.resource),
                    ("conflicting work", &n.facts.change),
                ] {
                    if let Some(v) = value
                        && !v.is_empty()
                    {
                        groups
                            .entry((kind, v))
                            .or_insert_with(Vec::new)
                            .push(k.clone())
                    }
                }
            }
        }
        for ((label, _), cards) in groups {
            if cards.len() > 1 {
                self.issue(
                    cards,
                    P2,
                    label,
                    "fresh",
                    "Concurrent changes may collide",
                    "Compare ownership and sequence overlapping work",
                )
            }
        }
        for f in &mut self.findings {
            for k in &f.cards {
                ready.remove(k);
            }
        }
        self.parallel_candidates = ready.into_iter().collect();
        self.trace_paths(invalid);
    }

    fn trace_paths(&mut self, mut invalid: BTreeSet<String>) {
        // Iterative depth-first traversal. Keep the active path separate from finished nodes.
        let mut lengths = BTreeMap::<String, (usize, Option<String>)>::new();
        let mut path = Vec::new();
        let mut active = BTreeMap::new();
        for root in self.prerequisites.keys().cloned().collect::<Vec<_>>() {
            let mut stack = vec![(root, false)];
            while let Some((key, exit)) = stack.pop() {
                if exit {
                    path.pop();
                    active.remove(&key);
                    let mut best = (1, None);
                    for dep in self.prerequisites.get(&key).into_iter().flatten() {
                        if let Some((len, _)) = lengths.get(dep)
                            && *len >= best.0
                        {
                            best = (*len + 1, Some(dep.clone()))
                        }
                    }
                    if self
                        .prerequisites
                        .get(&key)
                        .is_some_and(|deps| deps.iter().any(|d| invalid.contains(d)))
                    {
                        invalid.insert(key.clone());
                    }
                    lengths.insert(key, best);
                    continue;
                }
                if let Some(&index) = active.get(&key) {
                    let mut cycle: Vec<String> = path[index..].to_vec();
                    cycle.sort();
                    invalid.extend(cycle.iter().cloned());
                    if !self
                        .findings
                        .iter()
                        .any(|f| f.cards == cycle && f.evidence == "dependency cycle")
                    {
                        self.issue(
                            cycle,
                            P1,
                            "dependency cycle",
                            "fresh",
                            "No valid dependency order",
                            "Confirm and resolve the circular prerequisite with owners",
                        )
                    }
                    continue;
                }
                if lengths.contains_key(&key) {
                    continue;
                }
                active.insert(key.clone(), path.len());
                path.push(key.clone());
                stack.push((key.clone(), true));
                for d in self.prerequisites.get(&key).into_iter().flatten() {
                    stack.push((d.clone(), false))
                }
            }
        }
        let mut next = lengths
            .iter()
            .filter(|(k, _)| !invalid.contains(*k))
            .max_by_key(|(_, v)| v.0)
            .map(|(k, _)| k.clone());
        while let Some(key) = next {
            next = lengths[&key].1.clone();
            self.critical_path.push(key)
        }
        self.critical_path.reverse();
    }
}
