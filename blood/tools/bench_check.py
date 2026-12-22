#!/usr/bin/env python3
"""Checker speed, Rust against Blood, without process start or file reading.

    blood build telos.bench_check.main -o out/bench-check
    (cd tools/reference/check-ref && cargo build --release --offline)
    python3 tools/bench_check.py [--runs N] [--rounds N] [FILE...]

Each side runs the parser, the checker and the compiler N times in one process and prints the
time of each run; the first tenth of the runs is dropped, and the table shows medians in
microseconds over all rounds, the two sides taking turns. Both must reach the same verdict and
artifact length. Without files: three programs of the corpus and generated ones of growing size.

Read with two things in mind. Rust checks its traversal prelude (nine generic declarations) with
every program: on a small program that is most of its time, and the port does the same work only
once it types the prelude. And a busy machine makes every number worthless: the script says so.
"""
import argparse, os, statistics, subprocess, sys

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(os.path.dirname(HERE))
RUST = os.path.join(HERE, "reference/check-ref/target/release/check-ref")
BLOOD = os.path.join(ROOT, "blood/out/bench-check")
CORPUS = ["bench/vm/dispatch.telos", "examples/atm.telos", "std/int.telos"]
PHASES = ("parse", "check", "compile")

HEAD = """error Zero
type Shape = | Dot | Box(Int)
effect Log =
    | Info(m: String) -> Unit
impl quiet() for Log { Info(m) => () }
fn step0(n: Int, flag: Bool) -> Result<Int?, Zero> { flag ? { n } ?? { None } }
"""
STEP = """fn step{i}(n: Int, flag: Bool) -> Result<Int?, Zero> {{
    let shape = flag ? {{ Box(n) }} ?? {{ Dot }}
    let add = fn(k: Int) {{ k + n }}
    mut total = 0
    for k in [1, 2, n] {{ total = total + add(k) }}
    match step{p}(total, flag)! {{
        Some(k) => match shape {{
            Dot => {{ k }}
            Box(side) => {{ side == 0 ? {{ Zero }} ?? {{ Some(side * k) }} }}
        }}
        None => None
    }}
}}
fn log{i}(xs: List<Int>, label: String) {{
    let pair = {{ first: List.length(xs), second: label }}
    Log.Info(pair.second)
    (pair.first, "${{label}} {i}")
}}
"""


def generated(steps, folder):
    path = os.path.join(folder, f"generated-{steps}.telos")
    with open(path, "w") as f:
        f.write(HEAD + "".join(STEP.format(i=i, p=i - 1) for i in range(1, steps + 1)))
    return path


def measure(command):
    r = subprocess.run(command, capture_output=True, text=True, timeout=600)
    lines = dict(l.split(" ", 1) if " " in l else (l, "") for l in r.stdout.splitlines())
    if r.returncode or "result" not in lines:
        return None, (r.stdout or r.stderr).strip()[:100]
    times = {p: [float(t) for t in lines[p].split()] for p in PHASES}
    return {p: t[len(t) // 10:] for p, t in times.items()}, lines["result"]


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--runs", type=int, default=50, help="runs in one process")
    p.add_argument("--rounds", type=int, default=5, help="processes of each side")
    p.add_argument("files", nargs="*")
    a = p.parse_args()
    import tempfile
    with tempfile.TemporaryDirectory() as folder:
        files = a.files or [os.path.join(ROOT, f) for f in CORPUS if os.path.exists(os.path.join(ROOT, f))] + [generated(n, folder) for n in (1, 10, 50, 200)]
        print(f"{'program':28}{'bytes':>8}" + "".join(f"{p + s:>14}" for p in PHASES for s in (" rust", " blood")) + f"{'check ratio':>13}")
        worst = 0.0
        for f in files:
            size = os.path.getsize(f)
            runs = max(5, a.runs if size < 20000 else a.runs // 5)
            sides = {"rust": {p: [] for p in PHASES}, "blood": {p: [] for p in PHASES}}
            results, why = {}, None
            for _ in range(a.rounds):
                worst = max(worst, os.getloadavg()[0])
                for side, command in (("rust", [RUST, "bench", f, str(runs)]), ("blood", [BLOOD, f, str(runs)])):
                    times, results[side] = measure(command)
                    if times is None: why = f"{side}: {results[side]}"
                    else:
                        for ph in PHASES: sides[side][ph] += times[ph]
                if why: break
            name = os.path.basename(f)[:27]
            if why or results["rust"] != results["blood"]:
                print(f"{name:28}{size:8}  not compared: {why or results}")
                continue
            med = lambda side, ph: statistics.median(sides[side][ph]) if sides[side][ph] else float("nan")
            cells = "".join(f"{med(side, ph):14.1f}" for ph in PHASES for side in ("rust", "blood"))
            print(f"{name:28}{size:8}{cells}{med('blood', 'check') / med('rust', 'check'):13.2f}")
        if worst > 0.4 * (os.cpu_count() or 1):
            print(f"\nThe machine was busy (load average {worst:.1f}): do not use these numbers.")
            sys.exit(1)


main()
