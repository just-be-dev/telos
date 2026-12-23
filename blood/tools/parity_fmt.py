#!/usr/bin/env -S python3 -I
"""Compare the Blood formatter with `telos fmt`: messages, exit statuses and every formatted byte.

    blood build telos.main -o out/telos
    python3 -I tools/parity_fmt.py [--damaged N] [--mutants N] [--seed S] [--keep DIR] [--show N] [--no-cli] [--time]

The programs are every .telos file of the repository, those tools/extract_programs.py finds in Rust tests and
Markdown, the ```telos fences scripts/telos-examples.ts formats (alone and as a function body, as it does), and the
template literals of the site's and the REPL's examples. --damaged N adds N copies with a damaged layout (white
space, line breaks, comments, bars, `()` before closures, CRLF, tabs, Unicode), --mutants N copies with token edits.

Each side gets the same files: `--check` on all of them, `--write` on a copy of those it can format, and `--check`
again on what that wrote, which must find nothing to do. A program one side refuses with `error[formatter]`, or
whose formatted text the same side formats again to something else, is a bug of that side. One of Rust's is
expected to be fixed here and counted as such (differences/fmt.md); every other difference is a mismatch.

The command line (flags, standard input, missing, unreadable and read-only files, full and closed outputs) is
compared case by case. As root, cases that need permission errors run as `nobody`.
"""
import argparse, glob, os, random, re, shutil, stat, subprocess, sys, tempfile, time

HERE = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
ROOT = os.path.dirname(HERE)
sys.path.insert(0, os.path.join(HERE, "tools"))
from mutate import mutate

RUST = [os.path.join(ROOT, "target/release/telos"), "fmt"]
BLOOD = [os.path.join(HERE, "out/telos"), "fmt"]
FENCE = re.compile(r"^( {0,3})(`{3,}|~{3,})[ \t]*([^\s`~]*)([^`]*)$")
PIECE = re.compile(r'[ \t\r\n]+|//[^\n]*|"(?:[^"\\\n]|\\.)*"|[A-Za-z_]\w*|\d+|->|=>|==|!=|<=|>=|&&|\|\||\|>|<\||<-|\?\?|\?\.|\.\.|.', re.S)


# --- programs ---------------------------------------------------------------------------------------------------

def read(path):
    return open(path, "rb").read()


def fences(text):
    """The ```telos fences of a Markdown file, by the rules of scripts/telos-examples.ts."""
    lines, i = text.split("\n"), 0
    while i < len(lines):
        m = FENCE.match(lines[i])
        if m:
            indent, marker, language, _ = m.groups()
            close = re.compile("^ {0,3}%s{%d,}\\s*$" % (re.escape(marker[0]), len(marker)))
            j = i + 1
            while j < len(lines) and not close.match(lines[j]):
                j += 1
            if language == "telos" and j > i + 1:
                yield "\n".join(l.removeprefix(indent) for l in lines[i + 1:j]) + "\n"
            i = j
        i += 1


def corpus(tmp):
    """Every program, as bytes, without repetitions."""
    skip = ("/node_modules/", "/target/", "/out/")
    find = lambda pattern: sorted(f for f in glob.glob(os.path.join(ROOT, pattern), recursive=True) if not any(s in f for s in skip))
    count, seen = {}, {}
    def add(kind, programs):
        n = len(seen)
        for p in programs:
            seen.setdefault(p, kind)
        count[kind] = len(seen) - n
    add("repository", map(read, find("**/*.telos")))
    out = os.path.join(tmp, "extracted")
    subprocess.run([sys.executable, "-I", os.path.join(HERE, "tools/extract_programs.py"), out], check=True, capture_output=True)
    add("extracted", (read(os.path.join(out, f)) for f in sorted(os.listdir(out))))
    found = [p for f in find("**/*.md") for p in fences(read(f).decode())]
    body = lambda p: "fn __snippet__() {\n%s}\n" % "".join("    " * (l != "\n") + l for l in p.splitlines(True))
    add("fences", (q.encode() for p in found for q in (p, body(p))))
    literal = re.compile(r"`((?:[^`\\$]|\\.|\$(?!\{))*)`", re.S)
    unescape = lambda s: re.sub(r"\\(.)", lambda m: {"n": "\n", "t": "\t"}.get(m[1], m[1]), s, flags=re.S)
    ts = [unescape(m[1]) for f in find("site/**/*.ts") + find("repl/*.ts") for m in literal.finditer(read(f).decode())]
    add("embedded", (q.encode() for p in ts if "\n" in p or "(" in p for q in (p, body(p + "\n"))))
    print("programs:", ", ".join(f"{n} {k}" for k, n in count.items()))
    return list(seen)


