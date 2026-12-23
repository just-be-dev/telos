"""Time bench/vm: the Blood engine beside Rust's default one.
usage: bench-vm.py [--runs 5] [--ours BIN] [--rust results.json] [NAME...]
Medians of the milliseconds of `main`, load excluded, after two warm-up runs of ours. Rust's come
from target/release/telos-bench (CPU time); `--rust` reads them from an earlier run instead."""
import argparse, json, statistics, subprocess, tempfile
from pathlib import Path

BLOOD = Path(__file__).resolve().parents[2]
REPO = BLOOD.parent

ap = argparse.ArgumentParser()
ap.add_argument("--runs", type=int, default=5)
ap.add_argument("--ours", type=Path, default=BLOOD / "out/telos-bench")
ap.add_argument("--rust", type=Path)
ap.add_argument("names", nargs="*")
a = ap.parse_args()

slower = 0
with tempfile.TemporaryDirectory() as t:
    results = a.rust or Path(t) / "rust.json"
    if not a.rust:
        only = [x for n in a.names for x in ("--only", n)]
        subprocess.run([REPO / "target/release/telos-bench", "--time", "0.5", "--warmup", "0.1", "--min-runs", str(a.runs), "--no-steps",
                        "--out", t, "--json", results, *only, REPO / "bench/vm"], check=True, capture_output=True, cwd=REPO)
    rust = {w["name"]: w for w in json.loads(results.read_text())["workloads"]}
    print(f"{'program':16}{'Rust ms':>9}{'Blood ms':>10}{'Blood/Rust':>12}")
    for src in sorted((REPO / "bench/vm").glob("*.telos")):
        n = src.stem
        if n not in rust or a.names and n not in a.names: continue
        art = Path(t) / f"{n}.telosc"
        # The program is compiled by the Blood compiler, whose artifacts the Blood engine reads.
        subprocess.run([BLOOD / "out/compile", src, "--out", art], check=True, capture_output=True)
        p = subprocess.run([a.ours, art, str(a.runs + 2)], capture_output=True, text=True)
        if p.returncode: raise SystemExit(f"{n}: {p.stderr}")
        times, _, _, value = p.stdout.split("|", 3)
        ours = statistics.median(map(float, times.split()[2:]))
        theirs = rust[n]["cpu"]["median_ns"] / 1e6
        note = "" if value.strip() == rust[n]["result"][:60] else f"  RESULT {value.strip()} != {rust[n]['result']}"
        slower += ours > theirs
        print(f"{n:16}{theirs:9.2f}{ours:10.2f}{ours / theirs:12.2f}{note}")
print(f"slower than Rust: {slower}")
