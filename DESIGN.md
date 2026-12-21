# Design notes

The starting point is a repeatable change that can be reviewed before it touches a project. The best place for long-term support is inside [Kangentic](https://github.com/Kangentic/kangentic), where the app can validate and apply changes using its own configuration model.

## What belongs in a template?

A template transfers a small selection of behavior between existing columns. Each destination retains its own identity and history. Exact names are a useful default, but two columns named Review can serve different purposes. Confirm the preview. Explicit groups cover shared intent when names differ.

The current tool copies effective values from the last database snapshot. It writes only differences. Future updates to the source do not automatically change the destination. A full clone of a project folder would risk copying secrets, machine paths, hooks, and other project-specific state.

## Ideas to explore upstream

| User need | Candidate design | Question to resolve |
| --- | --- | --- |
| A prompt available everywhere | Personal prompt library with stable IDs, board exceptions, and a visible source label | When a board overrides a prompt, how should users compare revisions? |
| A familiar setup for a new project | Choose a template at creation and preview mapped columns, including missing ones | Which columns should be optional? |
| Change a stage across many boards | Assign a reusable stage tag independent of the display name and local column ID | Can one stage map to several columns on a board? |
| Reconcile drift | Compare inherited defaults, team settings, and personal overrides side by side | Should a setting be pinned or follow its template? |
| Safe bulk editing | A supported API for versioned previews, validation, per-board results, and undo | What should happen if a board changes after preview? |

A useful first experiment would be a native read-only comparison of two boards. It could highlight differences and ambiguous matches before exposing any write controls. Keep script execution, permission changes, and external actions outside ordinary template import.

## Configure Board contract

Rust CLI, future TUI and MCP callers share `preview::preview(&Store, &Request)`.
A request selects boards and one operation. `configure` and `audit` compute
the same dry run. Consumers can show the full diff or focus on violations.
Each preview reports a destination board ID, stage IDs, current and proposed
managed values, provenance, skips, risks, prerequisites and blockers. CLI JSON
wraps the ordered result in the v1 `preview` property. Treat output as private.

1. Match template fields by exact case-sensitive active work name. Read the
   source snapshot only. Copy autoSpawn, handoffContext and maxAgents. Skip
   unmatched names. Explicit missing targets, duplicates and self-copy fail.
2. Visit parents depth first in declared order, once per profile. A later
   parent wins over earlier parents. Reject missing parents, duplicate parents,
   chains deeper than 64 and cycles such as `a -> b -> a`.
3. Apply the requested profile or the board's default `profile`. A preset
   occupies the same slot. Select only one base. Unordered inputs sort by
   name or destination ID and field.
4. Compose explicitly selected layers in order. Version 1 accepts a single
   With Plannotator approvals layer. Unsupported and repeated layers fail.
5. Apply board exceptions, then check policy against both the effective and
   proposed values. Exceptions cannot waive preset requirements. Direct
   settings use a separate operation and still undergo explicit policy checks.

The effective setting comes from the local column ID override, then SQLite.
An explicit null limit means unlimited. The `present` bit distinguishes
absence from null. `source` wins over `overridden` in the order listed.
Board Health changes are keyed by `kextra-board-health` and cover only id,
name and message. Append missing entries and merge existing managed fields
in place. Keep starters, unrelated entries, ordering and unknown fields.
The legacy guard requires migrating saved prompts through Kangentic first.

## Workflow inventory and enforcement

The portable route is To Do → Planning → Executing → Code Review → Testing
→ PR Review → Merge → Done. The inventory projection includes active role
columns. Supported role tokens in route order are `todo`, `planning`,
`executing`, `code_review`, `testing`, `pr_review`, `merge` and `done`.
A role can resolve a renamed column. A unique exact name or configured alias
can fill an untagged stage. Conflicting names, roles and reused IDs fail.
These tokens describe the adapter contract. Native support needs verification.

A board's optional `inventory` supplies board_id, account, repository
(owner/project), task branch, locked status, capabilities and columns keyed
by destination ID. The target is main. Inventory data is private. A trusted
adapter must verify origin, account, branch and live state. Missing capabilities
appear individually in the preview. Use the returned prerequisites as the
adapter checklist. A locked route requires an editable copy, a fresh preview
and an owner-reviewed migration that preserves existing tasks and history.
Never reset the board or relax permissions.

Each inventory row projects agent, model, mode, permissions, next and changes
(destination IDs), wait (none, native or plannotator), entryPrompt, firstMessage,
turnEnd, recovery, revision and handoff. A missing field in a verified row
means absent. Conflicting routes and Testing waits block the preview. Patches
cover only the range from `<!-- kextra:begin -->` through `<!-- kextra:end -->`
or append a new range. Leave surrounding text and human gates intact. Unmanaged
instructions require review because the engine cannot prove compatibility.

The version 1 preset supplies stage entry instructions. Managed prompt
revision 2 renders initialization, entry, turn completion, recovery,
revision and handoff separately. The approval layer replaces the native
gate in the same range. An unrecognized range blocks the write. Use the
original receipt to restore it before applying a new composition.

### Live adapter obligations

The pure functions in `policy` accept authenticated evidence. They return
decisions for an adapter to execute. A caller must re-read the live column,
verify all bindings and atomically consume a unique transition key before
acting. Reject stale, duplicated, revoked or expired events. Never infer
enforcement from generated text or an inventory declaration.

- Deliver /plan interactively and verify actual read-only mode. Supply the
  latest authenticated draft for the active board, task, visit, session and
  revision. Bind the revision to the exact text and invalidate it on edits.
  Native proposals use standalone opening and closing tags. Markdown needs
  the exact final line from trusted workflow configuration. Leave it unset
  to disable Markdown. A retry can lack turn text and cannot advance.
- With the layer, verify the current project connection. Retry failed reads
  at most twice. Reuse a current review. Confirm absence before opening one
  privately and reconcile uncertain writes before any further action. Verify
  reachability and attachment on the correct card before showing the link.
  Keep feedback in the same session. Consume explicit approval exactly once.
  The layer replaces the corresponding native confirmation.
- Bind implementation, self-review, tests and local commit to the approved
  proposal. Require fresh isolated independent review of the full branch.
  Reconcile the plan, live criteria and dependencies. Record each explicit
  deferral with its owning card. Restart review after fixes. Testing takes
  required commands independently from project policy and verifies a clean
  reviewed head and base, prerequisites and one passing result per command.
  Record available counts, justified optional exclusions and residual risks.
  Exclusions cannot waive a required check.
  Success advances automatically to PR Review without publication in Testing.
- In PR Review verify the personal destination and privacy checks, then create
  or reuse one PR. Open the private guide for the exact tested diff. Include
  reading order, file explanations, risks, evidence, rollback, PR link and an
  explicit decision. Changes return privately to Executing. Increment the
  attempt and review revision, repeat review and tests and update the same PR.
  Bind approval separately to board, task, repository, PR, head, base and guide.
- Serialize Merge with maxAgents 1. Require positive check evidence, a live
  decision and a head guard. Follow integration. Record the PR, tested
  revision, approval, checks and merged revision. Only release dependents
  after verifying that exact revision on main and dependency readiness.

### Guarded application and removal

The shared Rust transaction engine accepts only an externally signed plan.
It recomputes the closed snapshot preview and rejects blockers before writing.
The production adapter supports the three personal column settings and Board
Health. Only synthetic tests provide a workflow adapter with independent
capabilities, route order, locks and effective evidence. One replacement
covers the full route and its managed prompts on each supported board. Never write SQLite. A matching re-preview has zero changes.
For removal, pass the trusted applied preview and a fresh preview of the same
composition to `preview::remove_layer`. Restore the underlying `base_value`
where the layer overrode a simultaneous base change, otherwise restore the
prior field or delete a previously absent managed range. Intervening edits
or changed identities stop restoration. Subject inverse patches to the same
guards. Keep backup-based rollback separate from layer removal.

## Migration and release boundaries

The Rust reader targets the closed v0.73.1 schema of
[Kangentic](https://github.com/Kangentic/kangentic). The MSRV is 1.99.
The [migration guide](docs/migration.md) explains installation, Ruby
compatibility, independent approval and recovery. Neither a Ruby backup
nor an existing personal override selects Astra Delivery.

The synthetic adapter recognizes the previous uniform stage templates
only for the matching composition. It replaces each managed range with
the event-specific revision and preserves surrounding whitespace. Mixed
revisions, changed instructions and uncertain ownership require recovery.
Without the optional layer the native owner gates remain. A
read-only draft outside confirmed interactive Plan mode stays private
until the adapter verifies the mode. A retry alone cannot grant approval.

The merge decision advances to Done only after verified integration.
A new observation of Done with current evidence is required to release
dependents. No configured CI is distinct from failed or pending CI and
cannot substitute for positive required checks.

A health observation may carry a `blockers` array. The closed vocabulary
includes `missing_prerequisite`, `skipped_comparison`, `dirty_worktree`,
`missing_results`, `incomplete_reviewed_sha`, `base_drift`, `missing_tool`,
`startup_failed`, `no_ci`, `failed_ci`, `pending_ci`, `stale_decision`
and `scope_conflict`. A blocker survives an otherwise verified owner wait
and prevents a Done observation from satisfying a dependency.
