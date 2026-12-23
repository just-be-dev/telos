#!/usr/bin/env -S python3 -I
"""Compare the port's `telos` with Rust's: the bytes of standard output and standard error, and the exit status.

    blood build telos.main -o out/telos          # and `cargo build --release --locked -p telos-cli`
    python3 -I tools/parity_cli.py [--show N] [PART [FILE...]]

The parts, all of them by default:

    lines       command lines and usage errors, help and the version, arguments that are not UTF-8
    scenarios   what crates/telos-cli/tests/cli.rs runs: its fixtures, literals, answers and modules
    files       how check, run, inspect and compile find a file and its modules: links, folders, odd names, bytes that are not
                UTF-8, no permission (as `nobody` when this runs as root), standard input as FILE
    streams     closed and full outputs, a closed pipe, a closed or odd standard input
    literals    [--count N] generated and damaged literals, read and written by an entry and as answers
    entries     [FILE...] every entry of every .telos file in test, std, examples, bench and conformance, with arguments that
                fit and ones that do not; requests are answered by a script made while Rust runs, with refused answers, up to
                the end of the input. One run in four is from the artifact, written by either side
    artifacts   [--count N] artifacts damaged, cut and of other versions

`--seed S` changes what is generated. What differs on purpose (differences/cli.md) is told apart by `same`, or not
generated; the tests of cli/*_tests.blood cover it. A run that takes 10 seconds is left out if it does so on both sides.
"""
import argparse, collections, glob, json, os, random, re, shutil, stat, subprocess, sys, tempfile
from concurrent.futures import ThreadPoolExecutor

HERE = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
ROOT = os.path.dirname(HERE)
RUST = os.path.join(ROOT, "target/release/telos")
BLOOD = os.path.join(HERE, "out/telos")
FIXTURES = os.path.join(ROOT, "crates/telos-cli/tests/fixtures")
sys.path.insert(0, os.path.join(HERE, "tools"))
from parity_compile import exceptions
SECONDS = 10
# Both sides print a requirement error at its declaration (differences/messages.md).
os.environ["TELOS_AS_RUST"] = "1"
# What the port's usage text adds, and what Rust's has there (differences/cli.md).
NEW = [(a.encode(), b.encode()) for a, b in (
    (" [--watch]", ""), (" [--standalone]", ""), (" [--host NAME=EFFECT,...]...", ""),
    ("       telos test [-k TEXT] [--update] [PATH...]\n       telos repl [-e EXPR | --type EXPR]...\n", ""),
    (" --watch stays and\n       checks a FILE again when it, or a module it imports, is saved.\n", "\n"),
    ("""       --standalone writes one executable file instead, that runs FILE's main with
       its command line; PATH is then by default FILE without its extension. main
       takes a List<String>, returns the Output of std/cli and requires no effect.
""", ""),
    ("""       With --host NAME=EFFECT,... for each host and the effects it provides, print
       where each entry can run instead, and what the other hosts lack.
""", ""),
    ("""test   Find the test files in each PATH (default: the working directory) and run
       their suites (std/test). -k runs the cases with TEXT in `SUITE > CASE`.
       --update rewrites a file's `// expect-error` comments to the errors it gives,
       and saves the snapshots it compares with.
repl   Evaluate expressions and keep definitions, in the terminal. -e evaluates
       EXPR and --type shows its type, in the order given, and then it ends.
""", ""),
    ("""needs
      formatting; inspect --host: an entry fits no host; test: a case failed
""", "needs formatting\n"),
    ("run, repl: ", "run: "))]


def limit():
    import resource
    resource.setrlimit(resource.RLIMIT_AS, (4 << 30, 4 << 30))
    resource.setrlimit(resource.RLIMIT_CORE, (0, 0))


def run(binary, args, stdin=b"", cwd=None, **more):
    """Standard output, standard error and the status; the status is None after `SECONDS`."""
    try:
        r = subprocess.run([binary, *args], cwd=cwd, input=stdin, capture_output=True, timeout=SECONDS, preexec_fn=limit, **more)
        return r.stdout, r.stderr, r.returncode
    except subprocess.TimeoutExpired:
        return b"", b"", None


def without_new(text):
    """The usage text `text` without the port's own commands and flags."""
    if b"usage: telos check" not in text: return text
    for new, old in NEW: text = text.replace(new, old)
    return text


LINKED = re.compile(r"(\w+)@([\w/]+)")


def same(rust, blood, ids=()):
    """Whether both printed the same, but for two kinds of names Rust gets wrong: an address in a string, which it takes for
    a linked name, and linked names in what it says of an artifact and in refused answers (differences/cli.md)."""
    blood = without_new(blood[0]), without_new(blood[1]), blood[2]
    if rust == blood: return True
    if (rust[0].replace(b"telos_embed::Program::load", b"embed.Program.load"), rust[2]) != (blood[0], blood[2]): return False
    # `ledger.Line.Open` instead of `Line@ledger.Open` among the ways to write an ambiguous constructor.
    choices = lambda text: re.sub(r"^.* is ambiguous: write .*$", lambda l: re.sub(r"(\w+)@([\w/]+)(?=\.[A-Z])", r"\2.\1", l[0]), text, flags=re.M)
    spelled = lambda text: LINKED.sub(lambda m: m[2].rsplit("/", 1)[-1] + "." + m[1], choices(text))
    r, b = (side[1].decode(errors="surrogateescape") for side in (rust, blood))
    return spelled(r) == spelled(b) and not any(m[2] in ids for m in LINKED.finditer(re.sub(r'"(?:[^"\\]|\\.)*"', "", b)))