def damage(rng, text):
    """`text` with another layout, mostly without changing its tokens."""
    pieces = PIECE.findall(text)
    blank = lambda p: p[0] in " \t\r\n"
    rate = rng.choice([0.03, 0.15, 0.5, 1])
    ways = rng.sample(["indent", "space", "break", "join", "blank", "comment", "bar", "call", "crlf", "unicode"], rng.randint(1, 4))
    out = []
    for i, p in enumerate(pieces):
        hit = lambda way, r=rate: way in ways and rng.random() < r
        after = pieces[i + 1] if i + 1 < len(pieces) else ""
        before = out[-1] if out else ""
        if blank(p):
            if "\n" in p:
                if hit("indent"): p = "\n" * p.count("\n") + rng.choice(["", " ", "\t", "   ", " " * rng.randint(0, 20), "\t \t"])
                if hit("blank"): p = "\n" * rng.randint(1, 4) + " " * rng.randint(0, 9)
                # Where a line break cannot matter to the parser, most of the time.
                if hit("join") and not before.startswith("//") and (before[-1:] in list("{([,|=") or after[:1] in list("})]|") or rng.random() < 0.05): p = rng.choice(["", " ", "  "])
            elif hit("space"): p = rng.choice([" ", "  ", "\t", " \t "]) if before[-1:].isalnum() and after[:1].isalnum() else rng.choice(["", "", " ", "\t", "   "])
            elif hit("break", rate / 4): p = rng.choice(["\n", "\n\n", " \n  "])
        elif not before.startswith("//"):
            if hit("space", rate / 3) and not (before[-1:].isalnum() and p[0].isalnum()): out.append(rng.choice([" ", "\t"]))
            if hit("break", rate / 6): out.append(rng.choice(["\n", "\n\n", "\r\n\t"]))
            if hit("comment", rate / 8): out.append(rng.choice(["// moved\n", " //\n", "\n// own line\n", "\t//x  \r\n", "// \"{ ( é // \n"]))
            if p == "|" and hit("bar"): p = rng.choice(["", "\n|", "|", "| \n"])
            if p == "=" and hit("bar", rate / 2): p = rng.choice(["= |", "=\n|", "= |\n"])
            if p in ("{", "fn") and hit("call", rate / 3): p = rng.choice(["()", "( )", " (\n)", "()()"]) + rng.choice([" ", "", "\n"]) + p
        if p.startswith("//") and hit("unicode"): p += rng.choice([" é", " 👩‍👩‍👧", " \u2028", " \u00a0", " \ufeff", "\r"])
        if p.startswith('"') and hit("unicode", rate / 2): p = p[:-1] + rng.choice(["é", "👍", "\u202e", " // ", "\t"]) + '"'
        out.append(p)
    text = "".join(out)
    if "crlf" in ways: text = re.sub(r"\r?\n", lambda _: "\r\n" if rng.random() < rate + 0.2 else "\n", text)
    if "unicode" in ways and rng.random() < 0.03: text = rng.choice(["\ufeff", "\u00a0", "é"]) + text
    return text


# --- formatting -------------------------------------------------------------------------------------------------

def call(command, cwd, **options):
    r = subprocess.run(command, cwd=cwd, capture_output=True, timeout=600, **options)
    # The port's usage text lists the commands it has.
    return r.returncode, r.stdout, r.stderr.split(b"\nusage: ")[0] if r.returncode == 64 else r.stderr


def survey(binary, folder, names):
    """`--check` of `names`: what each prints. A formatter that gives up on one is asked again about the rest."""
    said, left = {n: b"" for n in names}, list(names)
    while left:
        code, out, err = call([*binary, "--check", *left], folder)
        assert not out and code in (0, 1, 70), (binary, code, out[:200], err[-300:])
        # Not splitlines: a message may quote a CR.
        lines = err.split(b"\n")[:-1]
        for line in lines:
            said[line.partition(b":")[0].decode()] += line + b"\n"
        if (code == 0) != (err == b""): sys.exit(f"{binary[0]}: exit {code} with {err[:200]}")
        if code != 70: break
        left = left[left.index(lines[-1].partition(b":")[0].decode()) + 1:]
    return said


