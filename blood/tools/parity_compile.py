#!/usr/bin/env python3
"""Compare what checking produces beyond its report, file by file.

    blood build telos.compile.main -o out/compile
    python3 tools/parity_compile.py [--show N] [FILE|DIR...]
        `telos compile --out - FILE` against out/compile: the artifact's bytes, standard
        error and the exit status. `identical` files produced the same artifact, `refuse`
        files the same refusal with the same diagnostics.

    blood build telos.dump_report.main -o out/dump_report
    (cd tools/reference/check-ref && cargo build --release --offline)
    python3 tools/parity_compile.py --interfaces [--show N] [FILE|DIR...]
        every field of the report's signatures and interfaces, as text.

    blood build telos.inspect.main -o out/inspect
    python3 tools/parity_compile.py --inspect [--show N] [FILE|DIR...]
        `telos inspect FILE`: the host contract's bytes, standard error and exit status.

Without files: conformance, examples, test/lang, test/std, std, bench and /tmp/extracted
(tools/extract_programs.py). A file the port does not support is `unported`.
"""
import argparse, collections, difflib, glob, os, re, subprocess, sys
from concurrent.futures import ThreadPoolExecutor

# Both sides print a requirement error at its declaration (differences/messages.md).
os.environ["TELOS_AS_RUST"] = "1"

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(os.path.dirname(HERE))
REF = os.path.join(HERE, "reference/check-ref/target/release/check-ref")
SETS = ("conformance", "examples", "test/lang", "test/std", "std", "bench", "/tmp/extracted")
# What Rust declares in every program and the port declares only once it types the prelude.
PRELUDE = ("effect Iterate:", "effect Reverse:", "effect Wait:", "union Reversed:")


def exceptions(path):
    """The programs beside a file of differences, and those it lists as `- `path`` under "Programs of the corpus".

    A name without a folder is a program of tools/extract_programs.py, wherever it was written."""
    if not path: return set()
    text = open(path).read().split("## Programs of the corpus", 1)[1].split("\n## ", 1)[0]
    beside = glob.glob(os.path.splitext(os.path.abspath(path))[0] + "/*.telos")
    return {*beside, *(os.path.join(ROOT, f) if "/" in f else f for f in re.findall(r"^- `([^`]+)`", text, re.M))}


def run(command):
    try:
        r = subprocess.run(command, capture_output=True, cwd=ROOT, timeout=60, stdin=subprocess.DEVNULL)
        return r.stdout, r.stderr.decode(errors="replace"), r.returncode
    except subprocess.TimeoutExpired:
        return b"", "[timeout]", -1


def programs(paths):
    out = []
    for p in paths:
        full = os.path.join(ROOT, p)
        if os.path.isdir(full):
            out += sorted(f for f in glob.glob(full + "/**/*.telos", recursive=True) if "node_modules" not in f)
        else:
            out.append(p)
    # A file neither side finds would count as refused alike.
    missing = [f for f in out if not os.path.exists(os.path.join(ROOT, f))]
    if missing: raise SystemExit(f"no such file (paths are relative to the repository): {missing[0]}")
    return [os.path.relpath(f, ROOT) if os.path.isabs(f) and f.startswith(ROOT + "/") else f for f in out]


def blocks(text):
    """The dump's declarations: a line that is not indented and the indented lines after it."""
    out = []
    for line in text.splitlines():
        if line.startswith(" ") and out: out[-1].append(line)
        else: out.append([line])
    return out


def without_prelude(want, got):
    """`want` without the prelude's own interfaces that `got` does not list at all."""
    listed = {b[0].split(":")[0] + ":" for b in blocks(got)}
    kept = [b for b in blocks(want) if not (b[0].startswith(PRELUDE) and b[0].split(":")[0] + ":" not in listed)]
    return "".join(l + "\n" for b in kept for l in b)


def tree(data):
    import tempfile
    with tempfile.NamedTemporaryFile(suffix=".telosc") as f:
        f.write(data)
        f.flush()
        return run([REF, "tree", f.name])[0].decode(errors="replace").splitlines()


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--interfaces", action="store_true")
    p.add_argument("--inspect", action="store_true")
    p.add_argument("--show", type=int, default=0, help="print the difference of the first N wrong files")
    p.add_argument("--jobs", type=int, default=2)
    p.add_argument("--except", dest="exceptions", metavar="FILE", help="leave out the programs FILE lists (differences/checker.md)")
    p.add_argument("files", nargs="*")
    a = p.parse_args()
    files = programs(a.files or [s for s in SETS if os.path.isdir(os.path.join(ROOT, s))])
    without = exceptions(a.exceptions)
    files = [f for f in files if os.path.join(ROOT, f) not in without and os.path.basename(f) not in without]
    telos = os.path.join(ROOT, "target/release/telos")
    name = "dump_report" if a.interfaces else "inspect" if a.inspect else "compile"
    ours = os.path.join(ROOT, "blood/out", name)
    if a.interfaces: rust = lambda f: [REF, "dump", f]; blood = lambda f: [ours, f]
    elif a.inspect: rust = lambda f: [telos, "inspect", f]; blood = lambda f: [ours, f]
    else: rust = lambda f: [telos, "compile", "--out", "-", f]; blood = lambda f: [ours, "--out", "-", f]

    left_out = [0]

    def compare(f):
        got = run(blood(f))
        if got[2] == 3 and (got[1].startswith("unported: ") or got[0].startswith(b"unported: ")):
            return f, "unported", (got[1] or got[0].decode()).strip()[10:], None, None
        want = run(rust(f))
        if a.interfaces:
            kept = without_prelude(want[0].decode(), got[0].decode(errors="replace")).encode()
            left_out[0] += kept != want[0]
            want = (kept, *want[1:])
        if want == got:
            return f, "refuse" if want[2] else "identical", want[2], None, None
        parts = [n for n, w, g in zip(("output", "stderr", "status"), want, got) if w != g]
        return f, "wrong", ", ".join(parts), want, got

    with ThreadPoolExecutor(a.jobs) as pool:
        results = list(pool.map(compare, files))
    count = collections.Counter(r[1] for r in results)
    print(f"files {len(files)}: identical {count['identical']}, both refuse {count['refuse']}, unported {count['unported']}, wrong {count['wrong']}")
    if a.interfaces: print(f"  prelude interfaces the port does not list yet, left out of: {left_out[0]} files")
    print("  refused with status", dict(collections.Counter(r[2] for r in results if r[1] == "refuse")))
    for why, n in collections.Counter(r[2] for r in results if r[1] == "unported").most_common():
        print(f"  unported {n:4} {why}")
    wrong = [r for r in results if r[1] == "wrong"]
    for f, _, what, want, got in wrong[:max(a.show, 200)]:
        print(f"  wrong {what:16} {want[2]} {got[2]} {f}")
    for f, _, what, want, got in wrong[: a.show]:
        print(f"=== {f}")
        if want[1:] != got[1:]:
            print(f"--- rust ({want[2]})\n{want[1]}--- blood ({got[2]})\n{got[1]}")
        if want[0] != got[0] and want[0] and got[0]:
            x, y = (want[0].decode().splitlines(), got[0].decode(errors="replace").splitlines()) if name != "compile" else (tree(want[0]), tree(got[0]))
            print("\n".join(list(difflib.unified_diff(x, y, "rust", "blood", lineterm="", n=8))[:120]))
    sys.exit(1 if wrong else 0)


if __name__ == "__main__":
    main()