class Tally:
    def __init__(self, show): self.count, self.wrong, self.show = collections.Counter(), 0, show

    def compare(self, part, what, rust, blood, ids=()):
        if rust[2] is None and blood[2] is None:
            self.count[part + ": too long on both sides"] += 1
            return
        self.count[part] += 1
        self.count[f"{part}: status {rust[2]}"] += 1
        if same(rust, blood, ids):
            self.count[part + ": but for a name"] += rust[1] != without_new(blood[1])
            return
        self.wrong += 1
        if self.wrong <= self.show:
            print(f"=== {part}: {what}")
            for side, (out, err, status) in (("rust", rust), ("blood", blood)): print(f"--- {side} {status}\n{out.decode(errors='replace')[:1500]}--- stderr\n{err.decode(errors='replace')[:1500]}")


# --- command lines ------------------------------------------------------------------------------------------------------

LINES = [[], ["build"], [""], ["help"], ["--help"], ["-h"], ["help", "x"], ["--version"], ["-V"], ["--version", "--x"], ["-v"], ["version"], ["Check"], ["check"], ["check", "--fast", "a"], ["check", "-", "-"], ["check", "--"], ["check", "--types"],
    ["run"], ["run", "--entry"], ["run", "--entry="], ["run", "--entry=", "a"], ["run", "--entry", ""], ["run", "--entry", "", "p.telos"], ["run", "--grant"], ["run", "--grant=", "a"], ["run", "--grant", "", "a"], ["run", "--grant", "A", "-"], ["run", "-x", "a"], ["run", "--"], ["run", "--", "--entry"],
    ["run", "--entry", "f"], ["run", "--entries", "a"], ["run", "--entry", "--grant", "a"], ["run", "--grant=A", "--", "-"], ["run", "--entry=a", "--entry=add", "p.telos", "1", "2"], ["run", "--entry", "add", "--", "p.telos", "--", "2"], ["run", "p.telos", "--entry", "add"],
    ["run", "--entry", "add", "p.telos", "-7", "--entry"], ["run", "--entry", "neg", "p.telos", "-7"], ["run", "p.telos", "1"], ["run", "p.telos", ""], ["run", "-", "6"],
    ["compile"], ["compile", "a", "b"], ["compile", "--out"], ["compile", "-o"], ["compile", "--out=", "a"], ["compile", "--out", "", "a"], ["compile", "--fast", "a"], ["compile", "-"], ["compile", "a.telosc"], ["compile", "-o=x", "a"], ["compile", "p.telos", "--out", "p.telos"], ["compile", ".."], ["compile", ""],
    ["compile", "--out", "x", "--out", "y", "p.telos"], ["compile", "--", "-o"], ["compile", "p.telos", "-o", "no/such/x"], ["compile", "p.telos", "-o", "."], ["compile", "p.telos", "-o", "/dev/full"], ["compile", "p.telos", "-o", "/dev/null"], ["compile", "p.telos", "-o", "-"], ["compile", "-", "-o", "out.telosc"],
    ["compile", "p.telos"], ["compile", "p"], ["compile", "./p.telos"], ["compile", ".p"], ["compile", "a.b/p"], ["compile", "p.x.telos"], ["compile", "p.telosc"], ["compile", "-o", "ro", "p.telos"], ["compile", "-o", "to-out", "p.telos"],
    ["inspect"], ["inspect", "--entry"], ["inspect", "--entry="], ["inspect", "--entry", "", "a"], ["inspect", "a", "b"], ["inspect", "-q"], ["inspect", "--", "-q"], ["inspect", "p.telos"], ["inspect", "p.telos", "--entry", "add"], ["inspect", "--entry", "nope", "p.telos"], ["inspect", "-"], ["inspect", "p.telos", "--entry"],
    ["bind"], ["fmt"], ["fmt", "p.telos"], ["bind", "--target=outline", "--out", "gen", "p.telos"], ["bind", "a", "b"], ["check", "p.telos", "--types", "-", "--", "bad.telos"], ["check", "--allow-incomplete", "p.telos", "nope.telos"],
    [b"\xff"], [b"a'\"\\\n\t\r\0"[:7] + b"\x1b\x7f\xff"], [b"check", b"\xc3\xa9\xc3"], ["check", "p.telos", b"\xf0\x9f"], ["run", "--entry", "echo", "p.telos", b'"\xff"'], [b"\xed\xa0\x80"], ["help", b"\xc0\x80"]]
PURE = "error NotFound(key: String)\nfn main() -> Int { 42 }\nfn add(a: Int, b: Int) -> Int { a + b }\nfn neg(n: Int) -> Int { -n }\nfn echo(s: String) -> String { s }\n"


def world(folder):
    def put(name, data, mode=0o644):
        path = os.path.join(folder, name)
        os.makedirs(os.path.dirname(path), exist_ok=True)
        with open(path, "wb") as f: f.write(data if isinstance(data, bytes) else data.encode())
        os.chmod(path, mode)
    for name in ("p.telos", "p", ".p", "a.b/p", "p.x.telos", "p.telosc"): put(name, PURE)
    put("bad.telos", "fn main() { nope }\n"); put("ro", "old", 0o444); put("out", "old and longer than the artifact" * 100); os.symlink("out", os.path.join(folder, "to-out"))


def snapshot(folder):
    out = {}
    for base, folders, files in os.walk(folder):
        for n in folders + files:
            p = os.path.join(base, n)
            m = os.lstat(p).st_mode
            out[os.path.relpath(p, folder)] = (oct(m), os.readlink(p) if stat.S_ISLNK(m) else open(p, "rb").read() if stat.S_ISREG(m) else b"")
    return out


def lines(o, tally, tmp):
    for args in LINES:
        seen = []
        for binary in (RUST, BLOOD):
            folder = os.path.join(tmp, "world")
            shutil.rmtree(folder, ignore_errors=True)
            world(folder)
            out, err, status = run(binary, args, b"fn main(n: Int) -> Int { n * 7 }\n", folder)
            seen.append((out, err + "".join(f"file {k} {m} {hash(data)}\n" for k, (m, data) in sorted(snapshot(folder).items())).encode(), status))
        tally.compare("lines", args, seen[0], seen[1])


# --- the scenarios of tests/cli.rs ---------------------------------------------------------------------------------------