def formatted(binary, folder, texts):
    """For each text what `--check` prints, the formatted text (or None), and whether formatting is stable."""
    if os.path.isdir(folder): shutil.rmtree(folder)
    os.makedirs(folder)
    names = [f"{i}.telos" for i in range(len(texts))]
    for n, t in zip(names, texts):
        with open(os.path.join(folder, n), "wb") as f: f.write(t)
    said = survey(binary, folder, names)
    good = [n for n in names if b": error[" not in said[n]]
    if good:
        code, out, err = call([*binary, "--write", *good], folder)
        assert (code, out, err) == (0, b"", b""), (binary, code, err[-300:])
    again = survey(binary, folder, good)
    results = []
    for n, t in zip(names, texts):
        text = read(os.path.join(folder, n))
        if n not in again:
            assert text == t, f"{binary[0]} --write changed a file it refuses"
        elif (text == t) != (said[n] == b""): sys.exit(f"{binary[0]}: --check and --write disagree")
        results.append((said[n].partition(b":")[2], text if n in again else None, again.get(n) == b""))
    return results


def compare(texts, tmp, tally, report):
    for at in range(0, len(texts), 400):
        chunk = texts[at:at + 400]
        rust, blood = (formatted(b, os.path.join(tmp, side), chunk) for b, side in ((RUST, "rust"), (BLOOD, "blood")))
        for text, r, b in zip(chunk, rust, blood):
            refused = lambda x: b"error[formatter]" in x[0]
            broken = lambda x: refused(x) or x[1] is not None and not x[2]
            tally["programs"] += 1
            if broken(b): kind = "Blood is wrong"
            elif r == b: kind = "same text" if b[1] is not None else "same syntax error"
            elif broken(r): kind = "Rust refused, fixed" if refused(r) else "Rust unstable, fixed"
            else: kind = "mismatch"
            tally[kind] += 1
            if not kind.startswith("same"): report(kind, text, r, b)


# --- the command line -------------------------------------------------------------------------------------------

UGLY = b"fn f(x:Int){x+1}"
NEAT = b"fn f(x: Int) {\n    x + 1\n}\n"


def world(folder):
    """A folder with one file of each kind."""
    if os.path.isdir(folder):
        subprocess.run(["chmod", "-R", "u+rwx", folder])
        shutil.rmtree(folder)
    os.makedirs(os.path.join(folder, "locked"))
    def put(name, data, mode=0o644):
        path = os.path.join(folder, name)
        with open(path, "wb") as f: f.write(data)
        os.chmod(path, mode)
    put("ugly.telos", UGLY); put("ugly2.telos", UGLY + b"// x", 0o755); put("neat.telos", NEAT)
    put("bad.telos", b"fn f( {\n"); put("bad2.telos", "fn f() {\n  \"é👍\" @ }".encode()); put("empty.telos", b""); put("blank.telos", b" \r\n\t")
    put("latin.telos", b"// caf\xe9\n"); put("late.telos", b"x" * 70000 + b"\xff"); put("readonly.telos", UGLY, 0o444); put("secret.telos", UGLY, 0o200)
    put("odd\nname.telos", UGLY); put("-dash.telos", UGLY); put("bom.telos", b"\xef\xbb\xbf" + UGLY)
    put("locked/ugly.telos", UGLY, 0o666); os.chmod(os.path.join(folder, "locked"), 0o555)
    os.symlink("ugly.telos", os.path.join(folder, "link.telos")); os.symlink("nowhere", os.path.join(folder, "dangling.telos"))
    os.symlink("loop.telos", os.path.join(folder, "loop.telos")); os.link(os.path.join(folder, "ugly2.telos"), os.path.join(folder, "hard.telos"))
    os.symlink("readonly.telos", os.path.join(folder, "to-readonly.telos"))
    if os.geteuid() == 0: subprocess.run(["chown", "-R", "nobody", folder], check=True)


