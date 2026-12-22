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

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
TOKEN = re.compile(r'\s+|//[^\n]*|"(?:[^"\\]|\\.)*"|[A-Za-z_]\w*|\d+|->|=>|==|!=|<=|>=|&&|\|\||\|>|<\||\?\?|\?\.|\.\.|.', re.S)
EXTRA = "Int String Bool Never Unit () 0 1 \"s\" true false _ None Some Ok Err x n ? ! * mut let match loop break return requires {} (1,2) {a:1} [1] 1.5 ?? List Result Option Range == + && < .. if".split()

WORDS = "fn let mut match given for in while loop break continue return error effect impl machine type requires as if caused_by initial state".split()
OPS = "+ - * / % == != < <= > >= && ||".split()
CLASS = {
    "word": WORDS, "type": "Int String Bool Never Unit Float List Option Result Range Some None Ok Err".split(),
    "name": "x n f List _ true false None".split(), "literal": '0 1 7 "s" "" 1.5 true () None'.split(),
}


def kind(t):
    if not t or t in WORDS: return "word" if t else "punct"
    if t[0] == '"' or t[0].isdigit(): return "literal"
    if t[0].isupper(): return "type"
    if t[0].isalpha() or t[0] == "_": return "name"
    return "punct"


p = argparse.ArgumentParser()
p.add_argument("--seed", type=int, default=1)
p.add_argument("--count", type=int, default=2000)
p.add_argument("--keep", default="/tmp/fuzz")
p.add_argument("--elaboration", action="store_true")
p.add_argument("corpus", nargs="+")
a = p.parse_args()
rng = random.Random(a.seed)
os.makedirs(a.keep, exist_ok=True)
texts = [t for t in (open(f).read() for f in a.corpus) if len(t) < 6000 and "import" not in t]
stats, codes = collections.Counter(), collections.Counter()
bad = []
for i in range(a.count):
    toks = TOKEN.findall(rng.choice(texts))
    solid = [k for k, t in enumerate(toks) if t.strip() and not t.startswith("//")]
    if not solid: continue
    for _ in range(rng.randint(1, 3)):
        k = rng.choice(solid)
        if k >= len(toks): continue
        op = rng.random()
        same = [j for j in solid if j < len(toks) and kind(toks[j]) == kind(toks[k])]
        if op < 0.8 and kind(toks[k]) != "punct":
            toks[k] = toks[rng.choice(same)] if rng.random() < 0.7 else rng.choice(CLASS[kind(toks[k])])
        elif op < 0.8 and toks[k] in OPS: toks[k] = rng.choice(OPS)
        elif op < 0.45: toks[k] = toks[min(rng.choice(solid), len(toks) - 1)]
        elif op < 0.65: toks[k] = rng.choice(EXTRA)
        elif op < 0.8: toks[k] = ""
        elif op < 0.9: toks[k] = toks[k] + " " + toks[k]
        else:
            j = min(rng.choice(solid), len(toks) - 1)
            toks[k], toks[j] = toks[j], toks[k]
    f = os.path.join(a.keep, "p.telos")
    open(f, "w").write("".join(toks))
    try:
        b = subprocess.run([os.path.join(ROOT, "blood/out/check"), f], capture_output=True, text=True, timeout=20)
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
