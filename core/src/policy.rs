//! Pure decisions over fresh, authenticated evidence supplied by a trusted adapter.
//! No receipt is created, persisted, consumed or transported by this module.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    Planning,
    Executing,
    CodeReview,
    Testing,
    PrReview,
    Merge,
    Done,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Native,
    Plannotator,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    Approve,
    Changes,
    Comment,
    Dismiss,
    Cancel,
    Timeout,
    Error,
}
#[derive(Clone, Copy)]
pub struct Receipt<T> {
    pub scope: T,
    pub mode: Mode,
    pub decision: Decision,
    pub expires: u64,
    pub revoked: bool,
}
#[derive(Clone, Copy)]
pub struct Live {
    pub stage: Stage,
    pub fresh: bool,
    /// True only for an unused transition key at this stage and revision.
    pub unused: bool,
    pub now: u64,
    pub mode: Mode,
}
impl Live {
    fn at(self, stage: Stage) -> bool {
        self.fresh && self.unused && self.stage == stage
    }
    fn decision<T: PartialEq>(self, scope: T, r: Option<Receipt<T>>) -> Option<Decision> {
        r.filter(|r| !r.revoked && r.expires > self.now && r.scope == scope && r.mode == self.mode)
            .map(|r| r.decision)
    }
}
fn valid(parts: &[&str]) -> bool {
    parts
        .iter()
        .all(|s| !s.trim().is_empty() && s.trim() == *s && !s.contains(char::is_control))
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Proposal<'a> {
    pub board: &'a str,
    pub task: &'a str,
    pub visit: &'a str,
    pub session: &'a str,
    pub revision: &'a str,
}
#[derive(Clone, Copy)]
pub struct Link<'a> {
    pub proposal: Proposal<'a>,
    pub url: &'a str,
    pub reachable: bool,
    pub clickable_on_card: bool,
    pub browser_opened: bool,
}
impl Link<'_> {
    fn local(self) -> bool {
        self.url
            .strip_prefix("http://localhost:")
            .and_then(|s| s.split_once('/'))
            .is_some_and(|(port, path)| {
                port.parse::<u16>().is_ok_and(|n| n > 0)
                    && !path.is_empty()
                    && path
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"/-_.".contains(&b))
            })
    }
}
/// Authenticated latest draft for this visit, never an arbitrary transcript match.
#[derive(Clone, Copy)]
pub struct Draft<'a> {
    pub scope: Proposal<'a>,
    pub text: &'a str,
}

