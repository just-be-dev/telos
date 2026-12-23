#!/usr/bin/env -S python3 -I
"""Compare `telos bind` with the port: what it prints, its exit status, and every byte it leaves in the output directory.

    cargo build --release --locked -p telos-cli
    (cd tools/reference/bind-ref && cargo build --release --locked)
    blood build telos.bind.main -o out/bind && blood build telos.bind.lines.main -o out/bind-lines
    python3 -I tools/parity_bind.py                       # everything below
    python3 -I tools/parity_bind.py programs [FILE...]    # each target on each .telos file, then --entry, --option, --check
    python3 -I tools/parity_bind.py directory             # what is in the way: edits, links, broken manifests, no permission
        # permissions do not stop root: setpriv --reuid=65534 --regid=65534 --clear-groups python3 -I ...
    python3 -I tools/parity_bind.py arguments             # command lines
    python3 -I tools/parity_bind.py contracts [--count N] [--seed S]
        # generated contracts: odd names, every kind of type, damaged documents, and two contracts compared

The intended differences (differences/bind.md) are left out here: the target `rust`, which only the reference has, and the
bugs fixed in the port.
"""
import argparse, copy, glob, json, os, random, re, shutil, stat, subprocess, sys, tempfile
from concurrent.futures import ThreadPoolExecutor

HERE = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
ROOT = os.path.dirname(HERE)
RUST = [os.path.join(ROOT, "target/release/telos"), "bind"]
BLOOD = [os.path.join(HERE, "out/bind")]
REF = os.path.join(HERE, "tools/reference/bind-ref/target/release/bind-ref")
LINES = os.path.join(HERE, "out/bind-lines")
# Fixed-width integers: the port's checker does not have them yet, and the reference cannot bind them.
FIXED = re.compile(r"\bU?Int(8|16|32|64)\b")
TARGETS = ("outline", "typescript", "effect-ts")
CHECKERS = os.path.join(ROOT, "examples/checkers/checkers.telos")
INVENTORY = os.path.join(ROOT, "crates/telos-cli/tests/fixtures/inventory/main.telos")
# Only the reference has the target `rust`; the port's usage text lists the commands it has.
IGNORED = ("outline, rust, typescript", "outline, typescript")


def run(command, cwd, stdin=b""):
    try:
        r = subprocess.run(command, cwd=cwd, input=stdin, capture_output=True, timeout=120)
    except subprocess.TimeoutExpired:
        return b"", "[timeout]", -1
    err = r.stderr.decode(errors="replace").replace(*IGNORED)
    if r.returncode == 64 and "\nusage: " in err: err = err[:err.index("\nusage: ")]
    return r.stdout, err, r.returncode


def tree(top):
    """Every path under `top` with its kind, permissions and bytes."""
    out = {}
    for base, dirs, files in os.walk(top):
        for n in dirs + files:
            p = os.path.join(base, n)
            try: m = os.lstat(p)
            except PermissionError:
                out[os.path.relpath(p, top)] = "out of reach"
                continue
            what = os.readlink(p) if stat.S_ISLNK(m.st_mode) else b"" if stat.S_ISDIR(m.st_mode) else open(p, "rb").read() if m.st_mode & 0o400 else "unreadable"
            out[os.path.relpath(p, top)] = (oct(m.st_mode), what)
    return out


class Pair:
    """Two directories the same steps are done in, one with each binary."""
    def __init__(self):
        self.top = tempfile.mkdtemp(prefix="bind-")
        self.sides = [os.path.join(self.top, "r/in"), os.path.join(self.top, "b/in")]
        for s in self.sides: os.makedirs(s)
        self.wrong = []

    def both(self, act):
        for s in self.sides: act(s)

    def bind(self, *args, stdin=b"", what=""):
        r = run(RUST + list(args), self.sides[0], stdin)
        b = run(BLOOD + list(args), self.sides[1], stdin)
        if r != b: self.wrong.append(f"{what} {' '.join(args)}\n--- rust {r[2]}\n{r[0].decode()}{r[1]}--- blood {b[2]}\n{b[0].decode()}{b[1]}")
        x, y = tree(os.path.dirname(self.sides[0])), tree(os.path.dirname(self.sides[1]))
        for p in sorted(set(x) | set(y)):
            if x.get(p) != y.get(p): self.wrong.append(f"{what} {' '.join(args)}: {p} differs\n--- rust {str(x.get(p))[:300]}\n--- blood {str(y.get(p))[:300]}")
        return r

    def skips(self, args, program):
        """The port binds the rest of a program when the target cannot bind some entries; the reference refuses it all. Its
        files must be the reference's for the entries that are left, bound by name."""
        b = run(BLOOD + [*args, program], self.sides[1])
        if b[2] != 0 or ": note: skipping entry " not in b[1]: return False
        out = args[args.index("--out") + 1]
        left = json.load(open(f"{self.sides[1]}/{out}/telos-bind.json"))["entries"]
        r = run(RUST + [*args, *("--entry=" + e for e in left), program], self.sides[0])
        if (r[0], r[2]) != (b[0], b[2]) or tree(self.sides[0]) != tree(self.sides[1]): self.wrong.append(f"{program}: the entries left differ\n--- rust {r[2]}\n{r[1]}\n--- blood\n{b[1]}")
        return True

    def done(self):
        subprocess.run(["chmod", "-R", "u+rwx", self.top])
        shutil.rmtree(self.top)
        return self.wrong


