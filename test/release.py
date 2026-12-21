"""Build twice from clean targets and exercise both extracted candidates."""
import hashlib
import io
import os
from pathlib import Path
import re
import subprocess
import sys
import tarfile
import tempfile

ROOT = Path(__file__).resolve().parents[1]
TARGET = ROOT / "target"
PRIVATE = re.compile(rb"/(?:Users|home)/|\\Users\\|[-]{5}BEGIN [^\n]{0,40}PRIVATE KEY|"
                     rb"github[_]pat_|gh[pousr]_[A-Za-z0-9]{20}|xox[baprs]-|(?:AKIA|ASIA)[A-Z0-9]{16}|"
                     rb"(?i:https?://[^/\s]+@|[?&](?:token|password|api_key)=[^\s&]+)")
BINARY = "bin/kextra-rs"


def build(work, host):
    target = work / "build"
    paths = [target, ROOT, Path(os.environ.get("CARGO_HOME", Path.home() / ".cargo")), Path.home()]
    flags = [f"--remap-path-prefix={p}=/build/input{i}" for i, p in enumerate(paths)]
    env = dict(os.environ, CARGO_INCREMENTAL="0", SOURCE_DATE_EPOCH="0",
               CARGO_ENCODED_RUSTFLAGS="\x1f".join(reversed(flags)))
    subprocess.run(["cargo", "build", "--quiet", "--locked", "--release", "--target", host,
                    "--target-dir", target], env=env, cwd=ROOT, check=True)
    binary = target / host / "release/kextra"
    archive = work / "candidate.tar"
    assets = {BINARY: binary}
    # Source package inputs come only from tracked public runtime resources.
    files = subprocess.check_output([
        "git", "ls-files", "-z", "--", "README.md", "DESIGN.md", "LICENSE", "bin/kextra",
        "lib/*.rb", "docs/*.md", "examples/*.json", "prompts/board-health.md",
        "cli/*.schema.json", "core/*.schema.json", "core/definitions/*.json",
        "core/presets/*.json", "skills/*/SKILL.md",
    ], cwd=ROOT)
    for name in files.decode().split("\0"):
        if name:
            assets[name] = ROOT / name
    with tarfile.open(archive, "w", format=tarfile.USTAR_FORMAT) as out:
        for name, path in sorted(assets.items()):
            if path.is_symlink() or not path.is_file():
                raise ValueError("unexpected asset type")
            data = path.read_bytes()
            if PRIVATE.search(name.encode()) or PRIVATE.search(data) or any(
                    os.fsencode(p) in data for p in paths):
                raise ValueError(f"private material in {name}")
            info = tarfile.TarInfo(name)
            info.mode = 0o755 if name.startswith("bin/") else 0o644
            info.size = len(data)
            out.addfile(info, io.BytesIO(data))
    install = work / "install"
    with tarfile.open(archive) as package:
        if package.getnames() != sorted(assets) or any(
                not entry.isfile() or entry.uid or entry.gid or entry.mtime
                or entry.uname or entry.gname for entry in package):
            raise ValueError("unexpected package metadata")
        package.extractall(install, filter="data")
    for name, path in assets.items():
        if (install / name).read_bytes() != path.read_bytes():
            raise ValueError("asset mismatch")
    print("Package members", *sorted(assets), flush=True)
    if not os.access(install / BINARY, os.X_OK) or not os.access(install / "bin/kextra", os.X_OK):
        raise ValueError("missing entry point")
    for suite in ("contract.py", "mcp.py"):
        subprocess.run([sys.executable, ROOT / "test" / suite, install / BINARY, "--validate"],
                       check=True, cwd=install, env=dict(os.environ, KEXTRA_PACKAGE=str(install)))
    return [hashlib.sha256(p.read_bytes()).hexdigest() for p in (binary, archive)]


def clean_head():
    if subprocess.check_output(["git", "status", "--porcelain"], cwd=ROOT):
        raise SystemExit("candidate requires a clean source tree")
    return subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=ROOT, text=True).strip()


def main():
    head = clean_head()
    print("Source revision", head, flush=True)
    rust = subprocess.check_output(["rustc", "-vV"], text=True)
    host = re.search(r"^host: (\S+)$", rust, re.M)[1]
    if "release: 1.99.0\n" not in rust:
        raise SystemExit("use Rust 1.99.0")
    print(rust, flush=True)
    TARGET.mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory(dir=TARGET) as a, tempfile.TemporaryDirectory(dir=TARGET) as b:
        first = build(Path(a), host)
        second = build(Path(b), host)
        print("SHA-256 (binary, archive)", first, second)
        if head != clean_head():
            raise SystemExit("source revision changed")
        if first != second:
            raise SystemExit("builds differ")
        (Path(a) / "candidate.tar").replace(TARGET / "candidate.tar")


if __name__ == "__main__":
    main()
