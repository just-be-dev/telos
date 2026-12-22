import random, subprocess, sys
from pathlib import Path
T = Path(__file__).resolve().parents[3] / "target/release/telos"
out = Path(sys.argv[1]); out.mkdir(exist_ok=True); r = random.Random(int(sys.argv[2]))
def n():
    b = r.choice([0, 1, 7, 2**29, 2**30, 2**31, 2**59, 2**60, 2**61, 2**62, 2**63, 2**64, 10**30, r.getrandbits(90)]) + r.randint(-2, 2)
    return b if r.random() < .5 else -b
def f(): return repr(r.choice([r.uniform(-10, 10), r.uniform(-1, 1) * 10 ** r.randint(-30, 30), float(r.randint(-10**6, 10**6)), 1e16, 1e15, 1e-5, 0.1, 5e-324, 1.7976931348623157e308]))
def lit(x): return f"(-{str(x)[1:]})" if str(x)[0] == "-" else str(x)
def plain(x):
    from decimal import Decimal
    s = format(Decimal(x), "f"); return s if "." in s else s + ".0"
for k in range(int(sys.argv[3])):
    rows = []
    for _ in range(60):
        a, b = n(), n(); op = r.choice(["+", "-", "*", "/", "%", "==", "<", "<=", ">", ">=", "!="])
        if op in "/%" and b == 0: b = 3
        rows.append(f"a{op}b")if 0 else rows.append(f"show(op{len(rows)}(id({lit(a)}), id({lit(b)})))")
        rows[-1] = f"(({lit(a)}) {op} ({lit(b)}))" if r.random() < .5 else f"(id({lit(a)}) {op} id({lit(b)}))"
    fl = []
    for _ in range(40):
        a, b = plain(f()), plain(f()); op = r.choice(["+", "-", "*", "/", "<", "=="]); fl.append(f"({lit(a)} {op} {lit(b)})")
    src = "fn id(x) { x }\n" + "".join(f"fn main{i}() {{ ({rows[i]}, {rows[i+1]}) }}\n" for i in range(0, 60, 2)) + "fn floats() {\n (" + ",\n".join(fl) + ")\n}\n"
    p = out / f"i{k}.telos"; p.write_text(src)
    c = subprocess.run([T, "compile", "--out", str(p) + "c", p], capture_output=True, text=True)
    if c.returncode: print((c.stderr + c.stdout)[:300]); p.unlink()
