#!/usr/bin/env python3
"""Compare the checker's elaboration (completions and routed evidence) with Rust's.

    blood build telos.elaboration.main -o out/elaboration
    (cd tools/reference/elaboration && cargo build --release --offline)
    python3 tools/parity_elaboration.py [--show N] FILE...
"""
import argparse, collections, os, subprocess
from concurrent.futures import ThreadPoolExecutor

HERE = os.path.dirname(os.path.abspath(__file__))
OURS = os.path.join(HERE, "../out/elaboration")
RUST = os.path.join(HERE, "reference/elaboration/target/release/elaboration-ref")
p = argparse.ArgumentParser()
p.add_argument("--show", type=int, default=0)
p.add_argument("files", nargs="+")
a = p.parse_args()


def both(f):
    run = lambda b: subprocess.run([b, f], capture_output=True, text=True, timeout=60)
    return run(OURS), run(RUST)


count, wrong = collections.Counter(), []
with ThreadPoolExecutor(2) as pool:
    for f, (b, r) in zip(a.files, pool.map(both, a.files)):
        if b.returncode == 3: count["unported"] += 1
        elif b.stdout == r.stdout and b.returncode == r.returncode:
            count["identical"] += 1
            count["identical with evidence"] += "evidence" in r.stdout
        else:
            count["wrong"] += 1
            wrong.append(f)
            if len(wrong) <= a.show: print(f"=== {f}\n--- rust\n{r.stdout}{r.stderr}--- blood\n{b.stdout}{b.stderr}")
print(dict(count))
print("\n".join(wrong))
raise SystemExit(bool(wrong))