BIG = "123456789012345678901234567890"
TREE = "Node(Leaf(1), Node(Leaf(2), Leaf(3)))"
GRANT = lambda *g: [x for e in g for x in ("--grant", e)]
# Arguments, or (arguments, standard input); in FIXTURES unless the first word is a folder in `@`.
SCENARIOS = [["check", "effects.telos"], ["check", "--types", "effects.telos"], ["check", "rejected.telos"], ["check", "syntax.telos"], ["check", "missing.telos"], ["check", "incomplete.telos"], ["check", "--allow-incomplete", "incomplete.telos"],
    ["check", "--allow-incomplete", "incomplete.telos", "rejected.telos"], ["check", "pure.telos", "incomplete.telos"], (["check", "-"], "fn main() -> Int { nope }\n"),
    ["run", "pure.telos"], ["run", "--entry", "add", "pure.telos", BIG, "-1"], ["run", "--entry=negate", "pure.telos", "true"], ["run", "--entry", "echo", "pure.telos", '"a \\"b\\""'], ["run", "--entry", "swap", "pure.telos", '(1, "a")', "Some(None)"],
    (["run", "-", "6"], "fn main(n: Int) -> Int { n * 7 }\n"), ["run", "--entry", "find", "pure.telos", '"a"'], ["run", "--entry", "find", "pure.telos", '"b"'], ["run", "--entry", "deep", "pure.telos", "0"], ["run", "--entry", "nope", "pure.telos"], ["run", "--entry", "add", "pure.telos", "1"],
    ["run", "--entry", "add", "pure.telos", "1", '"x"'], ["run", "--entry", "echo", "pure.telos", "hello"], ["run", "effects.telos"], (["run", "--grant", "Ask", "--entry", "ask", "effects.telos"], "41\n"), (["run", "--grant=Console", "host.telos", "2"], '40\n"x"\nnope\n2\n()\n'),
    (["run", "--grant=Console", "host.telos", "2"], "40\n"), (["run", "--grant=Console", "host.telos", "2"], '40\r\n2\r\r\n()'), (["run", "--grant=Console", "host.telos", "2"], "\n\n40\n// x\n2 // x\n()\n"),
    ["run", "--entry", "mean", "loops.telos", "[1.5, 2.5, -1.0]"], ["run", "--entry", "halves", "loops.telos", "[7, -7, 0]"], ["run", "--entry", "halves", "loops.telos", "[1, 2.0]"], (["run", *GRANT("Console"), "--entry", "approved", "loops.telos", "[1, 2, 3, 4]"], "true\ntrue\nfalse\n"),
    ["run", "--entry", "ask", "effects.telos"], ["run", "--grant", "Nope", "host.telos", "1"], ["run", "--grant", "Ask", "-"], ["run", "rejected.telos"], ["run", "syntax.telos"], ["run", "incomplete.telos"], ["run", "requires.telos"], (["run", *GRANT("Approval"), "--entry", "review", "requires.telos", '"ok"'], "true\n"), ["run", "missing.telos"],
    *(["run", "--entry", e, "data.telos", *a] for e, *a in (("area", "Circle(2.0)"), ("area", "Rect(2.0, 1.5)"), ("shift", "{ y: 5, x: 1 }", "Some(9)"), ("shift", "{ x: 1, y: 5 }", "None"), ("door", "Door.Open"), ("door", "Closed"), ("leaves", TREE), ("area", "Circle(2)"), ("area", "Rect(2.0)"), ("area", "Leaf(1)"),
        ("shift", "{ x: 1 }", "None"), ("shift", "{ x: 1, y: 2 }", "3"), ("door", "Valve.Open"), ("leaves", 'Node(Leaf(1), Leaf("x"))'), ("door", "Open"), ("echo", '"say \\"hi\\"\\n\\t\\\\ \\{ok}"'), ("same", "100000000000000000000000.0"), ("same", "0.30000000000000004"), ("same", "-0.0"), ("same", "0.000001"))),
    (["run", *GRANT("Ask"), "--entry", "survey", "data.telos"], 'Dot(1)\nRect(2.0, 3.0)\n{ x: 3, y: 4 }\nSome({ x: 3, y: 4 })\nErr(Busy)\nErr(Down("x"))\nErr(Down(7))\n'),
    *(["@examples/modules", c, f] for f in ("counter/main.telos", "shapes/main.telos", "plugin-loading.telos") for c in ("run", "check")), *(["@examples/modules/counter", c, f] for f in ("main.telos", "./main.telos") for c in ("run", "check")),
    *((["@modules", "run", *GRANT(g), "main.telos"], "41\n") for g in ("io.Ask", "Ask@io", "Ask", "Ask@main", "main.Ask", "", "@", ".Ask", "io.")), (["@modules", "run", *GRANT("a/util.Log", "b/util.Log"), "--entry", "logged", "main.telos"], "1\n2\n"), *(["@modules", "run", *GRANT(*g), "--entry", "logged", "main.telos"] for g in (["util.Log"], ["a/util.Log"], [])), ["@modules", "run", "main.telos"],
    (["run", "-"], "import data_lib\nfn main() { data_lib.x() }\n"), (["run", "-"], "import std/iterate\nfn main() { iterate.sum([1, 2, 3]) }\n"), (["check", "-"], "import std/extra\nfn main() { extra.x() }\n"),
    *(["inspect", f] for f in ("inventory/main.telos", "same-name/main.telos", "../../../../examples/checkers/checkers.telos", "rejected.telos", "syntax.telos", "incomplete.telos", "missing.telos")), ["inspect", "--entry", "account", "inventory/main.telos"], ["inspect", "--entry", "nope", "effects.telos"], ["inspect", "--entry", "open", "inventory/main.telos"], ["inspect"],
    (["fmt", "-"], "fn main(){1+2}"), (["fmt", "--check", "-"], "fn main(){1+2}"), (["fmt", "--check", "-"], "fn main() {\n    1 + 2\n}\n"), (["fmt", "-"], "fn main(){"), ["fmt", "--write", "-"], ["fmt", "--check", "--write", "pure.telos"], ["fmt", "pure.telos", "effects.telos"],
    *(["compile", "--out", "-", f] for f in ("pure.telos", "effects.telos", "host.telos", "rejected.telos", "incomplete.telos", "missing.telos")), ["@modules", "compile", "-o", "-", "main.telos"], (["compile", "-"], "fn main() -> Int { 1 }\n")]


