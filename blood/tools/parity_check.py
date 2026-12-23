#!/usr/bin/env python3
"""Compare the port's `telos check --types` with `telos check --types`, file by file.

    blood build telos.main -o out/telos
    python3 tools/parity_check.py [--binary out/telos] [--rust PATH] [--show N] [--except differences/checker.md] [FILE...]

A file is `identical` (same standard output and exit status), `unported` (the port says
so) or `wrong`; wrong files are grouped by how they differ.
"""
import argparse, collections, glob, os, re, subprocess, sys, time
from concurrent.futures import ThreadPoolExecutor

# Both sides print a requirement error at its declaration (differences/messages.md).
os.environ["TELOS_AS_RUST"] = "1"

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))


def exceptions(path):
    """The programs beside a file of differences, and those it lists as `- `path`` under "Programs of the corpus".

    A name without a folder is a program of tools/extract_programs.py, wherever it was written."""
    if not path: return set()
    text = open(path).read().split("## Programs of the corpus", 1)[1].split("\n## ", 1)[0]
    beside = glob.glob(os.path.splitext(os.path.abspath(path))[0] + "/*.telos")
    return {*beside, *(os.path.join(ROOT, f) if "/" in f else f for f in re.findall(r"^- `([^`]+)`", text, re.M))}


def run(binary, file, args=()):
    began = time.perf_counter()
    try:
        r = subprocess.run([binary, *args, file], capture_output=True, text=True, cwd=ROOT, timeout=60)
        out, code = r.stdout, r.returncode
        if code not in (0, 1, 2, 3):
            out += f"\n[exit {code}] {r.stderr[-400:]}"
    except subprocess.TimeoutExpired:
        out, code = "[timeout]", -1
    return out, code, time.perf_counter() - began


def differs(want, got):
    if "[exit" in got or "[timeout]" in got:
        return "crash or timeout"
    a, b = want.splitlines(), got.splitlines()
    parts = []
    diag = lambda ls: [l for l in ls[:-1] if not l.startswith("  ")]
    types = lambda ls: [l for l in ls[:-1] if l.startswith("  ")]
    if a[-1:] != b[-1:]:
        parts.append("status")
    da, db = diag(a), diag(b)
    if da != db:
        if sorted(da) == sorted(db): parts.append("diagnostic order")
        elif set(db) < set(da): parts.append("missing diagnostic")
        elif set(da) < set(db): parts.append("extra diagnostic")
        else: parts.append("different diagnostic")
    if types(a) != types(b):
        parts.append("types")
    return ", ".join(parts) or "exit status"


def main():
    p = argparse.ArgumentParser()
    p.add_argument("--binary", default=os.path.join(ROOT, "blood/out/telos"))
    p.add_argument("--rust", default=os.path.join(os.path.dirname(os.path.abspath(__file__)), "../../target/release/telos"))
    p.add_argument("--show", type=int, default=0, help="print the first N wrong files")
    p.add_argument("--except", dest="exceptions", metavar="FILE", help="leave out the programs FILE lists (differences/checker.md)")
    p.add_argument("files", nargs="*")
    a = p.parse_args()
    # Both checkers run in the repository's root, whatever directory the files were named from.
    files = [os.path.abspath(f) if os.path.exists(f) else f for f in a.files]
    missing = [f for f in files if not os.path.exists(os.path.join(ROOT, f))]
    if missing: sys.exit(f"no such file: {missing[0]}")
    files = files or sorted(
        os.path.relpath(f, ROOT)
        for g in ("conformance/cases/**/*.telos", "conformance/extensions/**/*.telos", "examples/*.telos")
        for f in glob.glob(os.path.join(ROOT, g), recursive=True)
    )
    left_out = exceptions(a.exceptions)
    files = [f for f in files if os.path.join(ROOT, f) not in left_out and os.path.basename(f) not in left_out]
    count, reasons, wrong = collections.Counter(), collections.Counter(), collections.defaultdict(list)
    verdicts = collections.Counter()
    slow = [0.0, 0.0]
    shown = 0
    both = lambda f: (run(a.rust, f, ("check", "--types")), run(a.binary, f, ("check", "--types")))
    with ThreadPoolExecutor(os.cpu_count()) as pool:
        results = list(pool.map(both, files))
    for f, ((want, wcode, wt), (got, gcode, gt)) in zip(files, results):
        if gcode == 3 and got.startswith("unported: "):
            count["unported"] += 1
            reasons[got.strip()[10:]] += 1
            continue
        slow[0] += wt
        slow[1] += gt
        if got == want and gcode == wcode:
            count["identical"] += 1
            verdicts[want.strip().rsplit(": ", 1)[-1]] += 1
            continue
        count["wrong"] += 1
        wrong[differs(want, got)].append(f)
        if shown < a.show:
            shown += 1
            print(f"=== {f}\n--- rust ({wcode})\n{want}--- blood ({gcode})\n{got}")
    print(f"files {len(files)}: identical {count['identical']} ({dict(verdicts)}), unported {count['unported']}, wrong {count['wrong']}")
    print(f"time over the ported files: rust {slow[0]:.2f}s, blood {slow[1]:.2f}s (process start included)")
    for k, n in reasons.most_common():
        print(f"  unported {n:4} {k}")
    for k, fs in sorted(wrong.items(), key=lambda x: -len(x[1])):
        print(f"  wrong {len(fs):4} {k}")
        for f in fs:
            print(f"         {f}")
    sys.exit(1 if count["wrong"] else 0)


main()
