#!/usr/bin/env -S python3 -I
"""Compare the Blood module linker with telos-modules, before any checking.

    (cd tools/reference/link-ref && cargo build --release --offline)
    blood build telos.link.main -o out/link
    python3 tools/parity_link.py [--mutations N] [--seed S] [--keep DIR] [--show N] [FILE...]

Both sides link each file and write its diagnostics, or the linked program in telos-ir's artifact
encoding with every declaration's names (see tools/reference/link-ref); the outputs must be equal
byte for byte. The default files are the repository's, and the conformance cases whose modules lie in
a directory of the case's name, laid out as the harness does.

--mutations makes N copies of programs that import something, their modules beside them, each with one
to three token edits in one of the files. FILE may be a directory: a module tree whose main.telos is
the entry.

--check compares the two checkers (`out/check --types` and `telos check --types`) on the same programs
instead; programs the port refuses as unported are counted apart.
"""
import argparse, collections, glob, os, random, re, resource, shutil, subprocess, sys, tempfile
from concurrent.futures import ThreadPoolExecutor

# Both sides print a requirement error at its declaration (differences/messages.md).
os.environ["TELOS_AS_RUST"] = "1"

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
HERE = os.path.join(ROOT, "blood")
IMPORT = re.compile(r"^\s*(?:pub\s+)?import\s+([\w/]+)", re.M)
TOKEN = re.compile(r'\s+|//[^\n]*|"(?:[^"\\]|\\.)*"|[A-Za-z_]\w*|\d+|->|=>|==|!=|<=|>=|&&|\|\||\?\?|\?\.|\.\.|.', re.S)
WORDS = {"pub", "opaque", "import", "as", "fn", "let", "type", "effect", "error", "impl", "machine", "for", "requires", "match", "given"}


def read(path):
    return open(path, encoding="utf-8", newline="").read()


def run(binary, files):
    """The record of each file, by path."""
    with tempfile.NamedTemporaryFile("w", suffix=".list") as listing:
        listing.write("\n".join(files) + "\n")
        listing.flush()
        r = subprocess.run([binary, "--list", listing.name], capture_output=True, cwd=ROOT, timeout=600)
    out, records, at = r.stdout, {}, 0
    if r.returncode:
        print(f"{binary}: exit {r.returncode}: {r.stderr.decode()[-300:]}")
    line = lambda i: out[i:out.index(b"\n", i)]
    while at < len(out):
        name = line(at)
        assert name.startswith(b"file "), name[:80]
        start = at = at + len(name) + 1
        head = line(at)
        at += len(head) + 1
        if head.startswith(b"linked "):
            at += int(head[7:]) + 1
        # The next record, or the end.
        while at < len(out) and not line(at).startswith(b"file "):
            at += len(line(at)) + 1
        records[name[5:].decode()] = out[start:at]
    return records


def check(binary, files):
    """What a checker prints for each file, and its exit status."""
    # A mutated program can make a checker run away; it must not take the machine with it.
    limit = lambda: resource.setrlimit(resource.RLIMIT_AS, (4 << 30, 4 << 30))
    def one(f):
        r = subprocess.run([*binary, "--types", f], capture_output=True, cwd=ROOT, timeout=60, preexec_fn=limit)
        return r.stdout + (b"" if r.returncode in (0, 1, 2) else b"[exit %d]\n" % r.returncode)
    return {f: one(f) for f in files}


def shown(record):
    if record is None:
        return "nothing"
    if record.startswith(b"linked "):
        n = int(record[7:record.index(b"\n")])
        skip = record.index(b"\n") + 1 + n
        return f"linked, {n} bytes\n" + record[skip:].decode()
    return record.decode()


def modules_of(entry):
    """The files of `entry`'s graph that lie beside it, by relative path."""
    root, found, todo = os.path.dirname(entry) or ".", {}, [os.path.basename(entry)]
    while todo:
        name = todo.pop()
        path = os.path.join(root, name)
        if name in found or not os.path.isfile(path):
            continue
        found[name] = read(path)
        todo += [f"{m}.telos" for m in IMPORT.findall(found[name]) if not m.startswith("std/")]
    return found