# Cleanup that waits on the host: answered, refused, or abandoned at the end of the input.
HELD = """effect Console = | Read(prompt: String) -> Int | Show(text: String) -> Unit
effect Beep = Beep -> Unit
fn held() -> Int requires Console { bracket(fn { 1 }, fn(_) { Console.Show("bye") }, fn(_) { Console.Read("n") }) }
fn twice() -> Int requires Console { bracket(fn { 1 }, fn(_) { Console.Show("outer") }, fn(_) { bracket(fn { 2 }, fn(_) { Console.Show("inner") }, fn(_) { Console.Read("n") }) }) }
fn opened() -> Int requires Console { bracket(fn { Console.Read("open") }, fn(n) { Console.Show("close {n}") }, fn(n) { n + Console.Read("n") }) }
fn worse() -> Int requires Console { bracket(fn { 1 }, fn(_) { Console.Show("bye")\n 1 / 0\n () }, fn(_) { Console.Read("n") }) }
fn loud() { bracket(fn { 1 }, fn(_) { Beep.Beep }, fn(_) { Console.Read("n") }) }
fn forever(n: Int) -> Int requires Console { Console.Read("{n}") == 0 ? n ?? forever(n + 1) }
"""


def cleanup(tally, tmp):
    path = os.path.join(tmp, "held.telos")
    with open(path, "w") as f: f.write(HELD)
    assert run(RUST, ["check", path])[2] == 0, run(RUST, ["check", path])[0].decode()
    for e in ("held", "twice", "opened", "worse", "loud"):
        for told in ("", "1", "1\n", "1\n()", "1\n()\n", "1\n()\n()\n", "()\n", "x\n1\n2\n()\n()", "1\n2\n3\n", "1\n2\n", "\n", "1\nx\n", "\r\n1\r\r\n()\r"):
            for grants in (["Console", "Beep"], ["Console"]):
                args = ["run", *GRANT(*grants), "--entry", e, path]
                tally.compare("scenarios, cleanup", (args, told), *(run(b, args, told.encode()) for b in (RUST, BLOOD)))
    args = ["run", *GRANT("Console"), "--entry", "forever", path, "0"]
    tally.compare("scenarios, cleanup", args, *(run(b, args, b"1\n" * 20000 + b"0\n") for b in (RUST, BLOOD)))


def scenarios(o, tally, tmp):
    cleanup(tally, tmp)
    for s in SCENARIOS:
        args, stdin = s if isinstance(s, tuple) else (s, "")
        cwd = FIXTURES
        if args and args[0].startswith("@"):
            cwd = next(p for p in (os.path.join(b, args[0][1:]) for b in (FIXTURES, ROOT)) if os.path.isdir(p))
            args = args[1:]
        r, b = (run(binary, args, stdin.encode(), cwd) for binary in (RUST, BLOOD))
        tally.compare("scenarios", (args, stdin), r, b, ["io"])
        # The same from its artifact.
        if args[:1] == ["run"] and r[2] not in (1, 2) and "-" not in args and any(a.endswith(".telos") for a in args):
            at = next(i for i, a in enumerate(args) if a.endswith(".telos"))
            made = os.path.join(tmp, "a.telosc")
            for maker in (RUST, BLOOD):
                assert run(maker, ["compile", "--out", made, args[at]], b"", cwd) == (b"", b"", 0), args
                there = [*args[:at], made, *args[at + 1:]]
                r, b = (run(binary, there, stdin.encode(), cwd) for binary in (RUST, BLOOD))
                tally.compare("scenarios from artifacts", (there, stdin), r, b, ["io", "a/util", "b/util"])


# --- files ----------------------------------------------------------------------------------------------------------------

