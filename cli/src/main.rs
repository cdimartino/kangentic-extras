mod preview;
mod transaction;
#[cfg(not(test))]
mod wizard;
#[cfg(test)]
mod wizard {
    include!("wizard/mod.rs");
    mod tests;
}
use clap::{CommandFactory, Parser, Subcommand};
use kextra_core::{Board, Error, Result, Store, data_dir, diff};
use serde_json::{Value, json};
use std::{env, path::PathBuf, process::ExitCode};

#[derive(Parser)]
#[command(about = "Read a closed Kangentic snapshot")]
struct Cli {
    /// Directory containing index.db
    #[arg(long, global = true)]
    data: Option<PathBuf>,
    /// Emit a versioned JSON response
    #[arg(long, global = true)]
    json: bool,
    /// Noninteractive JSON mode
    #[arg(long, global = true)]
    agent: bool,
    #[command(subcommand)]
    command: Action,
}

#[derive(Subcommand)]
enum Action {
    /// List bundled and private configuration definitions
    Definitions,
    /// Assess closed snapshots. Repeat only for a bounded number of foreground polls.
    Health {
        board: String,
        #[arg(long)]
        compare: Vec<String>,
        #[arg(long,value_parser=clap::value_parser!(u32).range(2..=3600))]
        monitor: Option<u32>,
    },
    /// Serve MCP over stdin/stdout for a closed snapshot
    Mcp {
        #[arg(long)]
        state: PathBuf,
        /// Parent directory containing registered board folders
        #[arg(long)]
        root: PathBuf,
        #[arg(long)]
        config: Option<PathBuf>,
        #[arg(long)]
        write: bool,
        #[arg(long)]
        closed: bool,
    },
    /// List active work columns
    List {
        #[arg(long, conflicts_with = "all")]
        board: Vec<String>,
        #[arg(long)]
        all: bool,
    },
    /// Inspect one exact board and optionally one exact column
    Inspect {
        board: String,
        #[arg(long)]
        column: Option<String>,
    },
    /// Compare settings by exact work column name
    Diff { left: String, right: String },
    /// Open the keyboard wizard or preview explicit profiles, exceptions and layers
    #[command(name = "configure")]
    ConfigureBoard {
        #[command(flatten)]
        options: preview::Options,
        /// Existing private directory for interactive review and recovery
        #[arg(long)]
        state: Option<PathBuf>,
    },
    /// Check drift and policy without applying changes
    Audit(preview::Options),
    /// Preview exact work-column template defaults
    Copy {
        source: String,
        #[command(flatten)]
        targets: preview::Targets,
    },
    /// Preview explicit settings
    Set(preview::Settings),
    /// Preview Board Health prompt distribution
    Prompts(preview::Targets),
    /// Preview a signable, expiring transaction
    Plan {
        #[command(flatten)]
        options: transaction::Options,
        #[command(subcommand)]
        edit: transaction::Edit,
    },
    /// Preview removal of an applied layer
    RemoveLayer {
        #[command(flatten)]
        options: transaction::Options,
        run: String,
    },
    /// Preview restoration of completed targets
    Rollback {
        #[command(flatten)]
        options: transaction::Options,
        run: String,
    },
    /// Consume a signed transaction on stdin with Kangentic closed
    Apply {
        #[arg(long)]
        state: PathBuf,
        #[arg(long, required = true)]
        closed: bool,
    },
    /// Compare a recorded run with persisted and effective state
    Verify {
        #[arg(long)]
        state: PathBuf,
        run: String,
    },
}

fn render(board: &Board) {
    println!("{}", clean(&board.project.name));
    for col in &board.columns {
        println!(
            "  {}  {}",
            clean(&col.name),
            serde_json::to_string(&col.settings).expect("settings")
        );
    }
}
fn clean(s: &str) -> String {
    s.replace(char::is_control, "?")
}