def programs(files):
    if not files:
        files = sorted(f for f in glob.glob(ROOT + "/**/*.telos", recursive=True) if "/node_modules/" not in f and "/target/" not in f)
    files = [os.path.abspath(f) for f in files]

    def one(f):
        p, statuses, runs, skipped = Pair(), [], 0, set()
        rng = random.Random(f)
        for t in TARGETS:
            status = run(RUST + ["--check", "--target", t, "--out", t, f], p.sides[0])[2]
            if status == 69 and p.skips(["--target", t, "--out", t], f):
                skipped.add(t)
                statuses.append(status)
                runs += 1
                continue
            status = p.bind("--target", t, "--out", t, f)[2]
            statuses.append(status)
            runs += 1
            if status in (1, 2): break
            p.bind("--check", "--target", t, "--out", t, f)
            p.bind("--target", t, "--out", t, f)
            runs += 2
        if statuses[0] == 0:
            entries = json.load(open(p.sides[0] + "/outline/telos-bind.json"))["entries"]
            for t in TARGETS:
                some = rng.sample(entries, min(len(entries), rng.randint(1, 3)))
                more = [] if t == "outline" else ["--option", "package=" + rng.choice(["@t/js", "../x y", "é'\u2028"])]
                p.bind("--target=" + t, *("--entry=" + e for e in some), *more, "--out", t, f)
                if t not in skipped: p.bind("--check", "--target", t, "--out", t, f)
                runs += 2
        return f, statuses, runs, p.done(), len(skipped)

    with ThreadPoolExecutor(os.cpu_count()) as pool: done = list(pool.map(one, files))
    count = {}
    for _, s, _, _, _ in done:
        for t, x in zip(TARGETS, s): count[(t if s[0] in (0, 69) else "refused", x)] = count.get((t if s[0] in (0, 69) else "refused", x), 0) + 1
    print(f"programs: {len(files)} files, {sum(d[2] for d in done)} runs of each; status by target {({f'{k[0]} {k[1]}': v for k, v in sorted(count.items())})}")
    skipped = sum(d[4] for d in done)
    if skipped: print(f"programs: {skipped} times the port skips the entries a target cannot bind and the reference refuses the program")
    # The reference ends with an internal error on some valid programs, which the port binds or refuses (differences/bind.md).
    fixed = {f for f, _, _, w, _ in done if w and "--- rust 70\n" in w[0] and "internal error: malformed host contract" in w[0] and "--- blood 70" not in w[0]}
    if fixed: print(f"programs: {len(fixed)} end with an internal error in the reference only")
    done = [d for d in done if d[0] not in fixed]
    waits = {f for f, _, _, w, _ in done if w and (FIXED.search(open(f, errors="replace").read()) or "only integers, Float" in w[0])}
    if waits: print(f"programs: {len(waits)} differ for the fixed-width integers the port's checker does not have yet")
    return [w for d in done if d[0] not in waits for w in d[3]]


def write(side, path, text):
    os.makedirs(os.path.dirname(os.path.join(side, path)) or side, exist_ok=True)
    with open(os.path.join(side, path), "wb") as f: f.write(text if isinstance(text, bytes) else text.encode())


def edit(side, path, change):
    with open(os.path.join(side, path), encoding="utf-8", newline="") as f: old = f.read()
    write(side, path, change(old))


def again(text, change):
    m = json.loads(text)
    change(m)
    return json.dumps(m, indent=2, ensure_ascii=False) + "\n"


