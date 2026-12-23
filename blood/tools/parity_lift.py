#!/usr/bin/env python3
"""Compare the AST-to-AST passes of the checker with Rust's, on the programs they produce.

    blood build telos.lift.main -o out/lift
    (cd tools/reference/lift-ref && cargo build --release --offline -j2)
    python3 tools/parity_lift.py [--mutations N --seed S] [--keep DIR] [--show N] [--admit] [FILE...]

The reference (tools/reference/lift-ref) runs the Rust checker and prints the program after each
pass, as the artifact encoding's length and hash, with the decisions of the checker the passes
consume. The Blood side parses the same sources, runs its own passes on the same decisions and must
print the same lines. Without FILE the comparison set is conformance, examples, test/lang and
/tmp/extracted (tools/extract_programs.py); programs with imports or syntax errors are left out.
With --admit the Blood checker decides everything itself, and only the programs that the load gate
(`admit`, with the completions) and the unchecked entry point (`prepare`) return are compared.
With --mutations the same is done on token mutations of those files.
"""
import argparse, collections, glob, os, random, subprocess, sys

from mutate import corpus, mutate

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(os.path.dirname(HERE))


def blocks(text):
    """The `>` lines of each file, and whether the reference ran its passes."""
    out = {}
    for block in text.split("file\t")[1:]:
        path, _, rest = block.partition("\n")
        lines = rest.splitlines()
        skipped = next((l[2:] for l in lines if l in ("< syntax", "< unreadable", "< panic") or l.startswith("< unported")), None)
        out[path] = ([l for l in lines if l.startswith("> ")], skipped)
    return out


def run(a, files, extra=()):
    mode = ["--admit"] if a.admit else []
    listing, dump = os.path.join(a.keep, "files"), os.path.join(a.keep, "rust.txt")
    open(listing, "w").write("".join(f"{f}\n" for f in files))
    with open(dump, "w") as f:
        r = subprocess.run([a.rust, *mode, *extra, "--list", listing], stdout=f, stderr=subprocess.PIPE, text=True)
    if r.returncode:
        sys.exit(f"the reference failed ({r.returncode}): {r.stderr[-800:]}")
    b = subprocess.run([a.binary, *mode, dump, *extra], capture_output=True, text=True)
    if b.returncode:
        print(f"blood exit {b.returncode}: {b.stderr[-800:]}")
    return blocks(open(dump).read()), blocks(b.stdout)


def show(a, path):
    """The first differing line, and the two trees when it is a program."""
    want, got = (x[path][0] for x in run(a, [path], ("--hex",)))
    for i in range(max(len(want), len(got))):
        w, g = (x[i] if i < len(x) else "(no line)" for x in (want, got))
        if w == g:
            continue
        print(f"=== {path}")
        if w.split("\t")[0] != g.split("\t")[0] or len(w) < 200:
            print(f"rust:  {w[:300]}\nblood: {g[:300]}")
            return
        print(f"trees after {w.split(chr(9))[0][2:]}")
        names = []
        for side, line in (("rust", w), ("blood", g)):
            names.append(os.path.join(a.keep, f"{side}.tree"))
            open(names[-1] + "c", "wb").write(bytes.fromhex(line.split("\t")[1]))
            open(names[-1], "w").write(subprocess.run([a.rust, "--show", names[-1] + "c"], capture_output=True, text=True).stdout)
        print("\n".join(subprocess.run(["diff", "-U6", *names], capture_output=True, text=True).stdout.splitlines()[:80]))
        return


def main():
    p = argparse.ArgumentParser()
    p.add_argument("--binary", default=os.path.join(ROOT, "blood/out/lift"))
    p.add_argument("--rust", default=os.path.join(HERE, "reference/lift-ref/target/release/lift-ref"))
    p.add_argument("--mutations", type=int, default=0)
    p.add_argument("--seed", type=int, default=1)
    p.add_argument("--keep", default="/tmp/parity-lift")
    p.add_argument("--show", type=int, default=0, help="explain the first N different programs")
    p.add_argument("--admit", action="store_true", help="compare the whole pipeline instead of each pass")
    p.add_argument("files", nargs="*")
    a = p.parse_args()
    os.makedirs(a.keep, exist_ok=True)
    files = [os.path.abspath(f) for f in a.files] or [f for g in ("conformance/**/*.telos", "examples/**/*.telos", "test/lang/**/*.telos")
             for f in sorted(glob.glob(os.path.join(ROOT, g), recursive=True))] + sorted(glob.glob("/tmp/extracted/*.telos"))
    if a.mutations:
        rng, texts, mutated = random.Random(a.seed), corpus(files), []
        for i in range(a.mutations):
            text = mutate(rng, rng.choice(texts))
            if text is None:
                continue
            mutated.append(os.path.join(a.keep, f"m{i}.telos"))
            open(mutated[-1], "w").write(text)
        files = mutated
    want, got = run(a, files)
    skipped = collections.Counter(s for _, s in want.values() if s)
    for path, (_, reason) in got.items():
        if reason:
            want[path] = ([], reason)
            skipped["unported"] += 1
    stages, wrong, same = collections.defaultdict(lambda: [0, 0]), [], 0
    for path, (lines, reason) in want.items():
        if reason:
            continue
        ours = got.get(path, ([], None))[0]
        if ours == lines:
            same += 1
        else:
            wrong.append(path)
        for i, line in enumerate(lines):
            stages[line.split("\t")[0][2:]][0 if i < len(ours) and ours[i] == line else 1] += 1
    print(f"programs {len(files)}: identical {same}, different {len(wrong)}, left out {dict(skipped)}")
    for stage, (equal, unequal) in stages.items():
        print(f"  {stage:12} identical {equal:6}  different {unequal}")
    for f in wrong[:20]:
        print(f"  different {f}")
    for f in wrong[:a.show]:
        show(a, f)
    sys.exit(1 if wrong else 0)


main()
