"""Run with the built binary path and optionally --validate for JSON Schema checks."""
import json
import os
from pathlib import Path
import sqlite3
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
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
        self.home = Path(tmp.name)
        self.data = self.home / "data"
        self.index = self.data / "index.db"
        self.board = self.data / "projects/p0.db"
        ruby = subprocess.check_output(["ruby", "-e", "print RbConfig.ruby"], text=True)
        self.env = dict(HOME=str(self.home), KANGENTIC_DATA=str(self.data),
                        PATH=str(Path(ruby).parent) + os.pathsep + os.environ["PATH"])
        subprocess.run([ruby, "-r./test/boards", "-e",
                        "include SyntheticBoards; build_boards(ENV.fetch('HOME'))"],
                       cwd=ROOT, env=self.env, check=True, stdin=subprocess.DEVNULL)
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
                for p in [self.data, *self.data.rglob("*")]}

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
        self.assertEqual([c["name"] for c in help_data["commands"]], ["list", "inspect", "diff"])
        self.assertIn("--data", help_data["options"])
        self.assertEqual(self.response("list", "--bad", status=2)["error"], "usage")
        self.assertEqual(self.response("list", "--all", "--board", "Sample API",
                                       status=2)["error"], "usage")
        self.assertEqual(self.response("inspect", "sample api", status=3)["error"], "missing")
        self.env["KANGENTIC_DATA"] = str(self.home / "absent")
        self.assertEqual(self.response("list", status=4)["error"], "database")
        self.data = self.data.rename(self.home / "test ?#%")
        self.response("--data", "~/test ?#%", "list")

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


if __name__ == "__main__":
    unittest.main(argv=sys.argv[:1])
