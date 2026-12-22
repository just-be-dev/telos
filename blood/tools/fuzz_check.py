#!/usr/bin/env python3
"""Differential test of the checker on mutated programs.

    python3 tools/fuzz_check.py [--seed N] [--count N] [--keep DIR] [--elaboration] CORPUS_FILE...

`--elaboration` also compares what tools/parity_elaboration.py compares.

Each round takes a program and makes one to three token edits (replace a token by another
of the program or of a fixed list, delete, duplicate or swap), so most results still parse
and many are ill typed. Rust and Blood must print the same text; programs the port refuses
as unported and programs with syntax errors are counted apart.
"""
import argparse, collections, os, random, re, subprocess, sys

from mutate import corpus, mutate

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
p = argparse.ArgumentParser()
p.add_argument("--seed", type=int, default=1)
p.add_argument("--count", type=int, default=2000)
p.add_argument("--keep", default="/tmp/fuzz")
p.add_argument("--elaboration", action="store_true")
p.add_argument("corpus", nargs="+")
a = p.parse_args()
rng = random.Random(a.seed)
os.makedirs(a.keep, exist_ok=True)
texts = corpus(a.corpus)
stats, codes = collections.Counter(), collections.Counter()
bad = []
for i in range(a.count):
    text = mutate(rng, rng.choice(texts))
    if text is None: continue
    f = os.path.join(a.keep, "p.telos")
    open(f, "w").write(text)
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
