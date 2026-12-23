"""Time bench/vm: the Blood engine beside Rust's default one.
usage: bench-vm.py [--runs 5] [--rounds 3] [--ours BIN] [--dir DIR] [NAME...]
Milliseconds of `main`, load excluded. A round takes the median of `--runs` runs of Rust
(target/release/telos-bench, CPU time) and then of ours, after two warm-up runs. The best
round of each counts: a shared machine can run at half its speed for seconds at a time."""
import argparse, json, statistics, subprocess, tempfile
from pathlib import Path

BLOOD = Path(__file__).resolve().parents[2]
REPO = BLOOD.parent

ap = argparse.ArgumentParser()
ap.add_argument("--runs", type=int, default=5)
ap.add_argument("--rounds", type=int, default=3)
ap.add_argument("--ours", type=Path, default=BLOOD / "out/telos-bench")
ap.add_argument("--dir", type=Path, default=REPO / "bench/vm")
ap.add_argument("names", nargs="*")
a = ap.parse_args()

def rust(t, name):
    subprocess.run([REPO / "target/release/telos-bench", "--time", "0.01", "--warmup", "0.05", "--min-runs", str(a.runs), "--no-steps",
                    "--out", f"{t}/rust", "--json", f"{t}/rust.json", "--only", name, a.dir], check=True, capture_output=True, cwd=REPO)
    w = json.loads(Path(t, "rust.json").read_text())["workloads"][0]
    return w["cpu"]["median_ns"] / 1e6, w["result"]

def blood(art):
    p = subprocess.run([a.ours, art, str(a.runs + 2)], capture_output=True, text=True)
    if p.returncode: raise SystemExit(f"{art}: {p.stderr}")
    times, _, _, value = p.stdout.split("|", 3)
    return statistics.median(map(float, times.split()[2:])), value.strip()

slower = 0
print("| Program | Rust ms | Blood ms | Blood / Rust |\n|---|---|---|---|")
with tempfile.TemporaryDirectory() as t:
    for src in sorted(a.dir.glob("*.telos")):
        if a.names and src.stem not in a.names: continue
        art = Path(t) / f"{src.stem}.telosc"
        # Compiled by the Blood compiler, whose artifacts the Blood engine reads.
        subprocess.run([BLOOD / "out/telos", "compile", src, "--out", art], check=True, capture_output=True)
        rounds = [(rust(t, src.stem), blood(art)) for _ in range(a.rounds)]
        (theirs, want), (ours, got) = (min(x) for x in zip(*rounds))
        if got != want[:60]: raise SystemExit(f"{src.stem}: {got} is not {want}")
        slower += ours > theirs
        print(f"| {src.stem} | {theirs:.2f} | {ours:.2f} | {ours / theirs:.2f} |", flush=True)
print(f"slower than Rust: {slower}")
