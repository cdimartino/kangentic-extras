use super::*;
use clap::Parser;
use ratatui_core::{backend::TestBackend, style::Color, terminal::Terminal};
use std::{fs, os::unix::fs::PermissionsExt, process::Command};

struct Boards {
    home: tempfile::TempDir,
    data: PathBuf,
    state: PathBuf,
    config: PathBuf,
}
impl Boards {
    fn new() -> Self {
        let home = tempfile::tempdir().unwrap();
        let root = home.path().canonicalize().unwrap();
        let state = root.join("state");
        fs::create_dir(&state).unwrap();
        fs::set_permissions(&state, fs::Permissions::from_mode(0o700)).unwrap();
        let status = Command::new("ruby")
            .current_dir("..")
            .env("HOME", &root)
            .args([
                "-r./test/boards",
                "-e",
                "include SyntheticBoards; build_boards(ENV.fetch('HOME'))",
            ])
            .status()
            .unwrap();
        assert!(status.success());
        let config = root.join("config.json");
        fs::write(&config,json!({"version":1,"groups":{"both":{"Sample API":"Executing","Sample Web":"In progress"}}}).to_string()).unwrap();
        Self {
            home,
            data: root.join("data"),
            config,
            state,
        }
    }
    fn blank(&self) {
        assert_eq!(fs::read_dir(&self.state).unwrap().count(), 0);
        for board in ["Sample API", "Sample Web"] {
            assert!(
                !self
                    .home
                    .path()
                    .join(board)
                    .join("kangentic.local.json")
                    .exists()
            );
        }
    }
    fn wizard(&self) -> Wizard<'_> {
        Wizard::new(&self.data, Some(self.config.clone()), Some(&self.state)).unwrap()
    }
    fn compare(&self, steps: &[&str], args: &[&str]) -> Wizard<'_> {
        let mut w = self.wizard();
        journey(&mut w, steps);
        assert_eq!(w.page.step, Step::Preview);
        let cli = crate::Cli::parse_from(
            ["kextra"]
                .into_iter()
                .chain(args.iter().copied())
                .chain(["--config", self.config.to_str().unwrap()]),
        );
        let action = tx::Action::Apply(crate::preview::edit(cli.command).unwrap());
        if let Some(plan) = &w.plan {
            let reference =
                tx::plan(&self.data, &self.state, action.clone(), plan.expires()).unwrap();
            for field in ["sources", "targets", "layer_version", "adapter"] {
                assert_eq!(json!(plan)["body"][field], json!(reference)["body"][field]);
            }
        }
        let readonly = Wizard::new(&self.data, Some(self.config.clone()), None).unwrap();
        let expected = review::prepare(&readonly, action).unwrap();
        let filtered = |lines: Vec<String>| {
            lines
                .into_iter()
                .filter(|l| !l.starts_with("Digest ") && !l.starts_with("Preview only"))
                .collect::<Vec<_>>()
        };
        assert_eq!(filtered(w.lines.clone()), filtered(expected.lines));
        w
    }
}