def mutate(rng, files):
    """One to three token edits in one file, with tokens of any file."""
    name = rng.choice(sorted(files))
    tokens = TOKEN.findall(files[name])
    words = [t for f in files.values() for t in TOKEN.findall(f) if re.match(r"[A-Za-z_]", t)]
    solid = [i for i, t in enumerate(tokens) if t.strip() and not t.startswith("//")]
    if not solid or not words:
        return files
    before = dict(zip(solid[1:], solid))
    path = lambda i: tokens[before.get(i, i)] in ("import", "/")
    names = [i for i in solid if re.match(r"[A-Za-z_]", tokens[i]) and tokens[i] not in WORDS and not path(i)] or solid
    heads = [i for i in solid if tokens[i] in ("fn", "type", "effect", "error", "impl", "machine", "import", "pub", "opaque")]
    for _ in range(rng.choice((1, 1, 1, 2, 2, 3))):
        i, op = rng.choice(names), rng.random()
        same = [w for w in words if w[0].isupper() == tokens[i][:1].isupper() and w not in WORDS]
        if op < 0.6 and same:
            tokens[i] = rng.choice(same)
        elif op < 0.75 and same:
            tokens[i] = rng.choice([w for w in words if w not in WORDS]) + "." + rng.choice(same)
        elif op < 0.93 and heads:
            i = rng.choice(heads)
            if tokens[i] in ("pub", "opaque"):
                tokens[i] = ""
            else:
                tokens[i] = rng.choice(["pub ", "pub opaque "] if tokens[i] == "type" else ["pub ", ""]) + tokens[i]
        elif op < 0.96:
            tokens[rng.choice(solid)] = rng.choice(words)
        elif op < 0.98:
            tokens[rng.choice(solid)] = ""
        else:
            j = rng.choice(solid)
            tokens[i], tokens[j] = tokens[j], tokens[i]
    return {**files, name: "".join(tokens)}


def write(where, files):
    for name, text in files.items():
        path = os.path.join(where, name)
        os.makedirs(os.path.dirname(path), exist_ok=True)
        open(path, "w", encoding="utf-8", newline="").write(text)


def main():
    p = argparse.ArgumentParser()
    p.add_argument("--binary", default=os.path.join(HERE, "out/link"))
    p.add_argument("--reference", default=os.path.join(HERE, "tools/reference/link-ref/target/release/link-ref"))
    p.add_argument("--mutations", type=int, default=0)
    p.add_argument("--seed", type=int, default=1)
    p.add_argument("--keep", default="/tmp/parity-link", help="where a mutated program that differs is kept")
    p.add_argument("--check", action="store_true")
    p.add_argument("--show", type=int, default=3)
    p.add_argument("files", nargs="*")
    a = p.parse_args()
    work = tempfile.mkdtemp(prefix="parity-link-")
    files = []
    for f in a.files or sorted(glob.glob(os.path.join(ROOT, "**/*.telos"), recursive=True)):
        f = os.path.abspath(f)
        if "/node_modules/" in f or f.startswith(os.path.join(ROOT, "target")):
            continue
        if os.path.isdir(f):
            f = os.path.join(f, "main.telos")
        files.append(f)
        beside = f.removesuffix(".telos")
        if os.path.isdir(beside) and "/conformance/" in f:
            laid = os.path.join(work, f"c{len(files)}-{os.path.basename(beside)}")
            shutil.copytree(beside, laid)
            shutil.copy(f, os.path.join(laid, "main.telos"))
            files.append(os.path.join(laid, "main.telos"))
    if a.mutations:
        rng = random.Random(a.seed)
        chosen = [f for f in files if a.files or IMPORT.search(read(f))]
        graphs, entries = [modules_of(f) for f in chosen], [os.path.basename(f) for f in chosen]
        files = []
        for i in range(a.mutations):
            k = rng.randrange(len(graphs))
            where = os.path.join(work, f"m{i}")
            write(where, mutate(rng, graphs[k]))
            files.append(os.path.join(where, entries[k]))
    sides = [(run, a.reference), (run, a.binary)]
    if a.check:
        sides = [(check, [os.path.join(ROOT, "target/release/telos"), "check"]), (check, [os.path.join(HERE, "out/check")])]
    with ThreadPoolExecutor(2) as pool:
        want, got = pool.map(lambda side: side[0](side[1], files), sides)
    count, codes, wrong = collections.Counter(), collections.Counter(), []
    for f in files:
        w = want.get(f)
        if a.check and got[f].startswith(b"unported: "):
            count["unported"] += 1
            continue
        if w is None or w != got.get(f):
            wrong.append(f)
            continue
        count[w.split()[-1 if a.check else 0].decode()] += 1
        if a.check or w.startswith(b"rejected"):
            codes.update(re.findall(r"^\S+?:.*?error\[([\w-]+)\]", w.decode(), re.M))
    print(f"files {len(files)}: identical {dict(count)}, wrong {len(wrong)}")
    print(f"diagnostics by code: {dict(codes)}")
    for f in wrong[:a.show]:
        print(f"=== {f}\n--- rust\n{shown(want.get(f))}--- blood\n{shown(got.get(f))}")
    for f in wrong:
        if a.mutations:
            os.makedirs(a.keep, exist_ok=True)
            kept = os.path.join(a.keep, f"{a.seed}-{os.path.basename(os.path.dirname(f))}")
            shutil.copytree(os.path.dirname(f), kept, dirs_exist_ok=True)
            f = os.path.join(kept, os.path.basename(f))
        print(f)
    shutil.rmtree(work)
    sys.exit(1 if wrong else 0)


main()