FNV = lambda data: "fnv1a64:%016x" % __import__("functools").reduce(lambda h, b: (h ^ b) * 0x100000001B3 % 2**64, data, 0xCBF29CE484222325)


def directory():
    M, I = "gen/telos-bind.json", "gen/index.ts"
    listed = lambda path, data: lambda s: (write(s, "gen/" + path, data), edit(s, M, lambda t: again(t, lambda m: m["files"].append({"path": path, "digest": FNV(data)}))))
    manifest = lambda change: lambda s: edit(s, M, lambda t: again(t, change))
    away = lambda path: lambda s: os.remove(os.path.join(s, path))
    link = lambda path, to: lambda s: (os.path.lexists(os.path.join(s, path)) and os.remove(os.path.join(s, path)), os.symlink(to, os.path.join(s, path)))
    mode = lambda path, bits: lambda s: os.chmod(os.path.join(s, path), bits)
    mkdir = lambda path: lambda s: os.makedirs(os.path.join(s, path))
    seq = lambda *all: lambda s: [f(s) for f in all]
    # After a first run in gen/ (or not): what happens to the directory.
    after = {
        "nothing": lambda s: None,
        "edited": lambda s: edit(s, I, lambda t: t + "// mine\n"),
        "emptied": lambda s: write(s, I, b""),
        "not text": lambda s: write(s, I, b"\xff\xfe"),
        "file gone": away(I), "manifest gone": away(M), "both gone": seq(away(I), away(M)),
        "another file": lambda s: write(s, "gen/mine.ts", "x"),
        "file a link": link(I, "elsewhere"), "file a link to itself": seq(lambda s: shutil.copy(s + "/" + I, s + "/kept"), link(I, "../kept")),
        "manifest a link": seq(lambda s: shutil.copy(s + "/" + M, s + "/kept"), link(M, "../kept")),
        "file a directory": seq(away(I), mkdir(I)), "manifest a directory": seq(away(M), mkdir(M)),
        "stale": listed("old.ts", b"old"), "stale below": listed("a/b/old.ts", b"old"), "stale below, not alone": seq(listed("a/b/old.ts", b"old"), lambda s: write(s, "gen/a/mine", "x")),
        "stale edited": seq(listed("old.ts", b"old"), lambda s: write(s, "gen/old.ts", "new")),
        "stale edited below, and the file too": seq(listed("a/old.ts", b"old"), lambda s: write(s, "gen/a/old.ts", "new"), lambda s: edit(s, I, lambda t: "x" + t)),
        "stale gone": seq(listed("old.ts", b"old"), away("gen/old.ts")), "stale a link": seq(listed("old.ts", b"old"), link("gen/old.ts", "index.ts")),
        "stale a directory": seq(listed("old.ts", b"old"), away("gen/old.ts"), mkdir("gen/old.ts")),
        "stale below a file": seq(listed("a/old.ts", b"old"), away("gen/a/old.ts"), lambda s: os.rmdir(s + "/gen/a"), lambda s: write(s, "gen/a", "x")),
        "stale below a link": seq(listed("a/old.ts", b"old"), lambda s: shutil.move(s + "/gen/a", s + "/moved"), link("gen/a", "../moved")),
        "stale in an odd directory": listed("é b/ü.ts", b"old"),
        "listed twice": seq(listed("old.ts", b"other"), listed("old.ts", b"old")),
        "outside": listed("../out.ts", b"old"), "absolute": manifest(lambda m: m["files"].append({"path": "/tmp/x", "digest": ""})),
        "backslash": listed("a\\b", b"old"), "colon": listed("c:x", b"old"), "control": listed("a\x85b", b"old"), "itself": manifest(lambda m: m["files"].append({"path": "telos-bind.json", "digest": ""})),
        "empty path": manifest(lambda m: m["files"].append({"path": "", "digest": ""})),
        "manifest broken": lambda s: write(s, M, "{"), "manifest empty": lambda s: write(s, M, ""), "manifest an array": lambda s: write(s, M, "[]"), "manifest not text": lambda s: write(s, M, b"\xff{}"),
        "manifest with a mark": lambda s: edit(s, M, lambda t: "\ufeff" + t), "manifest and more": lambda s: edit(s, M, lambda t: t + "x"),
        "manifest compact": lambda s: edit(s, M, lambda t: json.dumps(json.loads(t))), "unknown field": manifest(lambda m: m.update(more=[1.5, None, {"a": -1}])),
        "field repeated": lambda s: edit(s, M, lambda t: t.replace('"module"', '"target": "x",\n  "module"')), "unknown field repeated": lambda s: edit(s, M, lambda t: t.replace('"module"', '"x": 1, "x": 2, "module"')),
        "file's field repeated": lambda s: edit(s, M, lambda t: t.replace('"path"', '"path": "a", "path"')),
        "files null": manifest(lambda m: m.update(files=None)), "option a number": manifest(lambda m: m.update(options={"a": 1})), "option repeated": lambda s: edit(s, M, lambda t: t.replace('"options": {}', '"options": {"a": "1", "a": "2"}')),
        "entry a number": manifest(lambda m: m.update(entries=[1])), "negative version": manifest(lambda m: m.update(version=-1)), "version 1.0": lambda s: edit(s, M, lambda t: t.replace('"version": 1,', '"version": 1.0,', 1)),
        "contract version a string": manifest(lambda m: m["contract"].update(version="1")), "other target": manifest(lambda m: m.update(target="other", module="other", entries=[])),
        "digest unknown": manifest(lambda m: m["files"][0].update(digest="md5:0")),
        "temporary left": lambda s: write(s, "gen/.index.ts.telos-bind-tmp", "half"), "temporary a link": seq(away(I), lambda s: write(s, "mine", "x"), link("gen/.index.ts.telos-bind-tmp", "../mine")),
        "temporary a directory": seq(away(I), mkdir("gen/.index.ts.telos-bind-tmp")), "manifest's temporary a directory": seq(away(M), away(I), mkdir("gen/.telos-bind.json.telos-bind-tmp/x")),
        "interrupted before the manifest": lambda s: edit(s, M, lambda t: again(t, lambda m: (m["files"][0].update(digest="fnv1a64:0"), m.update(entries=[])))),
        "no execution": mode("gen", 0o600), "no writing": mode("gen", 0o500), "no writing, file gone": seq(away(I), mode("gen", 0o500)), "file unreadable": mode(I, 0), "manifest unreadable": mode(M, 0),
    }
    for f in list(json.loads(json.dumps(["manifest", "version", "target", "module", "entries", "options", "contract", "compatibility", "files"]))):
        after[f"without {f}"] = manifest(lambda m, f=f: m.pop(f))
    # Without a first run: what is where the directory goes.
    before = {
        "nothing": lambda s: None, "a file": lambda s: write(s, "gen", "x"), "a dangling link": link("gen", "nowhere"), "a link": seq(mkdir("real"), link("gen", "real")), "a link to a file": seq(lambda s: write(s, "f", ""), link("gen", "f")),
        "a loop": link("gen", "gen"), "foreign": lambda s: write(s, I, "mine"), "foreign manifest": lambda s: write(s, M, "mine"), "foreign both": seq(lambda s: write(s, I, "x"), lambda s: write(s, M, "{}")),
        "empty": mkdir("gen"), "no writing": seq(mkdir("gen"), mode("gen", 0o500)),
    }
    outs = {"gen": before, "gen/": {k: before[k] for k in ("nothing", "a file", "a link")}, "./a//b/./c": {"deep": lambda s: None}, "x/y": {"below a file": lambda s: write(s, "x", ""), "below a dangling link": link("x", "nowhere"), "below no permission": seq(mkdir("x"), mode("x", 0o500))},
            "n" * 300: {"too long": lambda s: None}, "..": {"above": lambda s: None}, ".": {"here": lambda s: None}, "é \u2028": {"odd": lambda s: None}}
    jobs = [("after " + k, "gen", True, act) for k, act in after.items()] + [(k, out, False, act) for out, acts in outs.items() for k, act in acts.items()]

    def one(job):
        what, out, first, act = job
        wrong, runs = [], 0
        for program, target in ((CHECKERS, "typescript"), (CHECKERS, "effect-ts")):
            # Unchanged bindings, or ones that need an update.
            for more in ([], ["--entry", "play"], ["--option", "package=x"]):
                for flag in ([], ["--force"], ["--check"]):
                    p = Pair()
                    if first: p.bind("--target", "typescript", "--out", out, CHECKERS, what=what)
                    p.both(act)
                    for _ in range(2): p.bind("--target", target, "--out", out, *more, *flag, program, what=what)
                    p.bind("--target", target, "--out", out, program, what=what)
                    runs += 3 + first
                    wrong += p.done()
        return runs, wrong

    with ThreadPoolExecutor(os.cpu_count()) as pool: done = list(pool.map(one, jobs))
    if os.geteuid() == 0: print("directory: as root, so the states without a permission show nothing")
    print(f"directory: {len(jobs)} states, {sum(d[0] for d in done)} runs of each")
    return [w for d in done for w in d[1]]