def files(o, tally, tmp):
    w = os.path.join(tmp, "files")
    os.makedirs(w)
    def put(name, text, mode=0o644):
        path = os.path.join(w, name)
        os.makedirs(os.path.dirname(path), exist_ok=True)
        with open(path, "wb") as f: f.write(text if isinstance(text, bytes) else text.encode())
        os.chmod(path, mode)
    link = lambda name, to: os.symlink(to, os.path.join(w, name))
    one = "fn main() { 1 }\n"
    put("a/b/main.telos", "import lib\nimport sub/x\nfn main() { lib.f() + x.g() }\n"); put("a/b/lib.telos", "pub fn f() { 1 }\n"); put("a/b/sub/x.telos", "pub fn g() { 2 }\n")
    put("a/b/l.telos", "import link\nfn main() { link.f() }\n"); put("out/link.telos", "pub fn f() { 1 }\n"); link("a/b/link.telos", "../../out/link.telos")
    put("a/b/l2.telos", "import inlink\nfn main() { inlink.f() }\n"); link("a/b/inlink.telos", "lib.telos"); put("a/b/l3.telos", "import dang\n"); link("a/b/dang.telos", "nowhere")
    put("a/b/l4.telos", "import dir\n"); os.makedirs(w + "/a/b/dir.telos"); put("a/b/l5.telos", "import bad\n"); put("a/b/bad.telos", b'fn f() { "\xff" }'); put("a/b/l6.telos", "import l6\nfn main() { 1 }\n")
    put("a/b/l7.telos", "import secret\n"); put("a/b/secret.telos", one, 0); put("a/b/loop.telos.x", ""); link("a/b/loop.telos", "loop.telos"); put("a/b/l8.telos", "import loop\n")
    for n in ("a/b/x.y.telos", "a/b/noext", "a/b/.telos", "-dash.telos", "a/b/odd\nname.telos", "a/b/é b.telos"): put(n, one)
    put("a/b/e.telos", "import lib\nfn main() { x }\nfn main() { lib.g }"); put("a/b/ty.telos", 'import lib\nfn main() { lib.f(1) + "a" }\n'); put("a/b/u.telos", "fn main() { nope }\n"); put("a/b/empty.telos", ""); link("lnk", "a/b")
    put("a/b/bom.telos", b"\xef\xbb\xbf" + one.encode()); put("a/b/crlf.telos", "fn main() {\r\n  nope\r\n}\r\n"); put("a/b/late.telos", b"// " + b"x" * 70000 + b"\xff"); put("a/b/magic.telos", b"\x89TELOS\r"); put("a/b/magic2.telos", b"\x89TELOS\r\n")
    drop = {}
    if os.geteuid() == 0:
        os.chmod(tmp, 0o755)
        drop = {"user": "nobody"}
    binaries = [shutil.copy(b, os.path.join(tmp, f"bin{i}")) for i, b in enumerate((RUST, BLOOD))]
    inside = "import a/b/lib\nfn main() { lib.f() }\n"
    def both(cwd, args, stdin=inside):
        r, b = (run(binary, args, stdin.encode("latin1") if isinstance(stdin, str) else stdin, cwd, **drop) for binary in binaries)
        tally.compare("files", (os.path.relpath(cwd, w), args), r, b)
    every = [*sorted(glob.glob("a/b/*.telos", root_dir=w)), "a/b/.telos", "./a/b/main.telos", "a//b//main.telos", "a/b/./main.telos", "a/b/.//./main.telos", "a/../a/b/main.telos", w + "/a/b/main.telos", "/" + w + "/a/b/main.telos", "lnk/main.telos", "lnk/l.telos", "lnk/../b/main.telos", "a/b/noext", "a/b/missing.telos",
             "a/b", "a/b/main.telos/", "a/b/main.telos/x", "nodir/x.telos", "-", "", "./-", "./-dash.telos", "x" * 300]
    for f in every:
        for command in (["check", "--types"], ["run"], ["inspect"], ["compile", "--out", "-"]): both(w, [*command, f]) if (command[0], f) != ("compile", "-") else None
    for f in ("main.telos", "./main.telos", "l.telos", "l2.telos", "l3.telos", "l4.telos", "l5.telos", "l6.telos", "x.y.telos", "noext", "-", "e.telos", "ty.telos", "../b/main.telos"):
        for command in (["check", "--types"], ["check"], ["run"]): both(w + "/a/b", [*command, f])
    for args in (["../main.telos"], ["--types", "../ty.telos"]): both(w + "/a/b/sub", ["check", *args])
    for args in ([], ["--"], ["-x"], ["--typ", "a/b/u.telos"], ["--", "-dash.telos"], ["-dash.telos"], ["-", "-"], ["a/b/u.telos", "a/b/x.y.telos", "--types", "a/b/lib.telos"], ["a/b/x.y.telos", "--allow-incomplete", "a/b/lib.telos"], ["a/b/missing", "a/b/x.y.telos"], ["--types", "--", "a/b/lib.telos"], ["--", "--types"]):
        both(w, ["check", *args]); both(w, ["run", *args])
    for text in ("fn f(", "\xff", "", one, "\xef\xbb\xbf" + one, "import nope\n", "\x89TELOS\r\n"):
        for command in ("check", "run", "inspect"): both(w, [command, "-"], text)
    # A pipe as FILE: Rust reads it twice and runs an empty program (differences/cli.md).
    for command in ("check", "inspect"): both(w, [command, "/dev/stdin"], one)


# --- streams ----------------------------------------------------------------------------------------------------------------

def streams(o, tally, tmp):
    folder = os.path.join(tmp, "streams")
    os.makedirs(folder)
    shutil.copy(FIXTURES + "/host.telos", folder); shutil.copy(FIXTURES + "/pure.telos", folder); shutil.copy(FIXTURES + "/rejected.telos", folder)
    host = ["run", "--grant=Console", "host.telos", "2"]
    commands = [["help"], ["--version"], [], ["check", "pure.telos"], ["check", "pure.telos", "rejected.telos"], ["run", "pure.telos"], ["run", "rejected.telos"], ["run", "pure.telos", "x"], ["run", "--entry", "find", "pure.telos", '"b"'], ["run", "--entry", "deep", "pure.telos", "0"], host, ["inspect", "pure.telos"], ["inspect", "rejected.telos"], ["compile", "-o", "-", "pure.telos"], ["compile", "-o", "x", "pure.telos"], ["bind", "--list-targets"]]
    for redirect in ("> /dev/full", "2> /dev/full", ">&-", "2>&-", "<&-", "> /dev/full 2>&1", "2>&1", "< .", "< /dev/null", "<&- >&- 2>&-"):
        for args in commands:
            if args == ["bind", "--list-targets"] and redirect not in ("> /dev/full", "> /dev/full 2>&1"): continue
            seen = [run("/bin/sh", ["-c", f'"$@" {redirect}', "sh", binary, *args], b'40\n"x"\nnope\n2\n()\n', folder) for binary in (RUST, BLOOD)]
            tally.compare("streams", (args, redirect), seen[0], seen[1])
    for args in commands:
        seen = []
        for binary in (RUST, BLOOD):
            r, w = os.pipe()
            os.close(r)
            p = subprocess.run([binary, *args], cwd=folder, input=b"40\n2\n()\n", stdout=w, stderr=subprocess.PIPE)
            os.close(w)
            seen.append((b"", p.stderr, p.returncode))
        tally.compare("streams", (args, "closed pipe"), *seen)


# --- literals ---------------------------------------------------------------------------------------------------------------

