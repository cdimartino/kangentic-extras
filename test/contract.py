"""Run with the built binary path and optionally --validate for JSON Schema checks."""
import json
import os
from pathlib import Path
import shlex
import sqlite3
import subprocess
import sys
import tempfile
import unittest

SOURCE = Path(__file__).resolve().parents[1]
ROOT = Path(os.environ.get("KEXTRA_PACKAGE", SOURCE))
CLI = Path(sys.argv[1]).resolve()
VALIDATOR = None
if "--validate" in sys.argv:
    from jsonschema import Draft202012Validator
    schema = json.loads((ROOT / "cli/v1.schema.json").read_text())
    Draft202012Validator.check_schema(schema)
    VALIDATOR = Draft202012Validator(schema)


class Contract(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.home = Path(tmp.name).resolve()
        self.data = self.home / "data"
        self.index = self.data / "index.db"
        self.board = self.data / "projects/p0.db"
        ruby = subprocess.check_output(["ruby", "-e", "print RbConfig.ruby"], text=True)
        self.env = dict(HOME=str(self.home), KANGENTIC_DATA=str(self.data),
                        PATH=str(Path(ruby).parent) + os.pathsep + os.environ["PATH"])
        subprocess.run([ruby, "-r./test/boards", "-e",
                        "include SyntheticBoards; build_boards(ENV.fetch('HOME'))"],
                       cwd=SOURCE, env=self.env, check=True, stdin=subprocess.DEVNULL)
        self.sql(self.index, "ALTER TABLE projects ADD COLUMN ssh_host TEXT",
                 "UPDATE projects SET ssh_host='unused.invalid' WHERE id='p1'")
        self.ruby = ruby

    def sql(self, db, *queries):
        conn = sqlite3.connect(db)
        try:
            with conn:
                for query in queries:
                    conn.execute(query)
        finally:
            conn.close()

    def snapshot(self):
        return {p: (p.lstat().st_mtime_ns, p.lstat().st_ctime_ns,
                    p.read_bytes() if p.is_file() and not p.is_symlink() else None)
                for p in [self.home, *self.home.rglob("*")]}

    def invoke(self, *args, status=0):
        before = self.snapshot()
        p = subprocess.run(args, env=self.env, stdin=subprocess.DEVNULL,
                           capture_output=True, text=True, timeout=10)
        self.assertEqual(self.snapshot(), before)
        self.assertEqual(p.returncode, status, p.stderr + p.stdout)
        self.assertEqual(p.stderr, "")
        self.assertNotIn(str(self.home), p.stdout)
        self.assertNotIn("unused.invalid", p.stdout)
        return p.stdout

    def response(self, *args, status=0, flag="--agent"):
        data = json.loads(self.invoke(CLI, flag, *args, status=status))
        self.assertEqual(data["version"], 1)
        if VALIDATOR:
            VALIDATOR.validate(data)
        return data

    def test_parity(self):
        for flags in [[], ["--all"], ["--board", "Sample Web", "--board",
                                      "Sample API", "--board", "Sample Web"]]:
            ruby = self.invoke(self.ruby, ROOT / "bin/kextra", "list", *flags)
            self.assertEqual(self.invoke(CLI, "list", *flags), ruby)
        self.assertNotIn("Ghost", ruby)
        boards = self.response("list", flag="--json")["list"]
        self.assertEqual([b["project"]["id"] for b in boards], ["p0", "p1"])
        self.assertEqual([c["name"] for c in boards[0]["columns"]], ["Review", "Executing"])
        self.assertIsNone(boards[0]["columns"][1]["settings"]["maxAgents"])
        self.assertEqual(self.response("inspect", "Sample Web", "--column", "Review")
                         ["inspect"]["columns"], boards[1]["columns"][:1])

    def test_readme_quick_start(self):
        readme = (ROOT / "README.md").read_text().split("## Try the Ruby menu")[0]
        commands = [shlex.split(line)[1:] for line in readme.splitlines()
                    if line.startswith("bin/kextra-rs ")]
        self.assertEqual(len(commands), 4)
        for args in commands[:3]:
            self.assertTrue(self.invoke(CLI, *args))
        self.sql(self.board, """INSERT INTO swimlanes VALUES
            ('p','Planning',NULL,0,0,NULL,0,0,4),('t','Testing',NULL,0,0,NULL,0,0,5),
            ('r','PR Review',NULL,0,0,NULL,0,0,6),('m','Merge',NULL,0,0,NULL,0,0,7)""")
        guide = (ROOT / "docs/migration.md").read_text()
        profile = json.loads(guide.split("```json")[1].split("```")[0])
        args = commands[-1]
        args[args.index("$cfg")] = self.config(profile)
        raw = json.loads(self.invoke(CLI, *args, status=6))["preview"][0]
        waits = {c["target"]: c["proposed"] for c in raw["changes"] if c["field"] == "wait"}
        self.assertEqual(waits, {"p": "plannotator", "t": "none", "r": "plannotator"})
        self.assertIn("Live enforcement unavailable in snapshot mode", raw["blockers"])

    def test_ruby_upgrade_and_fallback(self):
        ruby = [self.ruby, ROOT / "bin/kextra"]
        select = ["--board", "Sample API"]
        path = self.home / "Sample API/kangentic.local.json"
        body = (ROOT / "prompts/board-health.md").read_text().split("\n", 1)[1].strip()
        custom = {"id": "notes", "name": "Notes", "message": "Keep this"}
        for old in (False, True):
            if old:
                original = {"prompts": [custom, {"id": "kextra-board-health", "message": "earlier"}]}
                self.local(original)
            args = ["prompts", *select]
            proposal = self.preview(*args)["changes"][0]["proposed"]
            subprocess.run([*ruby, *args, "--apply"], env=self.env, capture_output=True,
                           check=True, timeout=10)
            installed = json.loads(path.read_text())
            managed = [x for x in installed["prompts"] if x["id"] == "kextra-board-health"]
            self.assertEqual(managed, [proposal])
            self.assertEqual(managed[0]["message"], body)
            for clause in ("restart the full live board review", "immediately reassess",
                           "Never extend approval", "without requesting approval"):
                self.assertEqual(body.count(clause), 1)
            if old:
                self.assertIn(custom, installed["prompts"])
            self.assertFalse(self.preview(*args)["changes"])
            self.assertFalse(self.preview("configure", *select)["changes"])
            self.assertIn("Already up to date", self.invoke(*ruby, *args, "--apply"))
        backups = self.home / ".local/state/kangentic-extras/backups"
        self.assertEqual(len(list(backups.glob("*/manifest.json"))), 2)
        self.assertEqual(json.loads(next(backups.glob("*/0.json")).read_text()), original)
        change = ["set", *select, "--column", "Review", "--set", "maxAgents=4"]
        self.response(*change, "--apply", status=2)
        proposed = self.preview(*change)["changes"][0]
        subprocess.run([*ruby, *change, "--apply"], env=self.env, capture_output=True, check=True)
        self.assertEqual(json.loads(path.read_text())["columns"][0][proposed["field"]],
                         proposed["proposed"])
        self.assertFalse(self.preview(*change)["changes"])
        self.assertIn("Review", self.invoke(*ruby, "list"))
        for tool in (ruby, [CLI]):
            before = self.snapshot()
            bad = subprocess.run([*tool, "set", *select, "--column", "Absent", "--set",
                                  "maxAgents=3"], env=self.env, capture_output=True)
            self.assertNotEqual(bad.returncode, 0)
            self.assertEqual(before, self.snapshot())

    def test_diff(self):
        args = ("diff", "Sample API", "Sample Web")
        changes = self.response(*args)["diff"]
        self.assertEqual(changes, self.response(*args)["diff"])
        self.assertEqual([c["name"] for c in changes], ["Executing", "In progress", "Review"])
        self.assertIsNone(changes[0]["right"])
        self.assertIsNone(changes[1]["left"])
        self.assertEqual(self.response("diff", "Sample API", "Sample API")["diff"], [])

    def test_help_selection_and_paths(self):
        help_data = self.response("--help")["help"]
        self.assertEqual([c["name"] for c in help_data["commands"]], ["definitions", "health", "mcp", "list", "inspect", "diff", "configure", "audit", "copy", "set", "prompts", "plan", "remove-layer", "rollback", "apply", "verify"])
        self.assertIn("--data", help_data["options"])
        self.assertEqual(self.response("list", "--bad", status=2)["error"], "usage")
        self.assertEqual(self.response("list", "--all", "--board", "Sample API",
                                       status=2)["error"], "usage")
        self.assertEqual(self.response("inspect", "sample api", status=3)["error"], "missing")
        self.env["KANGENTIC_DATA"] = str(self.home / "absent")
        self.assertEqual(self.response("list", status=4)["error"], "database")
        self.data = self.data.rename(self.home / "test ?#%")
        self.response("--data", "~/test ?#%", "list")

    def test_terminal_configure(self):
        self.response("configure", status=2)
        self.response("configure", status=2, flag="--json")
        self.assertEqual(subprocess.run([CLI, "configure"], env=self.env,
                                         stdin=subprocess.DEVNULL, capture_output=True).returncode, 5)
        self.terminal_preview((), b"3\r2\r0\r", b"pending")

    def terminal_preview(self, options, keys, marker, size=(24, 80)):
        import fcntl
        import pty
        import select
        import struct
        import termios
        import time

        before = self.snapshot()
        master, slave = pty.openpty()
        self.addCleanup(os.close, master)
        self.addCleanup(os.close, slave)
        fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack("HHHH", *size, 0, 0))
        original = termios.tcgetattr(slave)
        child = subprocess.Popen([CLI, "configure", *options], env=dict(self.env, NO_COLOR="1"),
                                 stdin=slave, stdout=slave, stderr=slave)
        try:

            def until(marker):
                output = bytearray()
                deadline = time.monotonic() + 10
                while marker not in output:
                    if time.monotonic() >= deadline or child.poll() is not None and not select.select([master], [], [], 0)[0]:
                        child.kill()
                        self.fail("terminal did not reach expected screen")
                    if select.select([master], [], [], 0.1)[0]:
                        output.extend(os.read(master, 8192))
                return output

            setup = until(b"F1")
            self.assertIn(b"\x1b[?1049h", setup)
            self.assertIn(b"\x1b[?25l", setup)
            os.write(master, keys)
            preview = until(marker)
            os.write(master, b"\x04")
            restored = until(b"\x1b[?1049l")
            self.assertIn(b"\x1b[?25h", restored)
            self.assertEqual(child.wait(timeout=5), 0)
        finally:
            child.kill()
            child.wait()
        self.assertEqual(termios.tcgetattr(slave), original)
        self.assertEqual(self.snapshot(), before)
        return bytes(setup + preview + restored)

    def test_private_transaction(self):
        state = self.home / "state"
        state.mkdir(mode=0o700)
        args = ["plan", "--state", str(state), "--expires", "4102444800",
                "set", "--column", "Review", "--set", "autoSpawn=true"]
        self.response(*args, status=2)
        self.response("apply", "--state", str(state), status=2)
        self.response("apply", "--state", str(state), "--closed", status=5)
        before = self.snapshot()
        result = subprocess.run([CLI, "--json", *args, "--board", "Sample API"],
                                env=self.env, stdin=subprocess.DEVNULL, capture_output=True,
                                text=True, timeout=10)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.snapshot(), before)
        response = json.loads(result.stdout)
        if VALIDATOR:
            VALIDATOR.validate(response)
        self.assertFalse(response["unchanged"])
        self.assertEqual(response["plan"]["body"]["targets"][0]["board"], "p0")

    def test_bad_rows(self):
        for field, value in [("auto_spawn", "2"), ("handoff_context", "-1"),
                             ("max_agents", "0"), ("max_agents", "-1"),
                             ("is_ghost", "2"), ("is_archived", "9"), ("id", "''")]:
            self.sql(self.board, f"UPDATE swimlanes SET {field}={value} WHERE name='Executing'")
            self.assertEqual(self.response("list", status=5)["error"], "invalid")
            self.sql(self.board, f"UPDATE swimlanes SET {field}=" +
                     {"id": "'other0'", "max_agents": "NULL", "is_ghost": "0",
                      "is_archived": "0"}.get(field, "1") + " WHERE name='Executing'")
        self.sql(self.board, "UPDATE swimlanes SET max_agents='1' WHERE name='Executing'")
        self.assertEqual(self.response("list", status=5)["error"], "schema")

    def test_ambiguous(self):
        self.sql(self.board, "UPDATE swimlanes SET name='Review' WHERE name='Executing'")
        self.assertEqual(self.response("diff", "Sample API", "Sample Web",
                                       status=3)["error"], "ambiguous")
        self.sql(self.index, "UPDATE projects SET name='Same'")
        self.assertEqual(self.response("inspect", "Same", status=3)["error"], "ambiguous")

    def test_schema_and_identity(self):
        self.sql(self.index, "UPDATE projects SET id='../escape' WHERE id='p0'")
        self.assertEqual(self.response("list", status=5)["error"], "invalid")
        self.sql(self.index, "DROP TABLE projects", "CREATE TABLE projects(id TEXT,name TEXT)")
        self.assertEqual(self.response("list", status=5)["error"], "schema")

    def test_project_filename_must_match_id_exactly(self):
        # On case-insensitive volumes P0.db would otherwise resolve to p0.db.
        self.sql(self.index, "UPDATE projects SET id='P0' WHERE id='p1'")
        self.assertEqual(self.response("inspect", "Sample Web", status=4)["error"],
                         "database")

    def test_view_cannot_impersonate_registry(self):
        self.sql(self.index, "ALTER TABLE projects RENAME TO registrations",
                 """CREATE VIEW projects AS SELECT CAST(id AS TEXT) AS id,
                    CAST(name AS TEXT) AS name, CAST(path AS TEXT) AS path FROM registrations""",
                 "CREATE TABLE pragma_table_list(schema, name, type)",
                 "INSERT INTO pragma_table_list VALUES ('main','projects','table')")
        self.assertEqual(self.response("list", status=5)["error"], "schema")

    def test_typed_snapshot(self):
        self.sql(self.index, "ALTER TABLE projects RENAME TO registrations",
                 "CREATE TABLE projects(id TEXT PRIMARY KEY, name TEXT, path TEXT, ssh_host TEXT)",
                 "INSERT INTO projects SELECT * FROM registrations")
        self.sql(self.board, "ALTER TABLE swimlanes RENAME TO original",
                 """CREATE TABLE swimlanes(id TEXT PRIMARY KEY, name TEXT, role TEXT,
                    auto_spawn INTEGER, handoff_context INTEGER, max_agents INTEGER,
                    is_ghost INTEGER, is_archived INTEGER, position INTEGER)""",
                 "INSERT INTO swimlanes SELECT * FROM original",
                 "UPDATE swimlanes SET role='' WHERE name='Executing'")
        self.assertEqual(self.invoke(CLI, "list"),
                         self.invoke(self.ruby, ROOT / "bin/kextra", "list"))

    def test_snapshots(self):
        for suffix in ["-wal", "-shm", "-journal"]:
            sidecar = Path(str(self.board) + suffix)
            sidecar.touch()
            self.assertEqual(self.response("list", status=4)["error"], "snapshot")
            sidecar.unlink()
        alias = self.home / "alias.db"
        os.link(self.board, alias)
        self.assertEqual(self.response("list", status=5)["error"], "invalid")
        alias.unlink()
        self.sql(self.board, "DROP TABLE swimlanes")
        self.assertEqual(self.response("list", status=5)["error"], "schema")
        moved = self.board.rename(self.home / "outside.db")
        self.assertEqual(self.response("list", status=4)["error"], "database")
        self.board.symlink_to(moved)
        self.assertEqual(self.response("list", status=5)["error"], "invalid")


    def local(self, value):
        path = self.home / "Sample API/kangentic.local.json"
        path.write_text(json.dumps(value))
        return path

    def config(self, value):
        path = self.home / "private.json"
        path.write_text(json.dumps(value))
        return path

    def preview(self, *args, status=0):
        return self.response(*args, status=status)["preview"][0]

    def test_copy_and_settings(self):
        args = ("copy", "Sample Web", "--board", "Sample API")
        self.local({"columns": [{"id": "work0", "maxAgents": None, "extra": "unused.invalid"}]})
        report = self.preview(*args)
        self.assertEqual(report["skipped"], ["In progress"])
        self.assertTrue(report["risks"])
        changes = report["changes"]
        self.assertEqual([c["target"] for c in changes], ["work0"] * 3)
        self.assertEqual([c["field"] for c in changes], ["autoSpawn", "handoffContext", "maxAgents"])
        self.assertEqual([c["proposed"] for c in changes], [True, True, 2])
        self.assertIsNone(changes[-1]["current"])
        ruby = self.invoke(self.ruby, "-r" + str(ROOT / "lib/extras"), "-e",
                           "a,b=Extras.boards(ENV.fetch('KANGENTIC_DATA'));"
                           "e=Extras::Edit.new(a);e.copy(b);Extras.finish([e])")
        for phrase in ["Skip Sample API / In progress", "autoSpawn: off -> on",
                       "handoffContext: off -> on", "maxAgents: unlimited -> 2"]:
            self.assertIn(phrase, ruby)
        direct = ("set", "--map", ROOT / "examples/board-groups.example.json",
                  "--group", "delivery", "--set", "maxAgents=3")
        self.assertEqual([r["changes"][0]["target"] for r in self.response(*direct)["preview"]],
                         ["other0", "other1"])
        self.assertIn("Executing / maxAgents: unlimited -> 3",
                      self.invoke(self.ruby, ROOT / "bin/kextra", *direct))
        self.response("copy", "Sample API", "--board", "Sample API", status=5)
        self.response("set", "--board", "Sample API", "--column", "review",
                      "--set", "maxAgents=1", status=3)
        self.response(*direct, "--column", "Review", status=2)
        self.response(*direct, "--set", "maxAgents=2", status=5)
        self.response("copy", "Sample Web", "--board", "Absent", status=3)
        self.sql(self.board, "UPDATE swimlanes SET name='review' WHERE id='work0'")
        self.assertFalse(self.preview(*args)["changes"])
        self.sql(self.board, "UPDATE swimlanes SET name='review' WHERE id='other0'")
        self.response(*args, status=3)

    def test_local_guard(self):
        args = ("configure", "--all")
        path = self.local({"columns": [{"id": "a"}, {"id": "a"}]})
        self.response(*args, status=3)
        path.write_text('{"other":[{"secret":"unused.invalid","secret":0}]}')
        self.assertEqual(self.response(*args, status=5)["error"], "duplicate")
        path.unlink()
        path.symlink_to(self.config({}))
        self.response(*args, status=5)

    def test_unselected_board_shares_destination(self):
        self.sql(self.index, "UPDATE projects SET path=(SELECT path FROM projects WHERE id='p0') WHERE id='p1'")
        self.response("prompts", "--board", "Sample API", status=5)

    def test_schema_rejects_positional_profiles_and_null_selections(self):
        for extra in [{"profiles": {"sample": [[], {}]}},
                      {"boards": {"Sample API": {"profile": None}}},
                      {"boards": {"Sample API": {"inventory": None}}},
                      {"groups": {"example": {"Sample API": ""}}}]:
            cfg = self.config(dict(version=1, **extra))
            self.response("configure", "--all", "--config", cfg, status=5)

    def test_inheritance(self):
        cfg = {"version": 1, "profiles": {
            "base": {"columns": {"Review": {"maxAgents": 8}}},
            "later": {"columns": {"Review": {"maxAgents": 4}}},
            "custom": {"parents": ["base", "later"], "columns": {"Review": {"maxAgents": 5}}}},
            "boards": {"Sample API": {"profile": "custom", "exceptions": {"Review": {"maxAgents": 7}}}},
            "groups": {"example": {"Sample API": "Review"}},
            "policy": {"Review": {"maxAgents": 6}}}
        args = ("audit", "--group", "example", "--template", "Sample Web", "--config", self.config(cfg))
        report = self.preview(*args, status=6)
        limit = report["changes"][-1]
        self.assertEqual(limit["proposed"], 7)
        self.assertEqual(limit["overridden"], ["template/p1", "profile/base", "profile/later", "profile/custom"])
        self.assertEqual(limit["source"], "exception")
        cfg["profiles"] = dict(reversed(list(cfg["profiles"].items())))
        self.config(dict(reversed(list(cfg.items()))))
        self.sql(self.board, "UPDATE swimlanes SET position=-position")
        self.assertEqual(report, self.preview(*args, status=6))
        for data, error in [({"version": 2}, "schema"),
                            ({"version": 1, "profiles": {"a": {"parents": ["b"]}}}, "parent"),
                            ({"version": 1, "profiles": {"a": {"parents": ["b"]},
                                                        "b": {"parents": ["a"]}}}, {"cycle": "a -> b -> a"})]:
            self.config(data)
            self.assertEqual(self.response(*args, status=5)["error"], error)

    def test_local_definitions(self):
        folder = self.home / ".config/kextra/layers"
        folder.mkdir(mode=0o700, parents=True)
        sample = json.loads((ROOT / "examples/review-notes.json").read_text())
        file = folder / "notes.json"
        file.write_text(json.dumps(sample))
        choices = self.response("definitions")["definitions"]
        self.assertEqual({c["id"] for c in choices if c["local"]}, {"review-notes"})
        args = ("configure", "--board", "Sample Web", "--layer", "review-notes")
        report = self.preview(*args)
        self.assertEqual(set(report["definitions"]), {"review-notes@1", "board-health@1"})
        self.assertEqual({c["target"] for c in report["changes"]},
                         {"kextra-board-health", "kextra-local-notes", "work1"})
        self.assertEqual(self.preview(*args, "--layer", "board-health"), report)
        self.assertEqual(self.preview(*args[:3], "--layer", "board-health", *args[3:]), report)
        self.assertEqual(self.preview(*args[:3], "--layer", "board-health"),
                         self.preview("prompts", "--board", "Sample Web"))
        self.local({"prompts": [{"id": "kextra-local-notes", "message": "keep me"}]})
        self.response("configure", "--board", "Sample API", *args[3:], status=5)
        self.local({})
        other = folder / "extra.json"
        other.write_text(json.dumps(dict(sample, id="other", operations=sample["operations"][:1])))
        self.response(*args, "--layer", "other", status=5)
        other.write_text(json.dumps(dict(sample, id="other", requires=["review-notes@1"])))
        for invalid in [dict(sample, requires=["other@1"]), dict(sample, requires=["missing@1"]),
                        dict(sample, requires=["board-health@2"]), dict(sample, format=2),
                        dict(sample, operations=[{"op": "plannotator", "approved": True}]),
                        dict(sample, operations=[{"op": "execute"}]), dict(sample, trusted=True),
                        dict(sample, operations=[dict(sample["operations"][0], value=0)])]:
            file.write_text(json.dumps(invalid))
            self.response("definitions", status=5)
        file.write_text(json.dumps(dict(sample, id="board-health")))
        self.response("definitions", status=3)
        file.write_text('{"id":"one","id":"two"}')
        self.response("definitions", status=5)
        file.unlink()
        file.symlink_to(other)
        self.response("definitions", status=5)

    def test_health(self):
        args = ("prompts", "--board", "Sample API")
        self.local({"prompts": [{"starter": "unused.invalid"}]})
        change = self.preview(*args)["changes"][0]
        self.assertFalse(change["present"])
        prompt = change["proposed"]
        self.assertIn("Add " + prompt["name"], self.invoke(self.ruby, ROOT / "bin/kextra", *args))
        self.local({"prompts": [dict(prompt, extra="unused.invalid")]})
        self.assertFalse(self.preview(*args)["changes"])
        title, body = (ROOT / "prompts/board-health.md").read_text().split("\n", 1)
        self.assertEqual(prompt["name"], title.removeprefix("# ").strip())
        self.assertEqual(prompt["message"], body.strip())
        old = dict(prompt, message=body.strip().rsplit("\n", 1)[0])
        for clause in ("restart the full live board review", "under 120 words", "under 250 words",
                       "inline fallback", "Reuse unchanged pending reviews", "Honor stop requests",
                       "immediately reassess the whole board", "Never extend approval",
                       "no turn text", "skipped alternative rule", "reviewed SHA drift",
                       "failed card attachment", "downstream card", "obsolete owner wait"):
            self.assertIn(clause, body)
        self.local({"prompts": [old]})
        self.assertEqual(self.preview(*args)["changes"][0]["current"], old)
        for entries, code in [([old, old], 3), ([dict(old, starter=True)], 5),
                              ([dict(old, id="other")], 5), ([None], 5)]:
            self.local({"prompts": entries})
            self.response(*args, status=code)
        self.local({})
        legacy = self.home / "Sample API/.kangentic"
        legacy.mkdir()
        (legacy / "config.json").write_text('{"boardPrompts":[]}')
        self.assertEqual(self.response(*args, status=5)["error"], "legacy")

    def test_mixed_profiles_and_independent_layer(self):
        cfg = {"version": 1,
               "profiles": {"one": {"columns": {"Review": {"maxAgents": 3}}},
                            "two": {"columns": {"Review": {"maxAgents": 4}}}},
               "boards": {"Sample API": {"profile": "one", "aliases": {"Code Review": ["Review"]}},
                          "Sample Web": {"profile": "two", "aliases": {"Code Review": ["Review"],
                                                                     "Executing": ["In progress"]}}}}
        args = ("configure", "--config", self.config(cfg))
        reports = self.response(*args, "--all")["preview"]
        self.assertEqual([p["changes"][0]["proposed"] for p in reports], [3, 4])
        for db in [self.board, self.data / "projects/p1.db"]:
            self.sql(db, """INSERT INTO swimlanes VALUES
                ('a','Planning',NULL,0,0,NULL,0,0,5),('b','Testing',NULL,0,0,NULL,0,0,6),
                ('c','PR Review',NULL,0,0,NULL,0,0,7),('d','Merge',NULL,0,0,NULL,0,0,8)""")
        for names in [("--all",), ("--board", "Sample Web")]:
            reports = self.response(*args, *names, "--layer", "with-plannotator-approvals",
                                    status=6)["preview"]
            self.assertEqual(len(reports), 2 if names[0] == "--all" else 1)
            self.assertEqual(reports[-1]["stages"]["Executing"], "other1")
            self.assertTrue(all(c["field"] != "model" for p in reports for c in p["changes"]))

    def test_workflow(self):
        base = ("configure", "--board", "Sample API")
        self.assertEqual(self.preview(*base)["changes"], [])
        self.response(*base, "--preset", "astra-delivery@2", status=5)
        preset = (*base, "--preset", "astra-delivery@1")
        self.response(*preset, status=3)
        self.sql(self.board, """INSERT INTO swimlanes VALUES
            ('p','Draft','planning',0,0,NULL,0,0,4),
            ('t','Testing',NULL,0,0,NULL,0,0,5),
            ('r','PR Review',NULL,0,0,NULL,0,0,6),
            ('m','Merge',NULL,0,0,NULL,0,0,7)""")
        dest = {"aliases": {"Code Review": ["Review"]}}
        cfg = {"version": 1, "boards": {"Sample API": dest}}
        opts = ("--config", self.config(cfg))
        native = self.preview(*preset, *opts, status=6)
        self.assertIn("unsupported model", native["blockers"])
        self.assertEqual(native["stages"]["Planning"], "p")
        self.assertEqual(native["stages"]["Code Review"], "work0")
        self.assertIn("native", [c["proposed"] for c in native["changes"] if c["field"] == "wait"])
        rows = {v: {} for v in native["stages"].values()}
        rows["p"] = {"permissions": "read-only", "firstMessage": "unused.invalid"}
        inv = dict(columns=rows, capabilities=native["prerequisites"], locked=False,
                   board_id="p0", account="sample", repository="sample/project", branch="topic")
        dest["inventory"] = inv
        self.config(cfg)
        args = (*preset, *opts, "--layer", "with-plannotator-approvals")
        report = self.preview(*args, status=6)
        self.assertEqual(report, self.preview(*args, status=6))
        self.assertIn("review unmanaged Planning firstMessage", report["blockers"])
        local = {}
        for change in report["changes"]:
            target, key, value = (change[k] for k in ("target", "field", "proposed"))
            self.assertNotEqual(key, "permissions")
            if key in ("maxAgents", "autoSpawn"):
                local.setdefault(target, {"id": target})[key] = value
            else:
                rows[target][key] = rows[target].get(key, "") + value
        for target in ["p", "other0", "work0", "t", "r", "m"]:
            self.assertEqual(rows[target]["model"], "gpt-6.3-astra")
            self.assertEqual(rows[target]["agent"], "codex")
            self.assertTrue(local.get(target, {"autoSpawn": target == "other0"})["autoSpawn"])
        self.assertEqual(local["m"]["maxAgents"], 1)
        self.assertEqual(rows["t"]["next"], "r")
        self.assertEqual(rows["t"]["wait"], "none")
        self.assertEqual(rows["r"]["wait"], "plannotator")
        self.assertEqual(rows["p"]["wait"], "plannotator")
        spec = json.loads((ROOT / "core/presets/astra-delivery.json").read_text())
        for stage, instruction in spec["instructions"].items():
            row = rows[report["stages"][stage]]
            self.assertIn(instruction, row["entryPrompt"])
            for field in ("entryPrompt", "firstMessage", "turnEnd", "revision", "recovery", "handoff"):
                self.assertEqual(row[field].count(f"prompts v2 / {stage} / {field}"), 1)
                self.assertEqual(row[field].count("<!-- kextra:begin -->"), 1)
            self.assertIn("Do not start work", row["firstMessage"])
        self.assertIn("without turn text", rows["p"]["recovery"])
        self.assertIn("clickable link", rows["p"]["turnEnd"])
        self.assertIn("without owner wait", rows["t"]["turnEnd"])
        self.assertIn("guided diff", rows["r"]["entryPrompt"])
        self.assertEqual(rows["r"]["changes"], "other0")
        self.local({"columns": list(local.values())})
        inv["capabilities"] = report["prerequisites"]
        self.config(cfg)
        self.assertFalse(self.preview(*args, status=6)["changes"])
        rows["first"]["turnEnd"] = "unused.invalid"
        rows["last"]["handoff"] = "unused.invalid"
        rows["p"]["agent"] = "other"
        self.config(cfg)
        layer = self.preview(*base, *opts, "--layer", "with-plannotator-approvals", status=6)
        for reason in ["review endpoint To Do turnEnd", "review endpoint Done handoff",
                       "Verify Codex Planning agent"]:
            self.assertIn(reason, layer["blockers"])
        rows["t"].update(wait="native", next="m")
        inv["locked"] = True
        dest["exceptions"] = {"Merge": {"maxAgents": 2}}
        self.config(cfg)
        blocked = self.preview(*args, status=6)["blockers"]
        for reason in ["conflicting route Testing", "conflicting wait Testing",
                       "policy violation m maxAgents", "Locked route"]:
            self.assertTrue(any(reason in b for b in blocked))
        for field, unsafe in [("board_id", "other"), ("branch", "refs/heads/main"),
                              ("repository", "../else"), ("account", "-unsafe")]:
            self.config(dict(cfg, boards={"Sample API": dict(dest, inventory=dict(inv, **{field: unsafe}))}))
            self.response(*args, status=5)
        dest["aliases"]["Testing"] = ["Review"]
        self.config(cfg)
        self.response(*args, status=5)

    def test_schemas(self):
        preset = json.loads((ROOT / "core/presets/astra-delivery.json").read_text())
        self.assertEqual((preset["name"], preset["version"]), ("astra-delivery", 1))
        self.assertEqual(preset["route"][4:6], ["Testing", "PR Review"])
        if VALIDATOR:
            definitions = json.loads((ROOT / "core/definition-v1.schema.json").read_text())
            Draft202012Validator.check_schema(definitions)
            for path in [*sorted((ROOT / "core/definitions").glob("*.json")), ROOT / "examples/review-notes.json"]:
                Draft202012Validator(definitions).validate(json.loads(path.read_text()))
            for schema_file, value in [
                ("core/config-v1.schema.json", {"version": 1, "profiles": {"sample": {}}}),
                ("core/presets/v1.schema.json", json.loads((ROOT / "core/presets/astra-delivery.json").read_text()))]:
                schema = json.loads((ROOT / schema_file).read_text())
                Draft202012Validator.check_schema(schema)
                validator = Draft202012Validator(schema)
                validator.validate(value)
                self.assertFalse(validator.is_valid(dict(value, version=2)))


if __name__ == "__main__":
    run = unittest.main(argv=sys.argv[:1], exit=False)
    sys.exit(not run.result.wasSuccessful() or bool(run.result.skipped))