CASES = [[], ["--check"], ["--write"], ["--"], ["ugly.telos"], ["neat.telos"], ["empty.telos"], ["blank.telos"], ["bom.telos"], ["bad.telos"], ["bad2.telos"], ["-"],
    ["nothing.telos"], ["."], ["neat.telos/x"], [""], ["latin.telos"], ["late.telos"], ["dangling.telos"], ["loop.telos"], ["x" * 300], ["secret.telos"], ["link.telos"], ["odd\nname.telos"],
    ["--", "-dash.telos"], ["-dash.telos"], ["--", "-"], ["--", "--check"], ["--check", "--", "--write"], ["--bogus", "a"], ["-x"], ["--check=1", "a"], ["neat.telos", "ugly.telos"],
    ["--check", "--write", "a"], ["--write", "--check", "a"], ["--check", "--check", "neat.telos"], ["neat.telos", "--check"], ["--write", "-"], ["--check", "-", "-"], ["--check", "-"], ["-", "-"],
    ["--check", "neat.telos"], ["--check", "ugly.telos"], ["--check", "ugly.telos", "nothing.telos", "bad.telos", "-", "neat.telos", "latin.telos", "ugly2.telos"],
    ["--write", "ugly.telos"], ["--write", "neat.telos"], ["--write", "ugly.telos", "ugly2.telos"], ["--write", "ugly.telos", "bad.telos"], ["--write", "ugly.telos", "nothing.telos"],
    ["--write", "ugly.telos", "ugly.telos", "./ugly.telos"], ["--write", "link.telos"], ["--write", "link.telos", "ugly.telos"], ["--write", "hard.telos"], ["--write", "readonly.telos"],
    ["--write", "to-readonly.telos"], ["--write", "ugly.telos", "readonly.telos", "ugly2.telos"], ["--write", "locked/ugly.telos"], ["--write", "locked/ugly.telos", "ugly.telos"], ["--write", "secret.telos"],
    ["--write", "dangling.telos"], ["--write", "."], ["--write", "empty.telos", "blank.telos"], ["--write", "bom.telos"], ["--write", "--", "-dash.telos"], [b"a\xffb\"\\\n\xe2\x82"], [b"--check", b"\xc3\xa9\xc3"],
    ["--check", b"\xff", "--bogus"]]


# Rust's runtime opens /dev/null in place of a closed standard input and formats an empty program; the port says
# that it cannot read (differences/fmt.md).
EXPECTED = {"['-'] <&-": (1, b"", b"<stdin>: error[read]: Bad file descriptor (os error 9)\n")}


def snapshot(folder):
    """Names, modes, targets and contents."""
    out = {}
    for base, folders, files in os.walk(folder):
        for n in folders + files:
            p = os.path.join(base, n)
            s = os.lstat(p)
            what = os.readlink(p) if stat.S_ISLNK(s.st_mode) else read(p) if stat.S_ISREG(s.st_mode) else ""
            out[os.path.relpath(p, folder)] = (oct(s.st_mode), s.st_nlink, s.st_uid, what)
    return out


def command_line(tmp, tally, report):
    drop = {}
    if os.geteuid() == 0:
        # The binaries may lie where nobody cannot look.
        os.chmod(tmp, 0o755)
        drop = {"user": "nobody"}
    copies = []
    for i, binary in enumerate((RUST, BLOOD)):
        path = os.path.join(tmp, f"bin{i}")
        shutil.copy(binary[0], path)
        os.chmod(path, 0o755)
        copies.append([path, *binary[1:]])
    folder = os.path.join(tmp, "world")
    def check(name, act):
        seen = []
        for binary in copies:
            world(folder)
            seen.append((act(binary), snapshot(folder)))
        tally["command lines"] += 1
        if EXPECTED.get(str(name)) == seen[1][0] and seen[0] != seen[1]: tally["expected difference"] += 1
        elif seen[0] != seen[1]:
            tally["mismatch"] += 1
            changed = {k: [s[1].get(k) for s in seen] for k in {**seen[0][1], **seen[1][1]} if seen[0][1].get(k) != seen[1][1].get(k)}
            report("mismatch", str(name).encode(), (seen[0][0], None, None), (seen[1][0], None, changed or None))
    for args in CASES:
        check(args, lambda b: call([*b, *args], folder, input=UGLY, **drop))
    for name, data in {"empty": b"", "blank": b"\n \n", "bad": b"fn (", "not UTF-8": b"// \xff", "large": NEAT * 20000}.items():
        check(f"- {name}", lambda b: call([*b, "-"], folder, input=data, **drop))
        check(f"--check - {name}", lambda b: call([*b, "--check", "-"], folder, input=data, **drop))
    def outputs(redirect, args):
        return lambda b: call(["sh", "-c", f'"$@" {redirect}', "sh", *b, *args], folder, stdin=subprocess.DEVNULL, **drop)
    for redirect in ("> /dev/full", "2> /dev/full", ">&-", "2>&-", "<&-", "> /dev/full 2>&1"):
        for args in (["ugly.telos"], ["empty.telos"], ["bad.telos"], ["--check", "ugly.telos", "bad.telos"], ["--write", "ugly.telos"], ["--write", "ugly.telos", "bad.telos"], ["-"], ["nothing.telos"], ["--bogus"]):
            check(f"{args} {redirect}", outputs(redirect, args))
    def closed_pipe(b):
        r, w = os.pipe()
        os.close(r)
        try: return subprocess.run([*b, "-"], cwd=folder, input=NEAT * 20000, stdout=w, stderr=subprocess.PIPE, **drop)
        finally: os.close(w)
    check("closed pipe", lambda b: (lambda p: (p.returncode, p.stderr))(closed_pipe(b)))