ECHO = """error NotFound(key: String)
error Empty
type Door = | Open | Closed
type Conn = | Open | Shut
type Shape = | Circle(Float) | Rect(Float, Float) | Dot
type More = | ..Shape | Star
type Tree = | Leaf(Int) | Node(Tree, Tree)
effect Ask = | Any(shown: String) -> { x: Int, y: Shape? }
fn echo(x) { x }
fn ask() requires Ask { Ask.Any("\\{") }
"""


def number(r):
    k = r.random()
    return str(r.choice([0, 1, 7, 42, 255, 2**31, 2**53 + 1, 2**60, 2**61, 2**63, 2**64])) if k < 0.4 else str(r.randint(0, 9)) if k < 0.7 else "".join(r.choice("0123456789") for _ in range(r.randint(1, 60)))


def real(r):
    k = r.random()
    if k < 0.3: return r.choice(["0.0", "1.5", "0.1", "0.30000000000000004", "9007199254740993.0", "5.0", "123456789012345680.0", "0.000001", "2.2250738585072011", "0." + "0" * 323 + "5", "0." + "0" * 323 + "2", "1" + "0" * 308 + ".0", "1" + "0" * 309 + ".0"])
    digits = lambda n: "".join(r.choice("0123456789") for _ in range(n))
    if k < 0.6: return digits(r.randint(1, 4)) + "." + digits(r.randint(1, 4))
    if k < 0.8: return digits(r.randint(1, 25)) + "." + digits(r.randint(1, 25))
    # The decimal expansion of a binary64 value or of a point between two.
    import struct
    from decimal import Decimal, getcontext
    getcontext().prec = 1200
    x = struct.unpack("<d", struct.pack("<Q", r.getrandbits(63) % (0x7FF << 52)))[0]
    d = Decimal(x)
    if r.random() < 0.5 and x < 1e308:
        import math
        d = (d + Decimal(math.nextafter(x, math.inf))) / 2
    text = format(d, "f")
    return (text if "." in text else text + ".0") if len(text) < 1100 else repr(1.5)


def text(r):
    pieces = ["a", "é", "日本", "👍🏽", " ", "\\n", "\\t", "\\\\", '\\"', "\\{", "}", "\t", "\r", "\x01", "\u2028", "@", "//", "x@y", "'", "$", "0"]
    return '"' + "".join(r.choice(pieces) for _ in range(r.choice([0, 1, 1, 3, 12]))) + '"'


def literal(r, depth=0):
    k = r.random()
    sign = "-" if r.random() < 0.3 else ""
    if depth > 4 or k < 0.45: return r.choice([lambda: sign + number(r), lambda: sign + real(r), lambda: text(r), lambda: r.choice(["true", "false", "()", "None", "[]", "{}", "Dot", "Star", "Closed", "Door.Open", "Conn.Open", "More.Dot", "Option.None", "Empty"]), lambda: sign + number(r) + ".." + r.choice(["", "-"]) + number(r)])()
    sub = lambda: literal(r, depth + 1)
    some = lambda n: ", ".join(sub() for _ in range(n)) + ("," if n > 1 and r.random() < 0.1 else "")
    if k < 0.55: return "[" + some(r.randint(0, 5)) + "]"
    if k < 0.65: return "(" + some(r.randint(1, 4)) + ")"
    if k < 0.75: return "{ " + ", ".join(f"{n}: {sub()}" for n in r.sample(["x", "y", "a", "b_1", "_z", "zz"], r.randint(1, 4))) + " }"
    if k < 0.8: return f"Circle({real(r)})"
    if k < 0.9: return f"Err({r.choice(['Empty', 'NotFound(' + text(r) + ')', sub()])})" if r.random() < 0.7 else f"Node(Leaf({number(r)}), Leaf({number(r)}))"
    return f"{r.choice(['Some', 'Some', 'Ok', 'Result.Ok', 'Option.Some'])}({sub()})"


TOKENS = ["(", ")", "[", "]", "{", "}", ",", ".", "..", ":", "-", "+", "1", "2.5", '"', '"a"', "x", "Some", "None", "Ok", "Err", "Open", "Nope", "Shape", "true", "if", "fn", "_", "/", "//", "@", "#", "é", " ", "\n", "=", "Door."]


def damaged(r, t):
    parts = re.findall(r'"(?:[^"\\]|\\.)*"|\w+|\.\.|.', t, re.S) or [""]
    for _ in range(r.randint(1, 3)):
        i = r.randrange(len(parts))
        parts[i:i + 1] = r.choice([[], [parts[i], parts[i]], [r.choice(TOKENS)], [parts[i], r.choice(TOKENS)], [parts[i], " "]])
        if not parts: parts = [""]
    return "".join(parts)


# Rust refuses a last comma after the one value of a constructor (differences/cli.md).
def last_comma(t): return re.search(r"\b[A-Z]\w*\s*\((?:[^()]|\((?:[^()]|\((?:[^()]|\([^()]*\))*\))*\))*,\s*(//[^\n]*\n\s*)*\)", t)


def literals(o, tally, tmp):
    path = os.path.join(tmp, "echo.telos")
    with open(path, "w") as f: f.write(ECHO)
    r = random.Random(o.seed)
    made = [literal(r) for _ in range(o.count)]
    made += [damaged(r, r.choice(made)) for _ in range(o.count)]
    made += ["(" * n + "1" + ")" * n for n in (63, 64, 65, 66, 5000)] + ["Some(" * n + "1" + ")" * n for n in (63, 64, 65)] + ["[" * 65 + "]" * 65, "Err(" * 65, "-" * 100, "0" * 5000 + "7", "9" * 5000, '"' + "x" * 100000 + '"']
    made = [t for t in made if not last_comma(t) and "\0" not in t]
    # A value a function returns, and the refusal of one.
    def one(t): return t, *(run(binary, ["run", "--entry", "echo", path, t]) for binary in (RUST, BLOOD))
    with ThreadPoolExecutor(o.jobs) as pool:
        for t, a, b in pool.map(one, made):
            tally.compare("literals", t, a, b)
            if a[2] in (0, 3) and b"<" not in a[0]:
                again = run(BLOOD, ["run", "--entry", "echo", path, a[0].decode()[:-1]])
                if again != a: tally.compare("literals read back", t, a, again)
                tally.count["literals read back"] += 1
        # As answers, many to one run; nearly all are refused.
        chunks = [[t.replace("\n", " ") for t in made[i:i + 50]] + ["{ x: 1, y: Some(Dot) }"] for i in range(0, len(made), 50)]
        for chunk, (a, b) in zip(chunks, pool.map(lambda c: [run(x, ["run", "--grant", "Ask", "--entry", "ask", path], "\n".join(c).encode()) for x in (RUST, BLOOD)], chunks)): tally.compare("literals as answers", chunk, a, b)


