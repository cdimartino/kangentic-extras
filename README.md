# Kangentic Extras

Manage personal settings across [Kangentic](https://github.com/Kangentic/kangentic) boards from a terminal. Start a new board with settings you like, change the same work stage in several projects, or keep a saved prompt up to date everywhere.

This independent companion uses Kangentic's existing Personal configuration. It runs locally. It has no server, telemetry, or account setup.

**[Read the board review prompt](prompts/board-health.md)** · **[Configure a board](#configure-a-board)** · **[Use the CLI](#use-the-cli)** · **[Recovery](#recovery)**

## Try it in a minute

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

Commands preview by default. Add `--apply` to the same command after reviewing the output. Repeat `--board` to select multiple projects.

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

Use invented names and synthetic data in examples, tests, and issues. Never submit real boards, logs, private prompts, hostnames, access tokens, or screenshots of work. Check your staged diff and commit identity before publishing. The ignore file allows only the reviewed library paths by default.

Run `ruby test/kextra_test.rb` with Minitest installed. Tests build temporary boards and never need your actual registry. See [design notes](DESIGN.md) for possible upstream features and limitations.

Licensed under [MIT](LICENSE). Kangentic Extras is independent of the Kangentic maintainers.
