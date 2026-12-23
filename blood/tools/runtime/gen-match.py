"""Random matches that the checker accepts: gen-match.py OUTDIR COUNT SEED
Nested tuples, unions, options, records, strings and integers against patterns with alternatives,
aliases, ranges, rests and guards, in `match`, `let` and operation clauses."""
import random, subprocess, sys
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
T = Path(__file__).resolve().parents[3] / "target/release/telos"
PRE = '''type Tree =
    | Leaf
    | Num(n: Int)
    | Pair(a: Tree, b: Tree)
effect Pick =
    | Of(t: Tree, n: Int) -> Int
'''
class G:
    def __init__(s, r): s.r, s.n = r, 0
    def type(s, d):
        r = s.r; k = r.randint(0, 9)
        if d <= 0 or k < 3: return r.choice(["Int", "Int", "Bool", "String", "Tree"])
        if k < 6: return ("tuple", [s.type(d - 1) for _ in range(r.randint(2, 3))])
        if k < 8: return ("option", s.type(d - 1))
        return ("record", [("x", s.type(d - 1)), ("y", s.type(d - 1)), ("z", "Int")])
    def show(s, t):
        if isinstance(t, str): return t
        if t[0] == "tuple": return "(" + ", ".join(map(s.show, t[1])) + ")"
        if t[0] == "option": return s.show(t[1]) + "?"
        return "{ " + ", ".join(f"{n}: {s.show(u)}" for n, u in t[1]) + " }"
    def value(s, t, d=3):
        r = s.r
        if t == "Int": return str(r.randint(0, 5))
        if t == "Bool": return r.choice(["true", "false"])
        if t == "String": return r.choice(['"a"', '"b"', '""'])
        if t == "Tree": return r.choice(["Leaf", f"Num({r.randint(0, 3)})"]) if d <= 0 or r.random() < .4 else f"Pair({s.value(t, d-1)}, {s.value(t, d-1)})"
        if t[0] == "tuple": return "(" + ", ".join(s.value(u) for u in t[1]) + ")"
        if t[0] == "option": return "None" if r.random() < .3 else f"Some({s.value(t[1])})"
        return "{ " + ", ".join(f"{n}: {s.value(u)}" for n, u in t[1]) + " }"
    def pat(s, t, b, d=3):
        """A pattern of type `t`; the names it binds, with their types, are added to `b` (None: none)."""
        r = s.r; k = r.random()
        if k < .15 or d <= 0: return "_"
        if b is not None and k < .35: s.n += 1; b.append((f"v{s.n}", t)); return f"v{s.n}"
        if k < .45: return "(" + " | ".join(s.pat(t, None, d - 1) for _ in range(r.randint(2, 3))) + ")"
        if b is not None and k < .5: s.n += 1; n = f"v{s.n}"; p = s.pat(t, b, d - 1); b.append((n, t)); return f"({p} as {n})"
        if t == "Int": return r.choice([str(r.randint(0, 5)), f"{r.randint(0, 2)}..{r.randint(2, 5)}"])
        if t in ("Bool", "String"): return s.value(t)
        if t == "Tree": return r.choice(["Leaf", f"Num({s.pat('Int', b, d-1)})", f"Pair({s.pat(t, b, d-1)}, {s.pat(t, b, d-1)})"])
        if t[0] == "tuple": return "(" + ", ".join(s.pat(u, b, d - 1) for u in t[1]) + ")"
        if t[0] == "option": return "None" if r.random() < .3 else f"Some({s.pat(t[1], b, d-1)})"
        some = r.sample(t[1], r.randint(1, 2)); fs = [f"{n}: {s.pat(u, b, d-1)}" for n, u in some]
        return "{ " + ", ".join(fs + [".._"]) + " }"
    def arms(s, t, n, body):
        out = []
        for i in range(n):
            b = []; p = s.pat(t, b); ints = [v for v, u in b if u == "Int"]
            g = f" ?> {s.r.choice(ints)} > {s.r.randint(0, 4)}" if ints and s.r.random() < .3 else ""
            out.append(f"{p}{g} => {body(i, b)}")
        return out
    def program(s):
        out = PRE; calls = []
        for f in range(4):
            t = s.type(2); num = lambda i, b: " + ".join([str(100 * (i + 1))] + [v for v, u in b if u == "Int"] + [f"size({v})" for v, u in b if u == "Tree"])
            arms = s.arms(t, s.r.randint(2, 5), num) + ["_ => 0"]
            out += f"fn f{f}(v: {s.show(t)}) -> Int {{\n    match v {{\n" + "".join(f"        {a}\n" for a in arms) + "    }\n}\n"
            calls += [f"f{f}({s.value(t)})" for _ in range(6)]
        out += "fn size(t: Tree) -> Int {\n    match t {\n        Leaf => 1\n        Num(n) => n\n        Pair(a, b) => size(a) + size(b)\n    }\n}\n"
        cl = [f"Of({s.pat('Tree', b, 2)}, {s.pat('Int', b, 2)}) => " + " + ".join([str(100 * i)] + [v for v, u in b if u == "Int"]) for i in range(1, 4) for b in [[]]]
        out += "impl picks() for Pick {\n" + "".join(f"    {c}\n" for c in cl) + "    Of(_, _) => 0\n}\n"
        calls += [f"(Pick.Of({s.value('Tree')}, {s.value('Int')}) given picks())" for _ in range(5)]
        return out + "fn main() {\n    [" + ", ".join(calls) + "]\n}\n"
out, count, seed = Path(sys.argv[1]), int(sys.argv[2]), int(sys.argv[3])
out.mkdir(exist_ok=True)
def make(k):
    p = out / f"m{seed}-{k}.telos"
    lines = G(random.Random(seed * 100000 + k)).program().split("\n")
    for _ in range(4):
        p.write_text("\n".join(lines))
        r = subprocess.run([T, "compile", "--out", str(p) + "c", p], capture_output=True, text=True)
        # Arms the checker proves unreachable are dropped.
        dead = {int(l.split(":")[1]) for l in (r.stderr + r.stdout).split("\n") if "error[unreachable]" in l}
        if not dead: break
        lines = [l for i, l in enumerate(lines, 1) if i not in dead]
    if r.returncode:
        if "-v" in sys.argv: print(r.stderr[:400] or r.stdout[:400])
        p.unlink(); return 0
    return 1
with ThreadPoolExecutor(4) as pool: print("made", sum(pool.map(make, range(count))), "of", count)