# --- entries ----------------------------------------------------------------------------------------------------------------

class Values:
    """Arguments and answers for the types of a host contract."""
    def __init__(self, r, contract): self.r, self.c = r, contract

    def value(self, ty, given={}, depth=0):
        r, k = self.r, ty["kind"]
        sub = lambda t: self.value(t, given, depth + 1)
        if r.random() < 0.02: return literal(r, 3)
        if k == "int": return r.choice([str(r.randint(-3, 12)), str(r.randint(-3, 12)), str(r.randint(0, 300)), r.choice(["", "-"]) + number(r)][:2 if r.random() < 0.7 else 4])
        if k == "fixed_int": return str(r.choice([0, 1, 5, 100, 127, 128, 255, 256, -1, -128, 2**31, 2**63]))
        if k == "float": return r.choice(["", "-"]) + real(r)
        if k == "string": return text(r) if r.random() < 0.6 else r.choice(['"a"', '"hello world"', '"1"', '""', '"x,y"'])
        if k == "bool": return r.choice(["true", "false"])
        if k == "unit": return "()"
        if k == "range": return f"{r.randint(-3, 5)}..{r.randint(-3, 9)}"
        if k == "tuple": return "(" + ", ".join(map(sub, ty["items"])) + ")"
        if k == "list": return "[" + ", ".join(sub(ty["item"]) for _ in range(r.choice([0, 1, 2, 3, 6]) if depth < 4 else 0)) + "]"
        if k == "option": return "None" if r.random() < 0.3 or depth > 6 else f"Some({sub(ty['item'])})"
        if k == "result": return f"Err({self.error(ty['errors'])})" if ty.get("errors") and r.random() < 0.4 else f"Ok({sub(ty['ok'])})"
        if k == "record": return "{ " + ", ".join(f"{f['name']}: {sub(f['type'])}" for f in ty["fields"]) + (", more: 1" if ty.get("rest") and r.random() < 0.5 else "") + " }"
        if k == "error": return self.error(ty["errors"])
        if k == "var": return sub(given[ty["name"]]) if ty["name"] in given and depth < 8 else r.choice(["1", '"v"', "true", "[1]", "2.5"])
        if k == "named" and ty["ref"] in self.c["types"]:
            d = self.c["types"][ty["ref"]]
            inner = dict(zip(d["type_params"], ty["args"]))
            if d["kind"] == "alias": return self.value(d["target"], inner, depth + 1)
            # An opaque type shows no constructor.
            if not d["alternatives"]: return r.choice(["1", "None"])
            choices = [a for a in d["alternatives"] if depth < 5 or not a["fields"]] or d["alternatives"]
            if depth > 12: return "0"
            a = r.choice(choices)
            # Rust cannot name an imported union either.
            name = a["name"] if "@" in ty["ref"] or r.random() < 0.8 else f"{d['name']}.{a['name']}"
            return name + ("(" + ", ".join(self.value(f["type"], inner, depth + 1) for f in a["fields"]) + ")" if a["fields"] else "")
        return "()"

    def error(self, names):
        # Rust cannot name the errors of an imported module (differences/cli.md).
        names = [n for n in names if n in self.c["errors"] and "@" not in n]
        if not names: return "Nope"
        n = self.r.choice(names)
        fields = self.c["errors"][n]["fields"]
        return n + ("(" + ", ".join(self.value(f["type"], {}, 2) for f in fields) + ")" if fields else "")


REQUEST = re.compile(rb"^\? (?:([\w/]+)\.)?(\w+)\.(\w+)\(")


def asked(args, answer, cwd):
    """Run Rust, answering each request as it comes; what it was told, and what it printed."""
    with tempfile.TemporaryFile() as err:
        p = subprocess.Popen([RUST, *args], cwd=cwd, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=err, preexec_fn=limit)
        import threading
        late = threading.Timer(SECONDS, p.kill)
        late.start()
        told, out, held = [], b"", b""
        while True:
            data = os.read(p.stdout.fileno(), 1 << 16)
            if not data: break
            out += data
            held += data
            while b"\n" in held:
                line, held = held.split(b"\n", 1)
                m = REQUEST.match(line)
                if not m or p.stdin.closed: continue
                text = answer(m, len(told))
                if text is None:
                    p.stdin.close()
                    continue
                told.append(text)
                try:
                    p.stdin.write(text.encode() + b"\n")
                    p.stdin.flush()
                except BrokenPipeError: pass
        status = p.wait()
        over = not late.is_alive()
        late.cancel()
        if not p.stdin.closed:
            try: p.stdin.close()
            except BrokenPipeError: pass
        p.stdout.close()
        err.seek(0)
        return "".join(t + "\n" for t in told).encode(), (out, err.read(), None if over and status < 0 else status)


def corpus():
    found = [f for d in ("test", "std", "examples", "bench", "conformance", "crates/telos-cli/tests/fixtures") for f in glob.glob(f"{ROOT}/{d}/**/*.telos", recursive=True)]
    return sorted(os.path.relpath(f, ROOT) for f in found if "node_modules" not in f)