pub fn complete_proposal(text: &str, markdown_end: Option<&str>) -> bool {
    let mut lines = text.lines();
    let Some(last) = lines.next_back() else {
        return false;
    };
    let native = last == "</proposed_plan>";
    if native {
        if lines.next() != Some("<proposed_plan>") {
            return false;
        }
    } else if markdown_end != Some(last) || !valid(&[last]) {
        return false;
    }
    let mut content = false;
    let mut fence = None;
    for line in lines {
        if line.contains("<proposed_plan>") || line.contains("</proposed_plan>") || line == last {
            return false;
        }
        let trimmed = line.trim_start_matches(' ');
        let fence_position = line.len() - trimmed.len() <= 3;
        if let Some((marker, width)) = fence {
            let tail = trimmed.trim_start_matches(marker);
            if fence_position
                && trimmed.len() - tail.len() >= width
                && tail.trim_matches([' ', '\t']).is_empty()
            {
                fence = None;
            }
        } else if fence_position
            && let Some(marker @ ('`' | '~')) = trimmed.chars().next()
            && let width = trimmed.len() - trimmed.trim_start_matches(marker).len()
            && width >= 3
        {
            fence = Some((marker, width));
        } else if !trimmed.trim().is_empty() {
            content = true;
        }
    }
    content && fence.is_none()
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Connection<'a> {
    Verified { board: &'a str },
    ReadFailed { retries: u8 },
    Stale,
}
#[derive(Clone, Copy)]
pub struct Planning<'a> {
    pub proposal: Proposal<'a>,
    pub readonly: bool,
    pub actual_plan_mode: bool,
    pub suspended: bool,
    pub retry: bool,
    pub latest: Option<Draft<'a>>,
    pub turn_text: Option<&'a str>,
    /// Exact completion line from trusted workflow configuration.
    pub markdown_end: Option<&'a str>,
    pub connection: Connection<'a>,
    pub uncertain_write: bool,
    pub tooling: bool,
    /// None means a safe read confirmed there is no current review.
    pub link: Option<Link<'a>>,
    pub receipt: Option<Receipt<Proposal<'a>>>,
}
#[derive(Debug, PartialEq, Eq)]
pub enum PlanAction<'a> {
    Hold,
    RecoverDraft,
    RetryInteractivePlanKeepingDraft,
    RetryRead,
    ReconcileReview,
    RetryLocalTool,
    OpenPrivate(Proposal<'a>),
    RetryCardLink,
    AwaitOwner { url: &'a str, retry_browser: bool },
    RevisePrivately(Proposal<'a>),
    ExecuteOnce(Proposal<'a>),
}
impl PlanAction<'_> {
    pub fn retry_instructions(&self) -> Option<&'static str> {
        match self {
            Self::RecoverDraft => Some(
                "Preserve the draft. Resume the same read-only Planning visit and verify the latest complete proposal, session and revision. Never regenerate or advance on retry.",
            ),
            Self::RetryInteractivePlanKeepingDraft => Some(
                "Keep the draft and read-only session. Verify interactive /plan mode before retrying.",
            ),
            Self::RetryRead => Some("Retry only the project connection read, at most twice."),
            Self::ReconcileReview => Some(
                "Keep the draft. Reconnect to this project and inspect the existing review and card attachment. Resolve stale links or uncertain writes before continuing. Do not repeat writes.",
            ),
            Self::RetryLocalTool => Some(
                "Restore local Plannotator and check for an existing private review before opening one.",
            ),
            Self::RetryCardLink => Some(
                "Preserve the draft. Verify attachment on this card. If it failed, reconcile privately before any new write.",
            ),
            Self::AwaitOwner {
                retry_browser: true,
                ..
            } => Some("Open the verified private card link or retry the browser."),
            _ => None,
        }
    }
}

pub fn planning<'a>(live: Live, p: Planning<'a>) -> PlanAction<'a> {
    use PlanAction::*;
    let q = p.proposal;
    if !live.at(Stage::Planning)
        || !p.readonly
        || !valid(&[q.board, q.task, q.visit, q.session, q.revision])
    {
        return Hold;
    }
    if p.suspended {
        return RecoverDraft;
    }
    if !p.actual_plan_mode {
        return RetryInteractivePlanKeepingDraft;
    }
    let Some(draft) = p.latest else {
        return RecoverDraft;
    };
    if draft.scope != q
        || !complete_proposal(draft.text, p.markdown_end)
        || p.turn_text.is_some_and(|text| text != draft.text)
        || (!p.retry && p.turn_text.is_none() && p.receipt.is_none())
    {
        return RecoverDraft;
    }
    let decision = live.decision(q, p.receipt);
    if p.receipt.is_some() && !matches!(decision, Some(Decision::Approve | Decision::Changes)) {
        return Hold;
    }
    if live.mode == Mode::Plannotator {
        if p.uncertain_write {
            return ReconcileReview;
        }
        match p.connection {
            Connection::Verified { board } if board == q.board => (),
            Connection::ReadFailed { retries: 0..=1 } => return RetryRead,
            _ => return ReconcileReview,
        }
    }
    // A private decision can outlive the browser, but never its project binding.
    if decision == Some(Decision::Changes) {
        return if p.retry { Hold } else { RevisePrivately(q) };
    }
    let mut ready = Hold;
    if live.mode == Mode::Plannotator {
        if !p.tooling {
            return RetryLocalTool;
        }
        let Some(link) = p.link else {
            return if p.receipt.is_none() {
                OpenPrivate(q)
            } else {
                ReconcileReview
            };
        };
        if link.proposal != q || !link.local() || !link.reachable {
            return ReconcileReview;
        }
        if !link.clickable_on_card {
            return RetryCardLink;
        }
        ready = AwaitOwner {
            url: link.url,
            retry_browser: !link.browser_opened,
        };
    }
    if !p.retry && decision == Some(Decision::Approve) {
        ExecuteOnce(q)
    } else {
        ready
    }
}

