#!/usr/bin/env python3
"""Differential test of the checker on mutated programs.

    python3 tools/fuzz_check.py [--seed N] [--count N] [--keep DIR] [--elaboration] [--artifacts] CORPUS_FILE...

`--elaboration` also compares what tools/parity_elaboration.py compares.

Each round takes a program and makes one to three token edits (replace a token by another
of the program or of a fixed list, delete, duplicate or swap), so most results still parse
and many are ill typed. Rust and Blood must print the same text; programs the port refuses
as unported and programs with syntax errors are counted apart.

With --artifacts the two compilers are compared instead (out/compile, out/dump_report and
tools/reference/check-ref; see parity_compile.py): the artifact's bytes, standard error and
the exit status of `telos compile`, and every field of the signatures and interfaces.
"""
import argparse, collections, os, random, re, subprocess, sys

from mutate import completion_edit, corpus, mutate

# Both sides print a requirement error at its declaration (differences/messages.md).
os.environ["TELOS_AS_RUST"] = "1"

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
p = argparse.ArgumentParser()
p.add_argument("--seed", type=int, default=1)
p.add_argument("--count", type=int, default=2000)
p.add_argument("--keep", default="/tmp/fuzz")
p.add_argument("--elaboration", action="store_true")
p.add_argument("--artifacts", action="store_true")
p.add_argument("--completions", type=float, default=0, help="the share of programs that get edits aimed at completion instead")
p.add_argument("--edits", type=int, default=3, help="at most this many edits in one program")
p.add_argument("--words", action="store_true", help="replace names, types, literals and operators only, so that most programs parse")
p.add_argument("corpus", nargs="+")
a = p.parse_args()
rng = random.Random(a.seed)
os.makedirs(a.keep, exist_ok=True)
texts = corpus(a.corpus)
stats, codes = collections.Counter(), collections.Counter()
bad = []


def artifacts(f):
    """How the two compilers compare on one program."""
    from parity_compile import REF, run, without_prelude
    out = os.path.join(ROOT, "blood/out")
    got = run([out + "/compile", "--out", "-", f])
    if got[2] == 3: return "unported"
    if ": error[syntax]: " in got[1]: return "syntax error (not compared)"
    want = run([os.path.join(ROOT, "target/release/telos"), "compile", "--out", "-", f])
    if want != got: return "different"
    status = want[2]
    want, got = run([REF, "dump", f]), run([out + "/dump_report", f])
    if without_prelude(want[0].decode(), got[0].decode(errors="replace")) != got[0].decode(errors="replace"): return "different"
    return "same: refused, interfaces" if status else "same: artifact, interfaces"


for i in range(a.count):
    text = rng.choice(texts)
    if rng.random() < a.completions:
        for _ in range(rng.randint(1, a.edits)): text = completion_edit(rng, text)
    else: text = mutate(rng, text, a.edits, a.words)
    if text is None: continue
    f = os.path.join(a.keep, "p.telos")
    open(f, "w").write(text)
    if a.artifacts:
        verdict = artifacts(f)
        stats[verdict] += 1
        if verdict == "different":
            bad.append(os.path.join(a.keep, f"diff-{a.seed}-{i}.telos"))
            os.rename(f, bad[-1])
        continue
    try:
        b = subprocess.run([os.path.join(ROOT, "blood/out/check"), "--types", f], capture_output=True, text=True, timeout=20)
        r = subprocess.run([os.path.join(os.path.dirname(os.path.abspath(__file__)), "../../target/release/telos"), "check", "--types", f], capture_output=True, text=True, timeout=20)
    except subprocess.TimeoutExpired as e:
        stats["timeout " + os.path.basename(e.cmd[0])] += 1
        os.rename(f, os.path.join(a.keep, f"timeout-{a.seed}-{i}.telos"))
        continue
    if b.returncode == 3: stats["unported"] += 1; continue
    routed = True
    if a.elaboration and "[syntax]" not in r.stdout:
        here = os.path.dirname(os.path.abspath(__file__))
        one, two = (subprocess.run([os.path.join(here, x), f], capture_output=True, text=True, timeout=20) for x in ("../out/elaboration", "reference/elaboration/target/release/elaboration-ref"))
        routed = one.stdout == two.stdout
        stats["routed evidence compared"] += "evidence" in two.stdout
    if b.stdout == r.stdout and b.returncode == r.returncode and routed:
        cs = re.findall(r"^\S+: \w+\[([\w-]+)\]", r.stdout, re.M)
        stats["same: syntax error" if cs == ["syntax"] else "same: checked, clean" if not cs else "same: checked, diagnostics"] += 1
        codes.update(cs)
        continue
    stats["different"] += 1
    keep = os.path.join(a.keep, f"diff-{a.seed}-{i}.telos")
    os.rename(f, keep)
    bad.append(keep)
print(dict(stats)); print(dict(codes)); print("\n".join(bad))
