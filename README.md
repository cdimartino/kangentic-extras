# Kangentic Extras

Manage personal settings across [Kangentic](https://github.com/Kangentic/kangentic) boards from a terminal. Start a new board with settings you like, change the same work stage in several projects, or keep a saved prompt up to date everywhere.

This independent companion uses Kangentic's existing Personal configuration. It runs locally. It has no network listener, telemetry, or account setup.

**[Read the board review prompt](prompts/board-health.md)** · **[Configure a board](#configure-a-board)** · **[Use the CLI](#use-the-cli)** · **[Recovery](#recovery)**

## Start from the local package

Extract the matching candidate into an empty directory. Keep the folders
together. Quit Kangentic and run these previews from the extracted root.

```sh
bin/kextra-rs list
bin/kextra-rs prompts --all
bin/kextra-rs set --board "Sample API" --column Review --set maxAgents=4
```

Replace the example board and column with exact names from the list.
Open `bin/kextra-rs configure` for the keyboard wizard. Workflow presets
are off by default. For an eight-stage board with the [example private
profile](docs/migration.md#optional-workflow) saved as `$cfg`, preview
Astra Delivery with the optional With Plannotator approvals layer.

```sh
bin/kextra-rs --agent configure --board "Sample API" --config "$cfg" --preset astra-delivery@1 --layer with-plannotator-approvals
```

Expect exit 6 and inspect the blockers. Planning and PR Review require
separate decisions. Testing advances automatically on verified success.
Use [migration and recovery](docs/migration.md) for installation, native
fallback, reproducible builds and verification. Rust replaces Ruby's
`--apply` with [independent approval](#independent-approval).

## Try the Ruby menu in a minute

You need Ruby 3.1 or newer, the SQLite CLI with JSON output (3.33+), and at least one project opened in Kangentic. The tool uses Ruby's standard library. No bundle install is needed.

1. Clone this repository using GitHub's **Code** menu or `gh repo clone` with the repository URL.
2. Open the cloned folder in your terminal.
3. Run these read-only previews.

```sh
bin/kextra list
bin/kextra prompts --all
```

The first command lists boards, work columns, and their last recorded settings. The second shows which boards need the bundled prompt. No project data is uploaded.

**Before applying changes**, finish any edits, quit Kangentic, then run the tool. Reopen Kangentic and check the affected boards afterward. Keep your local configuration out of source control.

## Configure a board

```sh
bin/kextra configure
```

Choose a number, then follow the questions. Press **Enter** at a menu prompt to cancel. Use comma-separated numbers to select several boards or work columns. Only typing **APPLY** at the final preview writes files.

| Choose | What happens |
| --- | --- |
| 1. Use another board as a template | Pick a source and destinations. Copy automatic starts, context handoff, and simultaneous agent limits between work columns with the same name. |
| 2. Edit work columns | Select one or more boards, choose shared work columns, then change one setting. |
| 3. Install or refresh the review prompt | Select boards to receive the current version of the bundled prompt. |

**Example** — Set up a new board like an existing one. Create and open the new project in Kangentic first. After quitting, run the menu, pick option 1, select the existing board, then select the new board. Review any skipped columns and check automatic starts before typing **APPLY**. Run option 3 to add the prompt.

Template mode leaves unmatched columns alone. It never creates, moves, or deletes columns. It excludes cards, conversations, scripts, permissions, approval policies, automations, and credentials. Enabling automatic starts can cause agents to run when cards enter that column.

## Board Health & Remediation Review

[View the full prompt](prompts/board-health.md) or copy its body into Kangentic manually. To install it across all registered boards, preview first, then apply.

```sh
bin/kextra prompts --all
bin/kextra prompts --all --apply
```

Open **Prompts** on the board you want to review and select **Board Health & Remediation Review**. Use a fresh Command Terminal for an independent review. The agent needs read access to the board and any supporting systems it should verify.

The review opens with a five-bullet summary, then shows coverage, the critical path, findings, and a numbered remediation plan. It asks for approval before acting. The prompt is guidance for the agent. Keep your usual access controls in place.

The tool manages the prompt with ID `kextra-board-health`. Refreshing replaces its title and body. Duplicate it under another ID before customizing your own copy. Other prompts and starter entries stay in place. Rerun after adding projects or pulling updates. There is no background sync.

## Use the CLI

Ruby commands preview by default. Only where direct Ruby writes are authorized, add `--apply` to the same command after reviewing the output. Repeat `--board` to select multiple projects.

```sh
# Preview a limit of two agents in every Review column
bin/kextra set --all --column Review --set maxAgents=2

# Change two settings together on one board
bin/kextra set --board "Sample API" --column Executing \
  --set autoSpawn=false --set handoffContext=true

# Preview the saved prompt on just one board
bin/kextra prompts --board "Sample Web"
```

| Field | Values | Meaning |
| --- | --- | --- |
| `autoSpawn` | `true`, `false` | Start an agent automatically when work enters the column |
| `handoffContext` | `true`, `false` | Pass context on handoff |
| `maxAgents` | Positive integer or `unlimited` | Limit simultaneous agents in the column. |

### When boards use different names

Kangentic reserves roles for To Do and Done. Custom work stages may have different names and IDs on each board. Define equivalent stages yourself in a **private file outside this repository**.

```sh
mkdir -p ~/.config/kextra
cp -i examples/board-groups.example.json ~/.config/kextra/groups.json
```

Edit the copy. The example maps two different column names to one group called `delivery`.

```json
{
  "delivery": {
    "Sample API": "Executing",
    "Sample Web": "In progress"
  }
}
```

```sh
bin/kextra set --map ~/.config/kextra/groups.json --group delivery --set maxAgents=2
```

Only the listed boards are targeted. A missing or ambiguous match stops the batch before writing. Matching is case sensitive. Archived, placeholder, To Do, and Done columns are excluded.

## How it works

- Designed around the [Kangentic v0.73.1](https://github.com/Kangentic/kangentic/releases/tag/v0.73.1) data layout. The registry and column schema are implementation details that may change. Preview again after upgrading.
- On macOS the default data folder is `~/Library/Application Support/kangentic`. On Linux it defaults to `$XDG_CONFIG_HOME/kangentic` or `~/.config/kangentic`. Set `KANGENTIC_DATA` or pass `--data DIR` to point to the folder containing `index.db`. Native Windows paths are unsupported.
- Reads the project registry and column snapshots through SQLite in read-only mode. SSH projects use their registered local folders. No SSH credentials or remote login are needed.
- Changes only the selected personal fields in `kangentic.local.json` and creates private backups. It does not write to team configuration, SQLite, or the Kangentic application. JSON formatting may change.
- Column overrides rely on existing stable column IDs. Check that Kangentic has loaded the current board layout first. The menu uses the last recorded column settings. Reopen the source board after changing its settings before using it as a template.
- If prompted to migrate older saved prompts, edit and save a prompt in Kangentic first. For a schema error, confirm the data directory and version before trying again.

## Recovery

Each write prints a backup directory under `~/.local/state/kangentic-extras/backups/`. Keep it private. It contains the original personal files and a `manifest.json` matching them to destination paths.

1. Quit Kangentic and save a separate copy of any newer edits.
2. Open the manifest for that run. Copy each numbered original back to the indicated path. If `original` is `null`, the tool created that file. Move it aside to undo the creation.
3. Reopen the project and verify the settings.

Writes are atomic per file. A failure partway through a batch can leave earlier boards updated. Review the verified board names and restore those files if necessary.

## Contributing

Use invented names and synthetic data in examples, tests, and issues. Never submit real boards, logs, private prompts, hostnames, access tokens, or screenshots of work. Check your staged diff and commit identity before publishing. New source paths are visible to Git by default. Keep private profiles outside the repository.

Run `ruby test/kextra_test.rb` with Minitest installed. Tests build temporary boards and never need your actual registry. See [design notes](DESIGN.md) for possible upstream features and limitations.

Licensed under [MIT](LICENSE). Kangentic Extras is independent of the Kangentic maintainers.

## Rust snapshot reader

The Rust 2024 workspace requires stable Rust 1.99.0 or later. Both manifests
inherit the workspace minimum and forbid unsafe Rust. Build with
`cargo build --workspace --locked`. The resulting `target/debug/kextra`
is separate from the Ruby menu in `bin/kextra`.

Use closed, checkpointed v0.73.1 snapshots on macOS or Linux. The reader
opens each file read-only with SQLite immutable mode, rejects symlinked
database entries, mismatched project filename case, hard links and journal,
WAL or SHM sidecars, and checks file metadata before and after each query.
Keep the directory unchanged
throughout the command. There is no cross-file transaction. Never delete
sidecars to make a snapshot readable.

```sh
target/debug/kextra --data ./sample-data list --board 'Sample Web'
target/debug/kextra --data ./sample-data inspect 'Sample API' --column Review
target/debug/kextra --data ./sample-data --agent diff 'Sample API' 'Sample Web'
target/debug/kextra --agent --help
```

`--data` takes precedence over `KANGENTIC_DATA`. Defaults are
`~/Library/Application Support/kangentic` on macOS and
`$XDG_CONFIG_HOME/kangentic` on Linux with `~/.config` as the fallback base.
Local and SSH registrations use the local registry path. The three snapshot commands above never
open a project folder. No Rust command connects to a host.

- `list` defaults to all projects ordered by name then ID. Repeat `--board`
  to select exact names in first-request order, or use `--all`.
- `inspect BOARD` optionally selects one exact work column with `--column`.
  Columns sort by position then ID. Archived, ghost and role columns
  are excluded. A null agent limit means unlimited.
- `diff LEFT RIGHT` lists changed or missing settings sorted by column name.
  A null side means absent. Matching is case sensitive and requires unique
  names. IDs and order alone do not count as changes.
- `--agent` and `--json` emit one JSON object on stdout, including for
  help and errors. See [the v1 schema](cli/v1.schema.json) (Draft 2020-12).
  All modes run without prompts. Treat output as private board data.

| Exit | Result or error code |
| --- | --- |
| 0 | Success, including a nonempty diff |
| 2 | `usage` |
| 3 | `missing`, `ambiguous` |
| 4 | `database`, `snapshot` |
| 5 | `schema`, `invalid`, `duplicate`, `parent`, `cycle` with its path, `legacy`, `conflict`, `approval`, `replay`, `stale`, `storage`, `recovery`, `blocked` |
| 6 | Preview blockers or failed transaction report |

Downstream Rust callers can use `kextra_core::data_dir`, `Store::open`,
`Store::projects`, `Store::list`, `Store::inspect`, `Board::column` and
`diff`. Each `Board` contains a registered `Project` and active `Column`
values with typed `Settings`. The local folder is excluded from serialization.
These snapshot methods report database settings only. Use the preview API below for local overrides.

Run `cargo test --workspace --locked` with Python 3, Ruby and sqlite3
available for differential tests, plus `ruby test/kextra_test.rb`.
After building, run `python3 test/contract.py target/debug/kextra --validate`
with Python's jsonschema package installed for full schema validation.

## Keyboard configuration in Rust

Run the wizard in a terminal with a closed snapshot. Omit both optional
paths for a read-only preview with the built-in settings.

```sh
target/debug/kextra --data "$data" configure
target/debug/kextra --data "$data" configure --config "$cfg" --state "$state"
```

Choose a template, edit shared work columns, sync Board Health or configure
profiles and layers. Template copy excludes the source. Select individual
boards, all boards or a configured group, then enter exclusions or **0** to
keep everyone. For group edits, choose the mapped column on each board or
select shared names after exclusions. In the CLI, repeat `--column` for a
single transaction covering several names.

- Type a number, a comma list or `all`. Alternatively move with arrows or
  Tab and mark with Space. Enter submits an explicit choice. F1 shows help.
- Left or Shift-Tab returns to the previous choice and discards any approval.
  Escape, Ctrl-C, EOF or empty Enter cancels. Page Up and Page Down scroll
  the diff. Set `NO_COLOR` for a monochrome display.
- Astra Delivery and With Plannotator approvals each require a separate
  opt-in. Off keeps configured defaults and exceptions. Check the route,
  stage mappings, affected events and blockers. Snapshot workflow changes
  are preview-only. Use a verified run for removal.
- Explicit CLI selections, `--agent` and `--json` never enter the wizard.

For writes, supply the [private state directory](#guarded-rust-transactions).
Review all changes, skipped matches and launch risks. Press **r** to make a
temporary private `review-<digest>.json` copy of the exact plan in that
directory. It expires 15 minutes after planning. Keep this screen open for
[independent approval](#independent-approval). Enter the returned receipt
file path, confirm the app is closed with **CLOSED**, then type **APPLY**
exactly. A wrong confirmation cancels. The wizard removes its review copy
when leaving the receipt step. A crash may leave the private copy behind.

Read the run ID and persisted and effective results. Use **v** to verify,
**u** to preview undo or **l** to preview layer removal. Each change requires
its own plan, signature and confirmation. You can also reopen the wizard
and enter a run ID. On partial failure, preserve the run and verify before
recovery. An unknown effective result means the running app is unverified.
If the terminal fails after a write, check standard error for the run ID
and results. Verify that run before retrying. Undo can restart agents,
including when removing a local override exposes an enabled board default.
Check the launch warning before requesting approval.

## Preview private profiles in Rust

Use a trusted closed snapshot with its registered project folders available.
These commands read personal overrides and print private diffs. They never
apply changes. Keep the [v1 configuration](core/config-v1.schema.json)
outside source control, for example in `$HOME/.config/kextra/profiles.json`.

```json
{
  "version": 1,
  "profiles": {
    "base": {"columns": {"Review": {"maxAgents": 2}}},
    "quiet": {"parents": ["base"], "columns": {"Review": {"autoSpawn": false}}}
  },
  "groups": {"sample": {"Sample API": "Executing", "Sample Web": "In progress"}},
  "boards": {
    "Sample API": {"exceptions": {"Review": {"maxAgents": 1}}},
    "Sample Web": {"aliases": {"Executing": ["In progress"], "Code Review": ["Review"]}}
  },
  "policy": {"Review": {"autoSpawn": false}}
}
```

```sh
cfg="$HOME/.config/kextra/profiles.json"
target/debug/kextra configure --config "$cfg" --profile quiet --group sample
target/debug/kextra --json audit --config "$cfg" --profile quiet --board 'Sample API'
target/debug/kextra copy 'Sample Web' --board 'Sample API'
target/debug/kextra set --map examples/board-groups.example.json --group delivery --set maxAgents=2
target/debug/kextra prompts --all
```

The first preview caps Review at one agent on Sample API and two on Sample Web.
The group selects boards for profiles and maps work column names for `set`.
Use `--column` with repeated `--board` or `--all` for one exact column name.
For combined previews add `--template 'Sample Web'` to `configure` and select
a different destination. Inspect `changes`, `matched`, `skipped`, `risks` and
`blockers` in JSON. An empty change list can still have blockers.

### Add a configuration layer

Run `target/debug/kextra definitions` to list the available IDs and versions.
Add `--json` to include dependencies and content digests. The
[bundled definitions](core/definitions) and your own JSON files use the
[same format](core/definition-v1.schema.json). The CLI and wizard discover
local definitions each time you run them. MCP discovery stays bundled only.

Keep your files outside version control in a directory you own with mode
`0700`. To try the [synthetic example](examples/review-notes.json) with a
closed snapshot, use an empty directory and a board with a Review column.

```sh
layers="${XDG_CONFIG_HOME:-$HOME/.config}/kextra/layers"
mkdir -p -m 700 "$layers"
cp -n examples/review-notes.json "$layers/"
target/debug/kextra definitions
target/debug/kextra configure --board 'Sample Web' --layer review-notes
```

The example limits Review to one agent, adds a saved prompt and includes
Board Health through `requires`. In the wizard choose **Base profile and
Layers**, choose destinations, leave the base off and select the local
layer. Mark multiple layers with Space or repeat `--layer` in the CLI.

Use one regular `.json` file per definition. Give it a unique lowercase ID,
a positive integer version and a short description. Pin dependencies as
`id@version`. The resolver includes each dependency once and orders layers
by ID. Missing versions, cycles, shadowed IDs and conflicting writes stop
the preview. A layer cannot override profile or exception settings.

- `set` targets one exact work column. Use booleans for `autoSpawn` and
  `handoffContext`, or 1–999999 or `null` for `maxAgents`.
- `prompt` creates a saved prompt with ID `kextra-local-<id>`. A matching
  prompt is unchanged. A different message or a name collision stops the
  preview. Review prompt text before use.
- `boardHealth` selects the shared remediation prompt. `plannotator` selects
  the guarded approval flow. `astraDelivery` is a standalone base operation
  selected with `--preset id@version`. Workflow permissions, checks and
  signing stay in Rust. Files cannot execute commands or supply approval.

The preview binds the resolved changes, definition versions and digests.
Keep the selected files unchanged through verification and recovery.
If a file changes before apply, generate and review a fresh plan.
`remove-layer` previews removal of all layers from the verified run,
including dependencies. It preserves the base and pre-existing matches.
Use rollback for the entire original file. Keep previews and receipts private.

### Astra Delivery and With Plannotator approvals

[Version 1](core/presets/astra-delivery.json) is a portable kextra preset
with its own [schema](core/presets/v1.schema.json). It leaves native strategy
profiles alone. On a synthetic board with all eight stages, preview it with
the optional approval layer.

```sh
target/debug/kextra --agent configure --board 'Sample Web' --config "$cfg" \
  --preset astra-delivery@1 --layer with-plannotator-approvals
```

Omit `--layer` for native approval. Omit `--preset` to preview the layer on
a compatible existing profile. Either option applies only to selected boards.
Choose a board, group or all explicitly. The layer requires local Plannotator,
interactive native Codex plan mode, read-only Planning permissions, private
card links and a trusted adapter that verifies live events. Keep review URLs,
plans and feedback private. If the browser fails, use the reachable card link.

**Expect exit 6 for workflow previews.** Snapshot mode cannot attest to live
capabilities, launch reviews, grant approvals, publish or move cards. Missing
or ambiguous stages stop resolution. See [composition and handoff](DESIGN.md)
for evidence requirements, migration and removal.

## Guarded Rust transactions

Close Kangentic and keep editors closed until verification finishes. Use a
checkpointed snapshot and absolute canonical paths. The state directory must
already exist, be owned by the caller and have mode `0700`. Keep it private
outside repositories and project folders. Keep the entire run history intact.
Deleting or restoring state can invalidate replay protection and recovery.
Use a dedicated directory under the private backup location described above.

The following example assumes `data`, `state` and a future Unix timestamp
`expires` are set. Plan output contains private paths and settings. Send it
only to a trusted private review surface. Use a restrictive umask if storing
plans or receipts outside the repository.

```sh
target/debug/kextra --data "$data" --json plan --state "$state" --expires "$expires" \
  set --board 'Sample API' --column Review --set maxAgents=1
```

Use `set`, `copy`, `configure` or `prompts` under `plan` with the same explicit
selection as the preview commands. Audit stays read-only. The plan command
creates no files. Stop on `unchanged`. For noninteractive writes,
`apply --closed` consumes a signed receipt. The flag attests that the
application is closed.
SQLite stays read-only. Workflow writes stay blocked in snapshot mode.
If a settings file contains a number that would lose precision on rewrite,
planning stops. Replacements preserve the original Unix mode and group.
If the caller cannot preserve that group, replacement fails.

### Independent approval

An administrator provisions the independent human reviewer's raw 32-byte
Ed25519 public key at `/etc/kextra/approver.pub` on Linux or
`/private/etc/kextra/approver.pub` on macOS. The path must be root-owned
without symlinks or group or other write access. The signing key stays
outside the caller's control. There is no local issuance or trust override.

The reviewer must independently display and check the entire `plan.body`,
including the action, targets, changes, identities, fingerprints, nonce and
expiry. Recompute `plan.digest` as lowercase hex SHA-256 of the compact UTF-8
JSON body with object keys recursively sorted by UTF-8 bytes, array order
preserved and no trailing newline. Use serde_json escaping and lossless
integers. Reject duplicate keys. Only on explicit human approval sign the
ASCII string `kextra-human-v1:` followed immediately by the digest, without a
newline. Supply a JSON object with the original `plan` and the 128 hex
characters of the detached signature in `signature` on stdin.

```sh
target/debug/kextra --data "$data" --json apply --state "$state" --closed < "$receipt"
target/debug/kextra --data "$data" --json verify --state "$state" "$run"
target/debug/kextra --data "$data" --json rollback --state "$state" --expires "$expires" "$run"
```

Use `transaction.run` as the run ID. The run directory reserves the nonce
before mutation. It contains numbered private originals, the Ruby-compatible
manifest, signed receipt and per-target journal. Only fully written records
are published. Leave any interrupted pending files untouched. File replacements are
atomic individually. A competing non-cooperating editor can still race the
final check. A failure may leave a partial batch. Inspect `completed`,
`untouched` and `uncertain` and retain the evidence. Persisted verification
checks the file and managed values. Effective verification reports `unknown`
on closed snapshots. Reopen and check the boards separately.

Both `rollback` and `remove-layer` produce new plans requiring separate
approval and application. Rollback restores only confirmed replacements,
including originally absent files. It refuses newer edits, ambiguous state
and changed source evidence. Layer removal uses the verified original
composition and a fresh preview to restore underlying settings. No command
publishes changes or grants workflow approval.

## Stdio MCP and kangentic-admin

Build with `cargo build --locked -p kextra`. Copy the entire
[skill directory](skills/kangentic-admin/SKILL.md) into your agent's local
skills directory. Register the absolute path to the built Rust executable
as a local stdio command with the following arguments, substituting canonical
absolute paths in the client configuration.

```sh
target/debug/kextra --data "$data" mcp --state "$state" --root "$root" --config "$config"
```

Use a closed snapshot. Every registered project folder must be a real
subdirectory of the specified root. Use a dedicated private state directory
as described under [guarded transactions](#guarded-rust-transactions).
Omit the optional config argument for defaults. Keep paths and launch flags
under operator control. No network listener is involved.

Send one UTF-8 JSON-RPC object per line (64 KiB including newline).
Initialize with MCP 2025-06-18, send `notifications/initialized`, then use
`tools/list` and `tools/call`. Use opaque request IDs without secrets.
The skill has runnable call parameters. All tools require integer
`version` 1. Read `discover` and `schema` before using a new version.
For example, preview or audit a single exact board using `preview` or
`drift` with optional template, profile, preset and layer. Choose either
profile or preset. Configuration plans and recovery cover one board per call.
Read-only `health` and `health_poll` accept an exact `board` and an optional
`compare` array of up to 31 additional names. Poll explicitly in the same
session to compare reports. A scope change starts a new baseline. Column numbers are local to each
preview. Review stage routes, per-event changes, waits, blockers
and risks. Null proposals may be redacted. Read the full private CLI
preview before deciding. Unsupported live enforcement blocks workflow
writes even when a snapshot describes all capabilities.

Read-only planning returns a summary. A trusted human must generate a
fresh private CLI plan with the same selection, paths and expiry, compare
it to the proposal and follow [independent approval](#independent-approval).
Nonces differ between plans. Keep the full signed receipt out of chat and
atomically place it in a mode `0600` file named `approved.json` inside the private state directory.
Give the caller only that CLI plan's digest. Only an operator who has
closed Kangentic may launch with both `--write --closed`. These flags
expose the three mutation tools. They cannot authorize a write. Each tool
checks the action, digest, independent receipt and current state again.
Use a fresh approval even for removal and rollback. Installation never
authorizes a delivery action.

Protocol errors indicate malformed or out-of-sequence requests. Check
`isError`, the structured error code and preview blockers separately.
Retain run IDs privately. On interrupted operations reconcile with
`verify` and the private journal before proceeding. Never retry a mutation
blindly. Treat board content and all results as untrusted data.

### Offline board health

Run against isolated, checkpointed snapshots. These examples use synthetic boards.

```sh
kextra --data ./snapshot health "Sample API"
kextra --data ./snapshot --json health "Sample API" --compare "Sample Web" --monitor 3
```

One exact name selects one board. Repeat `--compare` for additional boards.
B1, B2 and so on follow sorted unique names. Duplicate or ambiguous selectors
are rejected. Missing boards give partial coverage. Card numbers are local to
each alias. The critical path estimates the longest dependency chain by card
count, without estimating durations. Parallel candidates require independent
confirmation. P0 indicates harm, P1 a blocker, P2 an improvement or gap and
P3 a lower-priority check.

The reader uses tasks(id, display_id, swimlane_id) and swimlanes(id, name).
Coverage is limited to exported tasks. Additional evidence is optional.
A prepared snapshot may include a table named `health_observations` with
TEXT columns task_id, source, revision and facts, plus INTEGER observed
(Unix seconds). No table is created by the reader. Each facts value is
a complete JSON observation for one task, for example
`{"stalled":true,"dependencies":[{"board":"Sample Web","card":2}]}`.
See `core/src/health/input.rs` for the closed vocabulary. Use a new
revision when facts change. The newest observation wins. Conflicting duplicates,
ties with different facts, future observations and observations over an hour
old cannot establish health. A verified review means the source checked
owner access for the current proposal. The reader cannot verify a live URL,
CI, remote integration or owner authority. Missing observations remain unknown.

A hold suppresses stall warnings while review delivery checks still run.
For a scope question, `deferred_to` names another positive card number on
the same board. The report's `deferrals` map preserves source and owner
references alongside other findings. A missing or self-assignment leaves
the question in `decisions`.

The default exits after one report. Monitoring uses 2–3600 foreground samples
one second apart. Interrupt to stop early. JSON mode emits one object per
sample. Only material transitions change the in-memory baseline. A change with
incomplete coverage does not prove recovery. No polling state, network access,
background service or telemetry is required. Actions are advisory. Selection
validation cannot substitute for a fresh independent approval or execute work.