/// A portable destination is a named account, owner/repository and short task branch.
pub(crate) fn destination(account: &str, repo: &str, branch: &str) -> bool {
    let component = |s: &str| {
        !s.is_empty()
            && !s.starts_with(['.', '-'])
            && !s.ends_with('.')
            && !s.ends_with(".lock")
            && !s.contains("..")
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
    };
    component(account)
        && repo
            .split_once('/')
            .is_some_and(|(owner, name)| component(owner) && component(name))
        && branch != "main"
        && branch != "HEAD"
        && !branch.starts_with("refs/")
        && branch.split('/').all(component)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Revision<'a> {
    pub board: &'a str,
    pub task: &'a str,
    pub account: &'a str,
    pub repository: &'a str,
    pub branch: &'a str,
    pub head: &'a str,
    pub base: &'a str,
    pub attempt: &'a str,
    pub proposal: Proposal<'a>,
}
pub(crate) fn full_sha(sha: &str) -> bool {
    matches!(sha.len(), 40 | 64)
        && sha
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        && sha.bytes().any(|b| b != b'0')
}

impl Revision<'_> {
    fn valid(self) -> bool {
        valid(&[
            self.board,
            self.task,
            self.account,
            self.repository,
            self.branch,
            self.head,
            self.base,
            self.attempt,
            self.proposal.visit,
            self.proposal.session,
            self.proposal.revision,
        ]) && self.proposal.board == self.board
            && self.proposal.task == self.task
            && destination(self.account, self.repository, self.branch)
            && self.head != self.base
            && self.head.len() == self.base.len()
            && full_sha(self.head)
            && full_sha(self.base)
    }
}
#[derive(Clone, Copy)]
pub struct Work<'a> {
    pub revision: Revision<'a>,
    /// Consumed approval returned by the Planning transition.
    pub approved_plan: Option<Proposal<'a>>,
    pub implemented: bool,
    pub self_reviewed: bool,
    pub tested: bool,
    pub committed: bool,
}
#[derive(Clone, Copy)]
pub struct Review<'a> {
    pub revision: Revision<'a>,
    pub independent: bool,
    pub isolated: bool,
    pub fresh: bool,
    pub full_branch: bool,
    pub reconciled_plan_and_criteria: bool,
    pub dependencies_checked: bool,
    pub deferred: &'a [Deferred<'a>],
    pub unresolved: bool,
    pub risks: &'a str,
    pub passed: bool,
}
#[derive(Clone, Copy)]
pub struct Deferred<'a> {
    pub finding: &'a str,
    pub owner_card: u64,
    pub explicitly_deferred: bool,
    pub affects_current_gate: bool,
}