def arguments():
    f, out, t = CHECKERS, ["--out", "gen"], ["--target", "outline"]
    lines = [[], ["a"], ["--target=x", "a"], ["--target=x", "--out", "o"], ["--target"], ["--target="], ["--entry=", "a"], ["--option", "x"], ["--option==1"], ["--option", "a=b=c", *t, *out, f], ["--option", "="], ["--option="],
             ["--force", "--check"], ["--force=1"], ["--check=1"], ["--list-targets=1"], ["-q"], ["-target"], ["-t=outline"], ["a", "b"], ["--unknown=3", "a"], ["--force", "--check", "-q"], [*t, *out, f, "--check", "--force"],
             [*t, *out, f], [*t, *out, "--", f], [*t, "--", *out, f], ["--", "--target"], [*t, *out, f, "--"], [f, *out, "--target=outline", "--force"], ["--target", "typescript", *t, *out, f], [*t, "--out", "x", *out, f],
             ["--target", "--out", "--out", "gen", f], [*t, *out, "--entry", "play", "--entry", "play", f], [*t, *out, "--entry", "nope", f], [*t, *out, "--entry", "--check", f], [*t, *out, "--entry=Piece", f],
             ["--target", "nope", *out, f], ["--target", "Outline", *out, f], ["--target", "nope", *out, "missing"], [*t, *out, "missing"], [*t, *out, "."], [*t, *out, ""], [*t, *out, "--option", "a=1", f], ["--target", "typescript", *out, "--option", "a=1", f],
             ["--target", "effect-ts", *out, "--option", "zz=1", "--option", "b=2", f], ["--target", "typescript", *out, "--option", "package=", f], ["--target", "typescript", *out, "--option", "package=a\"b", f], ["--target", "typescript", *out, "--option", "package=a\nb", f],
             ["--target", "typescript", *out, "--option", "package=a\\b", f], ["--target", "typescript", *out, "--option", "package=a", "--option", "package=b", f], ["--target", "typescript", *out, "--option", "package=\r\u2029é", f],
             [*t, *out, INVENTORY], [*t, *out, "--entry", "twice", INVENTORY], [*t, *out, "--entry", "twice", "--entry", "charge", INVENTORY], [*t, *out, "--entry", "twice", "--entry", "nope", INVENTORY]]
    wrong = []
    for a in lines:
        p = Pair()
        p.bind(*a)
        wrong += p.done()
    sources = ["fn main() { 1 }\n", "", "type A = | B\n", "fn f(", "fn f() { nope }\n", "fn f(g: fn() -> Int) { g() }\n", "fn f(g: fn() -> Int) { g() }\nfn h() { 1 }\n", "import nope\nfn f() { 1 }\n", "\xff", "fn f(x) { x }\n",
               "fn f() { fn(x: Int) => x }\n", "fn f() -> Int { 1 }\nfn F() -> Int { 2 }\nfn class() { 3 }\n"]
    names = ["-", "x.telos", "a\nb.telos", "a*\u2028/.telos", "9 lives.telos", "Größe ǆ.telos", "class.telos", "..telos", "\U0001d400b1C.telos", "ŉßZ.telos", "$t.telos", "日本.telos", "\"q\\.telos", "ᾳİi.telos", "ⅷAB.telos", "promise.telos", "_.telos"]
    for text in sources:
        # An empty program on standard input is an internal error of the reference (differences/bind.md).
        for name in names[0 if text else 1:2]: wrong += source(name, text)
    # A newline in a module's name is one of the intended differences in the outline.
    for name in names[1:]: wrong += source(name, "fn main(x: Int) { x }\n", TARGETS[1:] if "\n" in name or "\u2028" in name else TARGETS)
    listing = run(RUST + ["--list-targets"], "/")[0].decode().splitlines(True)
    rust = [i for i, l in enumerate(listing) if l.startswith("rust ")][0]
    if "".join(l for i, l in enumerate(listing) if i not in (rust, rust + 1)) != run(BLOOD + ["--list-targets", "--force"], "/")[0].decode(): wrong.append("--list-targets")
    print(f"arguments: {len(lines) + 1} command lines, {len(sources)} sources from a file and standard input, {len(names)} file names")
    return wrong


