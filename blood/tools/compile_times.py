"""Compile times, Blood against cargo: python3 -I tools/compile_times.py
Every cold build runs in its own fresh temporary copy, which is left in place."""
import os, shutil, subprocess, tempfile, time

PACKAGE = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
REPO = os.path.dirname(PACKAGE)
TMP = tempfile.mkdtemp(prefix="compile-times-")


def copy(name, source, parts):
    to = os.path.join(TMP, name)
    os.makedirs(to)
    for part in parts:
        path = os.path.join(source, part)
        (shutil.copytree if os.path.isdir(path) else shutil.copy)(path, os.path.join(to, part))
    return to


def timed(label, cwd, *command):
    # Blood keeps a per-user object cache under HOME; each series gets its own, so that "cold" is cold.
    env = dict(os.environ)
    if command[0] == "blood":
        env.update(HOME=cwd, XDG_CACHE_HOME=os.path.join(cwd, ".cache"), BLOOD_OBJ_CACHE=os.path.join(cwd, ".cache/obj"))
    start = time.perf_counter()
    r = subprocess.run(command, cwd=cwd, capture_output=True, text=True, env=env)
    print(f"{label:46} {time.perf_counter() - start:6.2f} s" + ("" if r.returncode == 0 else f"  FAILED {r.stderr[-300:]}"), flush=True)


def edit(path, old, new):
    with open(path) as f:
        text = f.read()
    assert text.count(old) >= 1, (path, old)
    with open(path, "w") as f:
        f.write(text.replace(old, new, 1))


def blood(name):
    return copy(name, PACKAGE, ["core", "ir", "syntax", "cli", "package.blood"])


def cargo(name):
    return copy(name, REPO, ["Cargo.toml", "Cargo.lock", "crates", "conformance"])


def series(label, make, command, edits):
    at = make(label.replace(" ", "-"))
    timed(label + ", cold", at, *command)
    timed(label + ", no change", at, *command)
    for i, (path, old, new) in enumerate(edits):
        edit(os.path.join(at, path), old, new)
        timed(f"{label}, one-line change {i + 1}", at, *command)


B = [("syntax/expressions.blood", "Unterminated block", "Unterminated  block"), ("syntax/parser.blood", "if p.depth > p.max_depth {", "if p.depth >= p.max_depth + 1 {")]
R = [("crates/telos-syntax/src/parser.rs", "Unterminated block", "Unterminated  block"), ("crates/telos-syntax/src/parser.rs", "if self.depth > self.max_depth {", "if self.depth >= self.max_depth + 1 {")]
example = ["-q", "--offline", "-p", "telos-syntax", "--example", "dump"]
series("blood check", blood, ["blood", "check"], B)
series("cargo check", cargo, ["cargo", "check", *example], R)
series("blood build --dev", blood, ["blood", "build", "--dev", "telos.dump.main", "-o", "d"], B)
series("cargo build", cargo, ["cargo", "build", *example], R)
series("blood build (release)", blood, ["blood", "build", "telos.dump.main", "-o", "d"], B)
series("cargo build --release", cargo, ["cargo", "build", "--release", *example], R)
print("copies in", TMP)