#[derive(Clone, Copy)]
pub struct RequiredCheck<'a> {
    pub command: &'a str,
    pub reports_count: bool,
}
#[derive(Clone, Copy)]
pub struct ResultRecord<'a> {
    pub command: &'a str,
    pub outcome: Checks,
    pub count: Option<u64>,
    pub skipped: u64,
}
#[derive(Clone, Copy)]
pub struct Tests<'a> {
    pub revision: Revision<'a>,
    pub clean: bool,
    pub prerequisites_verified: bool,
    pub results: &'a [ResultRecord<'a>],
    pub exclusions: &'a [(&'a str, &'a str)],
    pub evidence: &'a str,
    pub risks: &'a str,
}
#[derive(Clone, Copy)]
pub struct Evidence<'a> {
    pub current: Revision<'a>,
    /// Independently resolved from the current project's required checks.
    pub required: &'a [RequiredCheck<'a>],
    pub work: Work<'a>,
    pub review: Option<Review<'a>>,
    pub tests: Option<Tests<'a>>,
}
impl Evidence<'_> {
    fn implemented(self) -> bool {
        let w = self.work;
        self.current.valid()
            && w.revision == self.current
            && w.approved_plan == Some(self.current.proposal)
            && w.implemented
            && w.self_reviewed
            && w.tested
            && w.committed
    }
    fn review_result(self, passed: bool) -> bool {
        self.implemented()
            && self.review.is_some_and(|r| {
                r.revision == self.current
                    && r.independent
                    && r.isolated
                    && r.fresh
                    && r.full_branch
                    && r.reconciled_plan_and_criteria
                    && r.dependencies_checked
                    && valid(&[r.risks])
                    && (!passed
                        || (!r.unresolved
                            && r.deferred.iter().all(|f| {
                                f.owner_card > 0
                                    && valid(&[f.finding])
                                    && f.explicitly_deferred
                                    && !f.affects_current_gate
                            })))
                    && r.passed == passed
            })
    }
    fn tested(self) -> bool {
        self.review_result(true)
            && self.tests.is_some_and(|t| {
                t.revision == self.current
                    && t.clean
                    && t.prerequisites_verified
                    && !self.required.is_empty()
                    && self.required.len() == t.results.len()
                    && self.required.iter().enumerate().all(|(i, check)| {
                        valid(&[check.command])
                            && !self.required[..i]
                                .iter()
                                .any(|prev| prev.command == check.command)
                            && t.results.iter().any(|r| {
                                r.command == check.command
                                    && (!check.reports_count || r.count.is_some())
                                    && r.outcome == Checks::Passed
                                    && r.skipped == 0
                                    && r.count != Some(0)
                            })
                    })
                    && t.exclusions.iter().all(|&(name, why)| {
                        valid(&[name, why])
                            && !self.required.iter().any(|check| check.command == name)
                    })
                    && valid(&[t.evidence, t.risks])
            })
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PullRequest<'a> {
    pub revision: Revision<'a>,
    pub number: u64,
    pub link: &'a str,
    pub review_revision: &'a str,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Guide<'a> {
    pub request: PullRequest<'a>,
    pub reading_order: &'a str,
    pub file_explanations: &'a str,
    pub risks: &'a str,
    pub tests: &'a str,
    pub rollback: &'a str,
    /// Private guided review must explicitly offer approval and requested changes.
    pub explicit_decision: bool,
    pub pr_link: &'a str,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Checks {
    /// Verified absence of remote CI. Still requires local results and holds for policy.
    NoCi,
    Missing,
    Pending,
    Failed,
    Passed,
}
#[derive(Clone, Copy)]
pub struct Integration<'a> {
    pub request: PullRequest<'a>,
    pub guarded_head: &'a str,
    pub merged: &'a str,
    pub verified_on_main: &'a str,
    pub dependencies_ready: bool,
}
#[derive(Clone, Copy)]
pub struct Delivery<'a> {
    pub evidence: Evidence<'a>,
    pub requests: &'a [PullRequest<'a>],
    /// Recorded PR number survives revisions.
    pub previous: Option<u64>,
    pub destination_verified: bool,
    pub guide: Option<Guide<'a>>,
    pub tooling: bool,
    pub guide_open: bool,
    pub receipt: Option<Receipt<PullRequest<'a>>>,
    pub checks: Option<(Revision<'a>, Checks)>,
    pub serialized: bool,
    pub blocked: bool,
    pub integration: Option<Integration<'a>>,
}
#[derive(Debug, PartialEq, Eq)]
pub enum Action<'a> {
    Hold,
    Advance(Stage),
    FixPrivately,
    CreateOne,
    Update(u64),
    OpenPrivateGuide(Guide<'a>),
    MergeGuarded(PullRequest<'a>),
    Release(IntegrationRecord<'a>),
}
#[derive(Debug, PartialEq, Eq)]
pub struct IntegrationRecord<'a> {
    pub request: PullRequest<'a>,
    pub merged: &'a str,
}
pub fn delivery<'a>(live: Live, d: Delivery<'a>) -> Action<'a> {
    use Action::*;
    let e = d.evidence;
    if !live.fresh || !live.unused {
        return Hold;
    }
    match live.stage {
        Stage::Executing if e.implemented() => return Advance(Stage::CodeReview),
        Stage::CodeReview if !d.blocked && e.review_result(true) => return Advance(Stage::Testing),
        Stage::CodeReview if e.review_result(false) => return FixPrivately,
        Stage::Testing if !d.blocked && e.tested() => return Advance(Stage::PrReview),
        Stage::PrReview | Stage::Merge | Stage::Done if e.tested() && d.destination_verified => (),
        _ => return Hold,
    }
    let review = live.stage == Stage::PrReview;
    if (live.mode == Mode::Plannotator && !d.tooling) || (review && d.integration.is_some()) {
        return Hold;
    }
    let pr = match d.requests {
        [] if review && !d.blocked && d.previous.is_none() && d.receipt.is_none() => {
            return CreateOne;
        }
        [pr] if pr.number > 0 && d.previous.is_none_or(|n| n == pr.number) => *pr,
        _ => return Hold,
    };
    let path = format!("{}/pull/{}", pr.revision.repository, pr.number);
    if !valid(&[pr.review_revision, pr.link])
        || !pr
            .link
            .strip_prefix("https://")
            .and_then(|s| s.split_once('/'))
            .is_some_and(|(host, tail)| {
                !host.is_empty()
                    && host
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b".-".contains(&b))
                    && tail == path
            })
    {
        return Hold;
    }
    if pr.revision != e.current {
        let old = pr.revision;
        if review
            && !d.blocked
            && d.receipt.is_none()
            && old.valid()
            && d.previous == Some(pr.number)
            && old.attempt != e.current.attempt
            && (Revision {
                head: e.current.head,
                attempt: e.current.attempt,
                ..old
            }) == e.current
        {
            return Update(pr.number);
        }
        return Hold;
    }
    if live.mode == Mode::Plannotator {
        let Some(g) = d.guide else { return Hold };
        if g.request != pr
            || !valid(&[
                g.reading_order,
                g.file_explanations,
                g.risks,
                g.tests,
                g.rollback,
                g.pr_link,
            ])
            || !g.explicit_decision
            || g.pr_link != pr.link
            || !e
                .tests
                .is_some_and(|t| t.evidence == g.tests && t.risks == g.risks)
        {
            return Hold;
        }
        // Closing the guide can coincide with delivery of private feedback.
        // Never treat a closed guide as evidence for advancing to Merge.
        if review
            && !d.guide_open
            && (d.receipt.is_none() || live.decision(pr, d.receipt) == Some(Decision::Approve))
        {
            return OpenPrivateGuide(g);
        }
    }
    match live.decision(pr, d.receipt) {
        Some(Decision::Changes) if review => return FixPrivately,
        Some(Decision::Approve) => (),
        _ => return Hold,
    }
    if d.blocked || d.checks != Some((e.current, Checks::Passed)) {
        return Hold;
    }
    if review {
        return Advance(Stage::Merge);
    }
    if !d.serialized {
        return Hold;
    }
    match d.integration {
        None if live.stage == Stage::Merge => MergeGuarded(pr),
        Some(i)
            if i.request == pr
                && i.guarded_head == e.current.head
                && i.merged.len() == e.current.head.len()
                && full_sha(i.merged)
                && i.merged != pr.revision.base
                && i.merged == i.verified_on_main
                && i.dependencies_ready =>
        {
            if live.stage == Stage::Merge {
                return Advance(Stage::Done);
            }
            Release(IntegrationRecord {
                request: pr,
                merged: i.merged,
            })
        }
        _ => Hold,
    }
}