def source(name, text, targets=TARGETS):
    p = Pair()
    data = text.encode("latin1") if text == "\xff" else text.encode()
    if name != "-": p.both(lambda s: write(s, name, data))
    for t in targets: p.bind("--target", t, "--out", "gen/" + t, "./" + name if name != "-" else "-", stdin=data if name == "-" else b"")
    return p.done()


# --- generated contracts ---------------------------------------------------------------------------------

ODD = ["restock_all", "RestockAll", "HTTPServer", "utf8String", "9lives", "", "_", "__", "class", "Class", "type", "default", "constructor", "Promise", "Error", "Object", "Record", "JSON", "AbortSignal", "Readonly", "ReadonlyArray", "self", "'a", "a-b", "a.b", "a b",
       "größe", "ŉa", "ßZ", "ǆ", "ǅa", "İI", "ⅷ2B", "𝐀b", "日本", "a\nb", "a\u2028b", "a*/b", "`x`", "\"q\"", "\\n", "\x07", "\x7f", "\x85", "$t", "$Effect.x", "$Option.y", "context", "handlers", "options", "program", "_tag", "tag", "x", "X", "x1", "x_1", "X1", "aB", "a_b", "A_B", "ab_2", "ab", "ab"]


# What no target reads, so the port does not either.
UNREAD = {"visibility", "modules", "module", "role", "id", "of"}
# A cycle of included interfaces, which the checker refuses, overflows the reference's stack.
KEPT = UNREAD | {"includes"}