def entries(o, tally, tmp):
    files = [os.path.relpath(os.path.abspath(f), ROOT) for f in o.files]
    if not files:
        without = exceptions(os.path.join(HERE, "differences/checker.md"))
        files = [f for f in corpus() if os.path.join(ROOT, f) not in without]

    def one(f):
        r, done = random.Random(f"{o.seed} {f}"), []
        inspected = run(RUST, ["inspect", f], b"", ROOT)
        ids = []
        if inspected[2] != 0:
            done.append((["run", f], b"", run(RUST, ["run", f], b"", ROOT), run(BLOOD, ["run", f], b"", ROOT), ids))
            return f, done
        c = json.loads(inspected[0])
        ids = [m["id"] for m in c["modules"] if m["role"] == "import"]
        made = []
        for i, binary in enumerate((RUST, BLOOD)):
            path = os.path.join(tmp, f.replace("/", "_") + f".{i}c")
            if run(binary, ["compile", "--out", path, f], b"", ROOT)[2] == 0: made.append(path)
        v = Values(r, c)
        for e in c["entries"]:
            asks = [x for x in e["requires"]]
            for turn in range(o.turns):
                args = [v.value(p["type"]) for p in e["params"]]
                if turn and r.random() < 0.2: args = args[:-1] if args and r.random() < 0.5 else [*args, literal(r, 3)]
                if turn and args and r.random() < 0.15: args[r.randrange(len(args))] = r.choice([literal(r), damaged(r, literal(r))])
                args = [a for a in args if not last_comma(a) and "\0" not in a]
                grants = asks + [x for x in c["effects"] if x not in asks and r.random() < 0.3]
                if turn and grants and r.random() < 0.1: grants.pop(r.randrange(len(grants)))
                if turn and r.random() < 0.03: grants.append("Nope")
                spelled = [f"{g.split('@')[1]}.{g.split('@')[0]}" if "@" in g and r.random() < 0.7 else g for g in grants]
                file, artifact = f, False
                if made and r.random() < 0.25: file, artifact = r.choice(made), True
                line = ["run", *(["--entry", e["name"]] if e["name"] != "main" or r.random() < 0.5 else []), *GRANT(*spelled), file, *args]
                stop, given = r.choice([0, 1, 3, 40, 40, 40]), {}
                for x in e["instances"]:
                    d = c["effects"].get(x["effect"], {})
                    given.update(zip(d.get("type_params", []), x["args"]))

                def answer(m, n):
                    if n >= stop: return None
                    key = m[2].decode() + ("@" + m[1].decode() if m[1] else "")
                    ops = [q for q in c["effects"].get(key, {}).get("operations", []) if q["name"] == m[3].decode()]
                    if r.random() < 0.1 or not ops: return r.choice([literal(r, 3), damaged(r, literal(r, 3)), "", "x"]).replace("\n", " ") if not (ops == [] and r.random() < 0.6) else "()"
                    return v.value(ops[0]["answer"], given)
                clean = lambda m, n: (lambda t: t if t is None or not last_comma(t) else "()")(answer(m, n))
                told, rust = asked(line, clean, ROOT) if grants else (b"", run(RUST, line, b"", ROOT))
                done.append((line, told, rust, run(BLOOD, line, told, ROOT), ids + [artifact]))
        for path in made: os.remove(path)
        return f, done

    with ThreadPoolExecutor(o.jobs) as pool:
        for f, done in pool.map(one, files):
            for line, told, rust, blood, ids in done:
                artifact = ids.pop() if ids and isinstance(ids[-1], bool) else False
                part = "entries" + (", answered" if told else "") + (" from artifacts" if artifact else "")
                tally.compare(part, (line, told.decode()), rust, blood, ids)


# --- artifacts --------------------------------------------------------------------------------------------------------------

def artifacts(o, tally, tmp):
    r = random.Random(o.seed)
    sources = [FIXTURES + "/pure.telos", FIXTURES + "/data.telos", ROOT + "/examples/ranges.telos", FIXTURES + "/modules/main.telos"]
    made = [run(b, ["compile", "-o", "-", s])[0] for s in sources for b in (RUST, BLOOD)]
    cases = []
    for data in made:
        for version in (0, 1, 3, 4, 5, 255): cases.append(data[:8] + bytes([version]) + data[9:])
        for cut in (8, 9, 11, 12, 15, 16, 20, 24, 40, len(data) // 2, len(data) - 1): cases.append(data[:cut])
        cases += [data, data + b"\0", data[:8] + b"\0" * 200, data[:7] + b"\r" + data[8:]]
    for _ in range(o.count):
        data = bytearray(r.choice(made))
        for _ in range(r.randint(1, 3)): data[r.randrange(len(data))] = r.randrange(256)
        cases.append(bytes(data))

    def one(job):
        i, data = job
        path = os.path.join(tmp, f"c{i}.telosc")
        with open(path, "wb") as f: f.write(data)
        seen = [run(b, ["run", path]) for b in (RUST, BLOOD)]
        os.remove(path)
        return seen
    with ThreadPoolExecutor(o.jobs) as pool:
        for i, (a, b) in enumerate(pool.map(one, enumerate(cases))): tally.compare("artifacts", i, a, b, ["io"])


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--show", type=int, default=10, help="print the first N differences")
    p.add_argument("--seed", type=int, default=1)
    p.add_argument("--count", type=int, default=1000)
    p.add_argument("--turns", type=int, default=3, help="runs of each entry")
    p.add_argument("--jobs", type=int, default=2)
    p.add_argument("part", nargs="?")
    p.add_argument("files", nargs="*")
    o = p.parse_args()
    parts = {f.__name__: f for f in (lines, scenarios, files, streams, literals, entries, artifacts)}
    if o.part and o.part not in parts: p.error(f"no part {o.part}")
    tally = Tally(o.show)
    for name in [o.part] if o.part else parts:
        with tempfile.TemporaryDirectory(prefix="parity-cli-") as tmp: parts[name](o, tally, tmp)
    for k, n in sorted(tally.count.items()): print(f"{n:7} {k}")
    print(f"{tally.wrong} different")
    sys.exit(1 if tally.wrong else 0)


if __name__ == "__main__": main()