fn run(cli: Cli, machine: bool) -> Result<Value> {
    if matches!(cli.command, Action::Definitions) {
        use kextra_core::transaction::definitions;
        let items = definitions::choices(definitions::directory()?.as_deref())?;
        if !machine {
            for item in &items {
                let option = if item.base {
                    format!("--preset {}@{}", item.id, item.version)
                } else {
                    format!("--layer {}", item.id)
                };
                let origin = if item.local { "local" } else { "bundled" };
                let dependencies = if item.requires.is_empty() {
                    String::new()
                } else {
                    format!(" / requires {}", item.requires.join(", "))
                };
                println!(
                    "{option}  {} @{} ({origin}){dependencies}",
                    clean(&item.description),
                    item.version
                );
            }
        }
        return Ok(json!({"definitions":items}));
    }
    let var = |key| env::var_os(key).map(PathBuf::from);
    let dir = data_dir(
        cli.data,
        var("KANGENTIC_DATA"),
        var("HOME"),
        var("XDG_CONFIG_HOME"),
        cfg!(target_os = "macos"),
    )?;
    if matches!(
        cli.command,
        Action::Plan { .. }
            | Action::RemoveLayer { .. }
            | Action::Rollback { .. }
            | Action::Apply { .. }
            | Action::Verify { .. }
    ) {
        return transaction::run(&dir, cli.command, machine);
    }
    if let Action::ConfigureBoard { options, state } = &cli.command {
        if !machine && options.interactive() {
            return wizard::run(&dir, options.config(), state.as_deref());
        }
        if state.is_some() {
            return Err(Error::Usage);
        }
    }
    if let Action::Health {
        board,
        compare,
        monitor,
    } = cli.command
    {
        let names = std::iter::once(board).chain(compare).collect::<Vec<_>>();
        let mut baseline = kextra_core::health::Monitor::default();
        let polls = monitor.unwrap_or(1);
        for i in 1..=polls {
            let store = Store::open(&dir)?;
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_err(|_| Error::Invalid)?
                .as_secs();
            let report = store.health(&names, now)?;
            let transition = if monitor.is_some() {
                baseline.poll(&report)
            } else {
                "single"
            };
            if !machine {
                println!("{transition}  {report}")
            }
            let row = json!({"version":1,"health":report,"transition":transition});
            if i == polls {
                return Ok(row);
            }
            if machine {
                println!("{row}")
            }
            std::thread::sleep(std::time::Duration::from_secs(1));
        }
        return Err(Error::Usage);
    }
    let store = Store::open(&dir)?;
    Ok(match cli.command {
        Action::List { board, .. } => {
            let boards = store.list(&board)?;
            if !machine {
                boards.iter().for_each(render);
            }
            json!({"list":boards})
        }
        Action::Inspect { board, column } => {
            let mut board = store.inspect(&board)?;
            if let Some(label) = column {
                board.columns = vec![board.column(&label)?.clone()];
            }
            if !machine {
                render(&board);
            }
            json!({"inspect":board})
        }
        Action::Diff { left, right } => {
            let a = store.inspect(&left)?;
            let b = store.inspect(&right)?;
            let changes = diff(&a, &b)?;
            if !machine {
                println!("{}", json!(changes));
            }
            json!({"diff":changes})
        }
        action => preview::run(&store, action, machine)?,
    })
}

fn help() -> Value {
    let cmd = Cli::command();
    let commands: Vec<_> = cmd
        .get_subcommands()
        .map(|sub| {
            let arguments: Vec<_> = sub
                .get_arguments()
                .map(|arg| {
                    arg.get_long()
                        .map(|s| format!("--{s}"))
                        .unwrap_or_else(|| arg.get_id().to_string())
                })
                .collect();
            json!({"name":sub.get_name(), "arguments":arguments})
        })
        .collect();
    json!({"help":{"commands":commands,"options":["--data","--agent","--json","--help"]}})
}

fn main() -> ExitCode {
    // Recognize machine mode even when argument parsing fails.
    let machine = env::args_os()
        .take_while(|s| s != "--")
        .any(|s| s == "--agent" || s == "--json");
    let result = match Cli::try_parse() {
        Ok(Cli {
            data,
            command:
                Action::Mcp {
                    state,
                    root,
                    config,
                    write,
                    closed,
                },
            ..
        }) => {
            let Some(data) = data else {
                return ExitCode::from(2);
            };
            return match kextra_core::transaction::mcp::serve(
                &data,
                &state,
                &root,
                config.as_deref(),
                write && closed,
            ) {
                Ok(()) => ExitCode::SUCCESS,
                Err(_) => ExitCode::FAILURE,
            };
        }
        Ok(cli) => run(cli, machine),
        Err(e) if e.kind() == clap::error::ErrorKind::DisplayHelp => {
            if !machine {
                print!("{e}");
                return ExitCode::SUCCESS;
            }
            Ok(help())
        }
        Err(_) => Err(Error::Usage),
    };
    let (mut response, status) = match result {
        Ok(data) => {
            let blocked = data["failed"] == true
                || data
                    .get("preview")
                    .and_then(Value::as_array)
                    .is_some_and(|rows| {
                        rows.iter()
                            .any(|r| r["blockers"].as_array().is_some_and(|a| !a.is_empty()))
                    });
            (data, if blocked { 6 } else { 0 })
        }
        Err(err) => {
            if !machine {
                use std::io::Write;
                let _ = writeln!(std::io::stderr(), "{}", clean(&err.to_string()));
            }
            let public = match err {
                Error::RemovalPolicy { .. } => Error::Blocked,
                other => other,
            };
            (json!({"error":public}), public.status())
        }
    };
    if machine {
        response["version"] = json!(1);
        println!("{response}");
    }
    ExitCode::from(status)
}