class Contracts:
    def __init__(self, seed):
        self.r = random.Random(seed)

    def name(self):
        r = self.r
        if r.random() < 0.5: return r.choice(["abs", "play", "Log", "Store", "Sku", "Item", "count", "read_line", "write", "Missing", "Line", "State"]) + r.choice(["", "", "2", "_x"])
        if r.random() < 0.8: return r.choice(ODD)
        return "".join(chr(r.choice([r.randint(32, 126), r.randint(0xC0, 0x24F), r.randint(0x370, 0x52F), r.randint(0x1E00, 0x1FFF), r.randint(0x2100, 0x214F), r.randint(0x2160, 0x2188), r.randint(0x1D400, 0x1D6A5)])) for _ in range(r.randint(1, 6)))

    def some(self, make, most): return [make() for _ in range(self.r.randint(0, most))]

    def declarations(self, most):
        out = {}
        for _ in range(self.r.randint(0, most)):
            name, module = self.name(), self.r.choice(["m", "m", "ledger", "geometry/shapes", "std/list"])
            # The reference gives a type and an error or effect of one key one name (differences/bind.md).
            if (name, module) in self.keys: continue
            self.keys.add((name, module))
            out[name if module == "m" else f"{name}@{module}"] = {"name": name, "module": module, "visibility": "public"}
        return out

    def ty(self, depth=0):
        r = self.r
        deep = r.random() < (0.6 if depth < 4 else 0)
        if not deep:
            k = r.random()
            if k < 0.75: return {"kind": r.choice(["int", "float", "string", "bool", "unit", "never", "range"])}
            if k < 0.95: return {"kind": "var", "name": r.choice(["T", "K", "'a", "class", "Log"])}
            if k < 0.955: return {"kind": "unknown"}
            if k < 0.96: return {"kind": "view", "name": "Stepped"}
            if k < 0.965: return {"kind": "internal", "of": "handler", "text": "handler `x`"}
            return {"kind": "error", "errors": r.sample(sorted(self.d["errors"]), min(len(self.d["errors"]), r.randint(0, 2)))}
        k = r.choice(["tuple", "list", "option", "result", "record", "named", "named"] + ["function", "capability"] * (r.random() < 0.02))
        sub = lambda: self.ty(depth + 1)
        errors = r.sample(sorted(self.d["errors"]), min(len(self.d["errors"]), r.randint(0, 3)))
        if k == "tuple": return {"kind": k, "items": [sub() for _ in range(r.randint(0, 3))]}
        if k in ("list", "option"): return {"kind": k, "item": sub()}
        if k == "result": return {"kind": k, "ok": sub(), "errors": errors}
        if k == "record": return {"kind": k, "fields": [{"name": self.name(), "type": sub()} for _ in range(r.randint(0, 4))], "rest": {"kind": "var", "name": "r"} if r.random() < 0.01 else None}
        if k == "function": return {"kind": k, "params": [sub()], "result": sub(), "requires": sorted(self.d["effects"])[:r.randint(0, 2)]}
        if k == "capability" and self.d["effects"]: return {"kind": k, "effect": r.choice(sorted(self.d["effects"]))}
        if self.d["types"]: return {"kind": "named", "ref": r.choice(sorted(self.d["types"])), "args": [sub() for _ in range(r.choice([0, 0, 1, 2]))]}
        return {"kind": "int"}

    def written(self): return self.r.choice([None, None, "Int", "List<Sku>", *sorted(self.d["types"])])

    def field(self, positional=False): return {"name": None if positional else self.name(), "type": self.ty(), "written": self.written()}

    def fields(self, most):
        positional = self.r.random() < 0.3
        return self.some(lambda: self.field(positional), most)

    def params(self): return self.some(lambda: self.r.choice(["T", "K", "'a", "class", self.name()]), 2) if self.r.random() < 0.4 else []

    def document(self):
        r = self.r
        self.keys = set()
        self.d = {"effects": self.declarations(3), "types": self.declarations(5), "errors": self.declarations(3)}
        for d in self.d["types"].values():
            d["kind"] = r.choice(["union", "union", "alias"])
            d["type_params"] = self.params()
            if d["kind"] == "alias": d["target"] = self.ty()
            else: d["alternatives"] = None if r.random() < 0.2 else self.some(lambda: {"name": self.name(), "owner": r.choice(sorted(self.d["types"])), "fields": self.fields(3)}, 4)
        for d in self.d["errors"].values(): d["fields"] = self.fields(3)
        for d in self.d["effects"].values():
            if r.random() < 0.1:
                d["declared"] = False
                continue
            d.update(type_params=self.params(), keys=r.randint(0, 2), includes=[], operations=self.some(lambda: {"name": self.name(), "params": self.fields(3), "answer": self.ty(), "written_answer": self.written()}, 4))
        # Included operations are listed after an effect's own; includes do not form a cycle.
        order = sorted(self.d["effects"])
        for i, k in enumerate(order):
            d = self.d["effects"][k]
            for o in order[:i]:
                if "operations" in d and r.random() < 0.4:
                    d["includes"].append(o)
                    d["operations"] += self.d["effects"][o].get("operations", [])
        entries = [self.entry() for _ in range(r.randint(1, 4))]
        return {"contract": "telos.host-contract", "version": 1, "compatibility": {"implementation": "telos-rust 0.0.0", "std": r.choice(["0.4.0", "a\nb"])}, "module": self.module(), "modules": [], "entries": entries, **self.d}

    def module(self): return self.name() if self.r.random() < 0.5 else "main"

    def entry(self):
        r = self.r
        requires = r.sample(sorted(self.d["effects"]), min(len(self.d["effects"]), r.randint(0, 3)))
        generic = [e for e in requires if self.d["effects"][e].get("type_params")]
        instances = [{"effect": e, "args": [{"kind": r.choice(["int", "string"])} if r.random() < 0.8 else self.ty(3) for _ in self.d["effects"][e]["type_params"]]} for e in generic if r.random() < 0.98]
        params = self.fields(3)
        return {"name": self.name(), "module": "m", "visibility": "private", "type": "fn() -> *//\n", "type_params": self.params(), "params": params, "result": None if r.random() < 0.02 else self.ty(), "written_result": self.written(), "requires": requires,
                "row": r.choice(["declared", "inferred"]), "instances": instances, "callback_params": [i for i in range(len(params)) if r.random() < 0.1], "start": "start" if requires or r.random() < 0.05 else "call", "unsupported": []}

    def places(self, j, at=()):
        yield at
        for k, v in (j.items() if isinstance(j, dict) else enumerate(j) if isinstance(j, list) else ()): yield from self.places(v, at + (k,))

    def changed(self, doc):
        """`doc` with one to three edits anywhere."""
        doc, r = copy.deepcopy(doc), self.r
        for _ in range(r.randint(1, 3)):
            at = r.choice([p for p in self.places(doc) if p and not KEPT & set(p)])
            holder = doc
            for k in at[:-1]: holder = holder[k]
            how = r.random()
            if how < 0.25: holder.pop(at[-1])
            # serde reads a number as the index of a kind; nothing writes one.
            elif how < 0.5: holder[at[-1]] = r.choice([None, "x" if at[-1] == "kind" else 1, "x", [], {}, True, "Sku", {"kind": "int"}])
            elif how < 0.7 and isinstance(holder, list): holder.insert(at[-1], copy.deepcopy(r.choice(holder)))
            elif isinstance(holder, dict): holder[r.choice(["new", "name", "kind", "written", "Zed", "params"])] = copy.deepcopy(holder[at[-1]])
        return doc