def speed(texts, tmp):
    """The whole repository in one command, best and median of 7, and one small file."""
    files = subprocess.run(["git", "ls-files", "*.telos"], cwd=ROOT, capture_output=True, text=True, check=True).stdout.split()
    size = sum(os.path.getsize(os.path.join(ROOT, f)) for f in files)
    for what, args, n in ((f"{len(files)} files, {size / 1e6:.2f} MB, --check", ["--check", *files], 7), ("examples/atm.telos", ["examples/atm.telos"], 21)):
        for side, binary in (("Rust", RUST), ("Blood", BLOOD)):
            times = []
            for _ in range(n):
                start = time.perf_counter()
                subprocess.run([*binary, *args], cwd=ROOT, capture_output=True)
                times.append(1000 * (time.perf_counter() - start))
            times.sort()
            print(f"{what}: {side} median {times[n // 2]:.1f} ms, best {times[0]:.1f} ms")


def main():
    p = argparse.ArgumentParser()
    p.add_argument("--damaged", type=int, default=0)
    p.add_argument("--mutants", type=int, default=0)
    p.add_argument("--seed", type=int, default=1)
    p.add_argument("--keep", help="write the programs that differ here")
    p.add_argument("--show", type=int, default=5)
    p.add_argument("--no-cli", action="store_true")
    p.add_argument("--time", action="store_true")
    o = p.parse_args()
    tally = dict.fromkeys(["programs", "same text", "same syntax error", "Rust refused, fixed", "Rust unstable, fixed", "Blood is wrong", "mismatch", "command lines", "expected difference"], 0)
    shown = dict.fromkeys(tally, 0)
    if o.keep: os.makedirs(o.keep, exist_ok=True)
    def report(kind, text, r, b):
        shown[kind] += 1
        if o.keep:
            with open(os.path.join(o.keep, f"{kind.replace(' ', '-').replace(',', '')}-{shown[kind]}.telos"), "wb") as f: f.write(text)
        if shown[kind] <= o.show: print(f"--- {kind}\n{text.decode(errors='replace')[:1500]}\n  Rust:  {str(r)[:1500]}\n  Blood: {str(b)[:1500]}")
    with tempfile.TemporaryDirectory(prefix="parity-fmt-") as tmp:
        texts = corpus(tmp)
        if o.time: return speed(texts, tmp)
        compare(texts, tmp, tally, report)
        rng = random.Random(o.seed)
        sources = [t for t in (x.decode() for x in texts) if t.strip() and len(t) < 20000]
        # Small programs survive more damage.
        small = [t for t in sources if len(t) < 500]
        pick = lambda: rng.choice(rng.choice([small, small, sources]))
        damaged = (damage(rng, pick()) for _ in range(o.damaged))
        mutants = (mutate(rng, pick()) or "" for _ in range(o.mutants))
        for stream, n in ((damaged, o.damaged), (mutants, o.mutants)):
            for _ in range(0, n, 2000): compare([t.encode() for t, _ in zip(stream, range(2000))], tmp, tally, report)
        if not o.no_cli: command_line(tmp, tally, report)
    print(", ".join(f"{k}: {v}" for k, v in tally.items()))
    return 1 if tally["mismatch"] or tally["Blood is wrong"] else 0


sys.exit(main())
