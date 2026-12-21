# Upgrade and recovery

## Choose an entry point

Keep the extracted directory together. Run commands from its root. For a
source build use `target/debug/kextra` wherever this guide uses
`bin/kextra-rs`. The package is specific to the build host's operating
system and architecture.

| Ruby | Rust | Compatibility |
| --- | --- | --- |
| `bin/kextra` or `configure` | `bin/kextra-rs configure` | The original numeric menu remains in Ruby. Rust requires an explicit subcommand and an interactive terminal for the wizard. |
| `list` | `list` | Read registered work columns. Check local overrides separately in preview. |
| `set` | `set` | Keep exact board and column names or use a private group map. Check skipped targets before continuing. |
| `prompts` | `prompts` | Both refresh `kextra-board-health`. Duplicate custom text under another ID first. |
| `--apply` or menu confirmation | `plan`, independent signature, `apply --closed`, `verify` | Rust rejects the legacy flag. The reviewer must see the exact plan. |

Quit [Kangentic](https://github.com/Kangentic/kangentic) and preserve the
personal files and existing Ruby backup directories. Use the closed
v0.73.1 schema described in the [reader notes](../README.md#rust-snapshot-reader).
An app version alone cannot establish compatibility. Stop for unknown
schemas, ambiguous registrations, sidecars or stale evidence. Keep profiles,
group mappings, state and receipts outside source control in private directories.
Use a fresh owner-only state directory for Rust. Never put a private key there.

Preview before requesting a [signed receipt](../README.md#independent-approval).
Recheck the target names, field values and automatic starts. If you lack
an independent approver, stay in preview. Ruby remains available to inspect
the same boards and use the original menu. Its direct writes lack Rust's
signature, expiry and replay checks. Never use fallback to evade approval.

After applying, verify the run and inspect its journal. Reopen the app,
confirm effective settings in Personal and check the prompt appears once.
A file match cannot prove runtime behavior. On a partial failure, quit again,
preserve all backups, reconcile each target against the manifest and verify
the run. Request a fresh signed rollback for confirmed writes only. Stop
on intervening edits or uncertain writes. Preserve missing originals as
absence. The Ruby manifest is useful for manual recovery and cannot
authorize a Rust rollback. Reopen and repeat verification after recovery.

An upgrade receipt that only refreshed managed prompts cannot remove
pre-existing Plannotator waits. Removal stops before writing. A separately
approved rollback restores the previous prompt revision and keeps those
waits. To switch to native approval, verify the original installation
history and review both gates and their instructions together.

## Optional workflow

A Ruby upgrade selects no workflow. For an eight-stage board, map
`Review` to Code Review using the private profile below if needed.
Use the exact board name in place of the example.

```json
{"version":1,"boards":{"Sample API":{"aliases":{"Code Review":["Review"]}}}}
```

A role, canonical name or configured alias must resolve uniquely. Profile
exceptions apply only where policy permits. Review the preview for conflicts,
unmanaged instructions, launch changes and missing capabilities. Expect exit
6 for a resolved delivery preview. The snapshot adapter cannot install a
workflow. Use native controls on an editable copy with separate approval,
preserve existing cards and verify every stage. If a required guard cannot
be enforced, keep the transition manual and hold for evidence.

Astra Delivery v1 maps To Do, Planning, Executing, Code Review, Testing,
PR Review, Merge and Done in order. Keep read-only interactive Planning
and independent review. Native approval covers the proposal and later the
exact PR head and base. With Plannotator approvals replaces those two
confirmations with private reviews. It never grants configuration authority.
Passing Testing goes directly to PR Review without publishing. Changes
require fresh review and tests on the same PR. Serialize Merge with one
agent and verify integration on main before Done. A missing tool, no CI,
pending checks and failed checks each require investigation. None is proof
of success. See [adapter obligations](../DESIGN.md#live-adapter-obligations).

## Build and inspect a candidate

Use Rust and Cargo 1.99.0, Python 3.12 with jsonschema 4.26.0, Ruby 3.1+
with minitest, SQLite CLI 3.33+ and the platform C toolchain. From a clean
source checkout run the commands in the verification workflow, ending with

```sh
python3 test/release.py
tar -tf target/candidate.tar
```

The verifier builds twice for the host triple with Cargo.lock, independent
clean targets, incremental compilation off, source epoch zero and remapped
paths. Keep the host, SDK, C compiler, linker and environment identical.
It normalizes tar order, permissions, owners and timestamps, checks asset
bytes, runs validated CLI and MCP contracts on each extraction and compares
both SHA-256 pairs. Use the candidate only after a successful run. Hash
equality is local to those build conditions. No archive is uploaded.

Workflow writes, endpoint responses and delivery decisions are exercised
with synthetic adapters in workspace tests. The package tests use the
actual binary for previews and rejection, plus the packaged Ruby fallback.
They cannot establish live agent compliance, browser availability, a
production signer or remote integration. A skipped comparison or failed
check blocks readiness.