def heading(case):
    """The outline's heading as the reference and the port write the module's name (differences/bind.md)."""
    name = json.loads(case["contract"])["module"]
    escaped = "".join(f"\\u{{{ord(x):04X}}}" if ord(x) < 32 or 127 <= ord(x) < 160 or x in "\u2028\u2029" else x for x in name)
    return f"\n# Host surface of `{name}`\n", f"\n# Host surface of `{escaped}`\n"


def contracts(count, seed):
    c, cases = Contracts(seed), []
    text = lambda d: json.dumps(d, ensure_ascii=c.r.random() < 0.5)
    for i in range(count):
        doc = c.document()
        doc["modules"] = [{"id": doc["module"], "role": "entry"}]
        options = [["package", c.r.choice(["@t/js", "é\u2028", "a\"b"])]] if c.r.random() < 0.1 else []
        for t in TARGETS: cases.append({"target": t, "options": options if t != "outline" else [], "contract": text(doc)})
        other = c.changed(doc)
        cases.append({"contract": text(doc), "found": text(other)})
        # The command never generates bindings for no entries.
        if other.get("entries") != []: cases.append({"target": c.r.choice(TARGETS), "options": [], "contract": text(other)})
    with tempfile.NamedTemporaryFile("w", suffix=".jsonl", encoding="utf-8") as f:
        f.write("".join(json.dumps(x) + "\n" for x in cases))
        f.flush()
        with ThreadPoolExecutor(2) as pool: made = list(pool.map(lambda b: subprocess.run([b, f.name], capture_output=True), (REF, LINES)))
    for b, m in zip(("reference", "port"), made):
        if m.returncode: return [f"contracts: the {b} ended with {m.returncode}: {m.stderr.decode()[-500:]}"]
    split = lambda m: [x.split("\n", 1)[1] for x in ("\n" + m.stdout.decode()).split("\ncase ")[1:]]
    rust, blood = split(made[0]), split(made[1])
    wrong, kinds, loose = [], {}, 0
    for i, case in enumerate(cases):
        r, b = rust[i], blood[i]
        kind = "differences" if "found" in case else "refused" if r.startswith("error: ") else case["target"]
        kinds[kind] = kinds.get(kind, 0) + 1
        if kind == "outline": r = r.replace(*heading(case))
        if r == b: continue
        malformed = "error: malformed host contract: "
        # serde's words for a document of another shape are its own.
        if r.startswith(malformed) and b.startswith(malformed) and "which it does not hold" not in r:
            loose += 1
            continue
        # References the port does not need (differences/bind.md).
        if r.startswith(malformed) and re.search(r"(\.owner|\.instances\[.*\]) names type ", r): continue
        d = next((k for k, (x, y) in enumerate(zip(r.splitlines(), b.splitlines())) if x != y), 0)
        wrong.append(f"contract {i} (seed {seed}, {case.get('target', 'found')}), line {d}\n--- rust\n{chr(10).join(r.splitlines()[d:d + 1])[:600]}\n--- blood\n{chr(10).join(b.splitlines()[d:d + 1])[:600]}")
    print(f"contracts: seed {seed}, {len(cases)} answers {dict(sorted(kinds.items()))}, {loose} refused in other words")
    return wrong if len(rust) == len(blood) == len(cases) else ["contracts: the answers do not line up"]


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--count", type=int, default=2000)
    p.add_argument("--seed", type=int, default=1)
    p.add_argument("--show", type=int, default=10, help="print the first N differences")
    p.add_argument("what", nargs="?", choices=("programs", "directory", "arguments", "contracts"))
    p.add_argument("files", nargs="*")
    a = p.parse_args()
    wrong = []
    if a.what in (None, "arguments"): wrong += arguments()
    if a.what in (None, "contracts"): wrong += contracts(a.count, a.seed)
    if a.what in (None, "directory"): wrong += directory()
    if a.what in (None, "programs"): wrong += programs(a.files)
    for w in wrong[: a.show]: print("===", w)
    print(f"different: {len(wrong)}")
    sys.exit(1 if wrong else 0)


if __name__ == "__main__":
    main()