fn press(w: &mut Wizard, key: Key) -> Result<bool> {
    w.key(KeyEvent::from(key), 6)
}
fn type_text(w: &mut Wizard, text: &str) {
    for c in text.chars() {
        assert!(press(w, Key::Char(c)).unwrap());
    }
}
fn journey(w: &mut Wizard, answers: &[&str]) {
    for answer in answers {
        type_text(w, answer);
        assert!(press(w, Key::Enter).unwrap());
    }
}
fn screen(w: &mut Wizard, width: u16, height: u16, color: bool) -> String {
    let mut term = Terminal::new(TestBackend::new(width, height)).unwrap();
    term.draw(|f| view::draw(f, w, color)).unwrap();
    let cells = term.backend().buffer().content();
    assert_eq!(cells.iter().any(|c| c.fg == Color::Cyan), color);
    cells
        .chunks(width.into())
        .map(|row| {
            row.iter()
                .map(|c| c.symbol())
                .collect::<String>()
                .trim_end()
                .to_owned()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn screen_snapshots_and_keyboard_focus() {
    let f = Boards::new();
    let mut w = f.wizard();
    let normal = screen(&mut w, 70, 11, true);
    assert_eq!(
        normal,
        "Configure Board
> [ ] 1. Copy template
  [ ] 2. Edit work columns
  [ ] 3. Sync Board Health prompts
  [ ] 4. Base profile and Layers
  [ ] 5. Verify run
  [ ] 6. Undo run
  [ ] 7. Remove layer from run
0 selected / one number
> _
Esc cancel  F1 help  Left back  Tab focus  Space mark  Enter submit"
    );
    assert_eq!(normal, screen(&mut w, 70, 11, false));
    for key in [Key::Down, Key::Tab, Key::Char(' ')] {
        press(&mut w, key).unwrap();
    }
    let small = screen(&mut w, 24, 8, false);
    assert_eq!(
        small,
        "Configure Board
  [ ] 2. Edit work colum
ns
> [x] 3. Sync Board Heal
th prompts
1 selected / one number
> _
Esc exit F1 help"
    );
    assert_eq!(
        screen(&mut w, 70, 11, false),
        normal
            .replace("> [ ] 1", "  [ ] 1")
            .replace("  [ ] 3", "> [x] 3")
            .replace("0 selected", "1 selected")
    );
    press(&mut w, Key::F(1)).unwrap();
    assert!(screen(&mut w, 40, 10, false).contains("Keyboard help"));
    press(&mut w, Key::F(1)).unwrap();
    press(&mut w, Key::Enter).unwrap();
    assert_eq!(w.page.step, Step::Scope);
    w.page.choices[0] = "a\x1b[2J\r\nb".into();
    let text = screen(&mut w, 50, 12, false);
    assert!(!text.contains('\x1b'));
    assert!(text.contains(r"a\u{1b}[2J\r\nb"));
}

#[test]
fn cli_parity_exclusions_and_replanning() {
    let f = Boards::new();
    let copy = f.compare(
        &["1", "2", "2", "0"],
        &["copy", "Sample Web", "--board", "Sample API"],
    );
    assert!(
        copy.lines
            .iter()
            .any(|l| l.contains("Skipped / In progress"))
    );
    assert!(copy.lines.iter().any(|l| l.contains("may launch agents")));
    let mut edit = f.compare(
        &["2", "1", "1,2", "2", "all", "3", "7"],
        &[
            "set",
            "--board",
            "Sample API",
            "--column",
            "Review",
            "--column",
            "Executing",
            "--set",
            "maxAgents=7",
        ],
    );
    let old = edit.plan.as_ref().unwrap().digest().to_string();
    press(&mut edit, Key::Left).unwrap();
    assert!(edit.plan.is_none());
    press(&mut edit, Key::Backspace).unwrap();
    journey(&mut edit, &["unlimited"]);
    assert_ne!(edit.plan.as_ref().unwrap().digest(), old);
    let group = f.compare(
        &["2", "3", "0", "1", "2", "2"],
        &["set", "--group", "both", "--set", "handoffContext=false"],
    );
    assert!(
        group
            .lines
            .iter()
            .any(|l| l.contains("mapping / Executing"))
    );
    let prompts = f.compare(&["3", "2", "0"], &["prompts", "--all"]);
    assert!(prompts.plan.is_some());
    let mut shared = f.wizard();
    journey(&mut shared, &["2", "3", "2", "2", "all", "1", "2"]);
    assert_eq!(
        json!(shared.plan.unwrap())["body"]["targets"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let mut invalid = f.wizard();
    journey(&mut invalid, &["2", "2"]);
    type_text(&mut invalid, "all");
    assert!(press(&mut invalid, Key::Enter).is_err());
    assert_eq!(invalid.page.input, "all");
    f.blank();
}

#[test]
fn delivery_modes_match_cli_and_block_snapshot_writes() {
    let f = Boards::new();
    let status = Command::new("sqlite3")
        .arg(f.data.join("projects/p0.db"))
        .arg(
            "INSERT INTO swimlanes VALUES
         ('p','Draft','planning',0,0,NULL,0,0,4),
         ('t','Testing',NULL,0,0,NULL,0,0,5),
         ('r','PR Review',NULL,0,0,NULL,0,0,6),
         ('m','Merge',NULL,0,0,NULL,0,0,7)",
        )
        .status()
        .unwrap();
    assert!(status.success());
    let inv = json!({
        "board_id":"p0","account":"sample","repository":"sample/project","branch":"topic",
        "capabilities":[],"locked":true,"columns":{
            "p":{"permissions":"read-only","firstMessage":"custom",
                 "turnEnd":"<!-- kextra:begin -->obsolete<!-- kextra:end -->"},
            "t":{"wait":"native"}
        }
    });
    let cfg = json!({"version":1,"boards":{"Sample API":{
        "aliases":{"Code Review":["Review"]},"exceptions":{"Merge":{"maxAgents":1}},"inventory":inv
    }}});
    fs::write(&f.config, cfg.to_string()).unwrap();
    for (base, layer) in [("1", "1"), ("1", "2"), ("2", "1"), ("2", "2")] {
        let mut args = vec!["configure", "--board", "Sample API"];
        if base == "2" {
            args.extend(["--preset", "astra-delivery@1"]);
        }
        if layer == "2" {
            args.extend(["--layer", "with-plannotator-approvals"]);
        }
        let mut w = f.compare(&["4", "2", "2", base, layer], &args);
        let text = w.lines.join("\n");
        if base == "1" && layer == "1" {
            assert!(text.contains("1 pending change") && text.contains("exception"));
            assert!(!text.contains("managed prompts"));
            continue;
        }
        assert!(w.plan.is_none());
        assert!(press(&mut w, Key::Char('r')).is_err());
        for part in [
            "managed prompts v2",
            "Mapped stages",
            "Exceptions",
            "sample/project",
            "Locked route",
            "unsupported",
            "Native approval",
            "review unmanaged Planning firstMessage",
            "verify managed revision",
            "conflicting wait Testing",
            "initialization",
            "retry",
            "handoff",
            "Live enforcement unavailable",
            "Planning (wait) > Executing > Code Review > Testing > PR Review (wait)",
        ] {
            assert!(text.contains(part), "{part}");
        }
        assert_eq!(text.contains("With Plannotator approvals @1"), layer == "2");
        assert_eq!(text.contains("Base astra-delivery@1"), base == "2");
        assert!(screen(&mut w, 110, 14, false).contains("managed prompts v2"));
    }
    f.blank();
}

#[test]
fn cancellation_and_exact_confirmation() {
    let f = Boards::new();
    let path = f.home.path().join("receipt.json");
    let steps = ["2", "1", "all", "1", "1", "1", "2"];
    for n in 0..=steps.len() {
        let mut w = f.wizard();
        journey(&mut w, &steps[..n]);
        for key in [
            KeyEvent::from(Key::Esc),
            KeyEvent::from(Key::Enter),
            KeyEvent::new(Key::Char('c'), Mod::CONTROL),
            KeyEvent::new(Key::Char('d'), Mod::CONTROL),
        ] {
            assert!(!w.key(key, 5).unwrap());
        }
        f.blank();
    }
    for wrong in ["apply", " APPLY", "APPLY ", "APPL", "", "CLOSED\t"] {
        let mut w = f.wizard();
        journey(&mut w, &steps);
        press(&mut w, Key::Char('r')).unwrap();
        let copy = f.state.join(w.copy.as_ref().unwrap().name());
        let plan: Value = config::read(&copy).unwrap();
        assert_eq!(plan, json!(w.plan.as_ref().unwrap()));
        fs::write(&path, json!({"plan":plan,"signature":""}).to_string()).unwrap();
        journey(&mut w, &[path.to_str().unwrap()]);
        assert!(!copy.exists());
        if wrong == "CLOSED\t" {
            type_text(&mut w, "CLOSED");
            assert!(press(&mut w, Key::Tab).unwrap());
        } else {
            journey(&mut w, &["CLOSED"]);
            type_text(&mut w, wrong);
        }
        assert!(!press(&mut w, Key::Enter).unwrap());
        f.blank();
    }
    let mut w = f.wizard();
    journey(&mut w, &steps);
    press(&mut w, Key::Char('r')).unwrap();
    type_text(&mut w, path.to_str().unwrap());
    assert!(matches!(press(&mut w, Key::Enter), Err(Error::Approval)));
    press(&mut w, Key::Left).unwrap();
    assert!(w.plan.is_none() && w.receipt.is_none());
    f.blank();
}

#[test]
fn eof_input_and_render_failures_restore_terminal() {
    use ratatui_core::layout::Rect;
    use std::io::ErrorKind;
    let f = Boards::new();
    for fault in ["eof", "input", "render"] {
        let mut w = f.wizard();
        journey(&mut w, &["3", "2", "0"]);
        let mut restored = vec![];
        let result = terminal::scoped(
            |m, on| {
                if !on {
                    restored.push(m);
                }
                Ok(())
            },
            || {
                terminal::drive(
                    &mut w,
                    |_| {
                        if fault == "render" {
                            Err(ErrorKind::BrokenPipe.into())
                        } else {
                            Ok(Rect::new(0, 0, 40, 10))
                        }
                    },
                    || {
                        Err(if fault == "eof" {
                            ErrorKind::UnexpectedEof
                        } else {
                            ErrorKind::BrokenPipe
                        }
                        .into())
                    },
                )
            },
        );
        assert_eq!(result.is_ok(), fault == "eof");
        assert_eq!(restored.len(), 3);
        f.blank();
    }
}
