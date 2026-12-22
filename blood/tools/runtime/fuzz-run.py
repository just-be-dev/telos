"""Differential run of the programs inside telos-runtime's own Rust tests (and any .telos file
given): every entry without parameters, all requirements granted, random host scripts (answers
and cancellations), events compared between telos-run and telos-run-ref.
usage: fuzz-run.py BIN SEEDS [files...]"""
import json, random, re, subprocess, sys, tempfile
from collections import Counter
from pathlib import Path
import types
c = types.ModuleType("conformance")
c.__file__ = str(Path(__file__).resolve().parent.parent / "conformance.py")
exec(compile(re.sub(r"(?m)^sys.exit\(main\(\)\)|^main\(\)|^raise SystemExit.*$", "", (Path(__file__).resolve().parent.parent / "conformance.py").read_text()), "conformance.py", "exec"), c.__dict__)
BLOOD = Path(__file__).resolve().parents[2]
REPO = BLOOD.parent
TELOS = REPO / "target/release/telos"
REF = BLOOD / "tools/reference/run-ref/target/release/telos-run-ref"
TESTS = REPO / "crates/telos-runtime/tests"

def literals(text):
    out, i = [], 0
    text = re.sub(r"(?m)^\s*//.*$", "", text)
    pat = re.compile(r'r(#+)"(.*?)"\1|"((?:[^"\\]|\\.)*)"|\'(?:[^\'\\]|\\.)\'', re.S)
    for m in pat.finditer(text):
        if m[1]: out.append(m[2])
        elif m[3] is not None:
            s = re.sub(r"\\\n\s*", "", m[3])
            s = s.replace("\\n", "\n").replace('\\"', '"').replace("\\t", "\t").replace("\\\\", "\\")
            out.append(s)
    return out

def programs(tmp):
    n = 0
    for f in sorted(TESTS.glob("*.rs")):
        lits = literals(f.read_text())
        pre = [l for l in lits if re.search(r"(?m)^\s*(effect|impl|error|machine) ", l)][:4] if True else []
        seen = set()
        for l in lits:
            if not re.search(r"\bfn \w+\(", l) or l in seen: continue
            seen.add(l)
            tried = [l] + [p + "\n" + l for p in pre if p != l]
            tried += [t.replace("{{", "{").replace("}}", "}") for t in tried]
            for t in tried:
                src = tmp / f"{f.stem}-{n}.telos"
                src.write_text(t)
                if subprocess.run([TELOS, "compile", "--out", str(src) + "c", src], capture_output=True, timeout=60).returncode == 0:
                    n += 1
                    yield src
                    break
            else: skipped[f.stem] += 1

skipped = Counter()
ANSWERS = ["unit", {"int": "1"}, {"string": "s"}, {"bool": True}, {"ok": "unit"}, {"ok": {"int": "2"}}, {"list": [{"int": "1"}]}, {"float": "1.5"}]
binary, seeds, files = Path(sys.argv[1]), int(sys.argv[2]), [Path(a) for a in sys.argv[3:]]
tally, diffs, kinds = Counter(), [], Counter()
with tempfile.TemporaryDirectory() as t:
    tmp = Path(t)
    if files:
        srcs = []
        for f in files:
            o = tmp / (f.name + "c"); subprocess.run([TELOS, "compile", "--out", o, f], check=True); srcs.append((f, o))
    else:
        corpus = BLOOD / "out/fuzz-corpus"
        if not corpus.exists():
            corpus.mkdir()
            list(programs(corpus))
            print("skipped literals", dict(skipped))
        srcs = [(s, Path(str(s) + "c")) for s in sorted(corpus.glob("*.telos")) if Path(str(s) + "c").exists()]
    for src, art in srcs:
        print("P", src.name, tally["runs"], file=sys.stderr, flush=True); info = json.loads(subprocess.run([TELOS, "inspect", src], capture_output=True, text=True).stdout or '{"entries":[]}')
        ours, theirs = c.Runner(binary, art, 10), c.Runner(REF, art, 10)
        for e in info["entries"]:
            if e["params"]: continue
            sig = theirs.ask({"signature": e["name"]}).get("signature")
            if sig is None: continue
            for seed in range(seeds):
                rng = random.Random(f"{src.name} {e['name']} {seed}")
                grant = [r for r in sig["requirements"]]
                cmd = {"call": e["name"], "args": [], "grant": grant}
                log, steps = [cmd], 0
                a, b = ours.ask(cmd), theirs.ask(cmd)
                while c.same(a, b) and "suspended" in b and steps < 60:
                    steps += 1
                    if seed and rng.random() < 0.08: cmds = [{"cancel": True}]
                    else:
                        k = ANSWERS[:]; k[1] = {"int": str(rng.choice([1, 1, 2, 2, 3, 3, 0]))} if files else k[1]
                        cmds = [{"resume": v} for v in k]
                    for cmd in cmds:
                        log.append(cmd)
                        a, b = ours.ask(cmd), theirs.ask(cmd)
                        if not c.same(a, b) or not ("failed" in b and b["failed"].get("kind") == "host"): break
                    else: break
                tally["runs"] += 1; tally["steps"] += steps
                for k in b: 
                    if k != "display": kinds[k] += 1
                if not c.same(a, b): diffs.append((src, e["name"], log, a, b))
                if "suspended" not in b and steps == 0: break
                if "timeout" in str(b) or "crash" in b: break
        ours.stop(); theirs.stop()
print("programs", len(srcs), "skipped literals", dict(skipped), "runs", tally["runs"], "host steps", tally["steps"], "final events", dict(kinds), "differences", len(diffs))
for s, n, log, a, b in diffs[:12]:
    print("DIFF", s.name, n, json.dumps(log)[-600:], "\n  ours", str(a)[:400], "\n  ref ", str(b)[:400])
