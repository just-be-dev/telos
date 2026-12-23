"""Programs the checker never saw: does our loader refuse what Rust's refuses, in the same words?"""
import json, subprocess, sys, tempfile
from pathlib import Path
T = Path(__file__).resolve().parent
REPO = T.parents[2]
REFERENCE = T.parent / "reference"
sys.argv = [sys.argv[0], *sys.argv[1:]]
src = (T / "fuzz-run.py").read_text().split("skipped = Counter()")[0]
ns = {"__file__": str(T / "fuzz-run.py")}; exec(src, ns)
def last(b, art):
    r = subprocess.run([b, art], input='{"signature":"main"}\n', capture_output=True, text=True, timeout=30)
    l = r.stdout.splitlines()[0] if r.stdout else f"exit {r.returncode}"
    try: j = json.loads(l)
    except ValueError: return l
    return j.get("refused") and "refused: " + j["refused"] or "loads"
total = same = refused = 0; diffs = []; seen = set()
with tempfile.TemporaryDirectory() as t:
    p, o = Path(t) / "x.telos", Path(t) / "x.telosc"
    texts = []
    for f in sorted((REPO / "crates").glob("*/tests/*.rs")) + [REPO / "crates/telos-runtime/src/patterns/coverage.rs", REPO / "crates/telos-check/src/checker/coverage.rs"]:
        texts += ns["literals"](f.read_text())
    cc = REPO / "conformance"
    for f in cc.rglob("*.json"):
        for l in [json.loads(f.read_text())]:
            stack = [l]
            while stack:
                x = stack.pop()
                if isinstance(x, dict): stack += x.values()
                elif isinstance(x, list): stack += x
                elif isinstance(x, str) and "fn " in x: texts.append(x)
    texts += [f.read_text() for a in sys.argv[2:] for f in sorted(Path(a).rglob("*.telos"))]
    for x in texts:
        if x in seen or not ("match" in x or "machine" in x or "=>" in x): continue
        seen.add(x); p.write_text(x)
        if subprocess.run([REFERENCE / "unchecked/target/release/unchecked", o, p], capture_output=True).returncode: continue
        a, b = last(sys.argv[1], o), last(ns["REF"], o)
        total += 1; same += a == b; refused += b != "loads"
        if a != b: diffs.append((x, a, b))
print(f"unchecked programs {total}, Rust refuses {refused}, same answer {same}, different {len(diffs)}")
for x, a, b in diffs[:8]: print("----", x[:600], "\n ours", a[:300], "\n ref ", b[:300])
