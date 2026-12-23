"""Random imperative programs that the checker accepts: gen-state.py OUTDIR COUNT SEED
Assignments, place statements, loops, closures and `given` bodies over shared `mut` lists, and
helpers that read, keep or return parts of them: what an engine that updates lists in place, or
keeps variables in registers, can get wrong."""
import random, subprocess, sys
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
T = Path(__file__).resolve().parents[3] / "target/release/telos"
PRE = '''effect Counter =
    | Next -> Int
effect Note =
    | Seen(xs: List<Int>) -> List<Int>
impl counting_from(start: Int) for Counter {
    mut current = start
    Next => {
        current = current + 1
        current
    }
}
impl remembering(first: List<Int>) for Note {
    mut last = first
    Seen(xs) => {
        let old = last
        last = xs
        last[0] = List.length(old)
        old
    }
}
impl answering() for Counter {
    Next, resume => { resume(3) }
}
fn at(xs: List<Int>, i: Int) -> Int { xs[i % List.length(xs)] }
fn sum(xs: List<Int>) -> Int {
    mut t = 0
    for x in xs { t = t + x }
    t
}
fn via(xs: List<Int>, i: Int) -> Int { at(xs, i) + sum(xs) }
fn row(g: List<List<Int>>, i: Int) -> List<Int> { g[i % List.length(g)] }
fn last_row(g: List<List<Int>>) -> List<Int> {
    mut r = [0]
    for x in g { r = x }
    r
}
fn cell(g: List<List<Int>>, i: Int, j: Int) -> Int { at(g[i % List.length(g)], j) }
fn same(xs: List<Int>) -> List<Int> { xs }
fn changed(xs: List<Int>, v: Int) -> List<Int> {
    mut ys = xs
    ys[0] = v
    ys
}
fn picked(g: List<List<Int>>, i: Int) -> List<Int> { List.get(g, i) ?? [i, i] }
fn deep(n: Int, xs: List<Int>) -> Int { n <= 0 ? { sum(xs) } ?? { deep(n - 1, xs) } }
'''
class G:
    def __init__(s, r): s.r, s.n, s.scope, s.loop, s.eff, s.fuel = r, 0, [], 0, [], 40
    def name(s, k): s.n += 1; return f"{k}{s.n}"
    def pick(s, k, mut=False):
        c = [n for n, t, m in s.scope if t == k and (m or not mut)]
        return s.r.choice(c) if c else None
    def int(s, d=2):
        r = s.r; k = r.randint(0, 13); v = s.pick("i"); xs = s.pick("l"); g = s.pick("g"); f = s.pick("f")
        if d <= 0 or k < 2: return v if v and r.random() < .7 else str(r.randint(0, 9))
        if k < 5: return f"({s.int(d-1)} {r.choice('+-*')} {s.int(d-1)}) % 100"
        if k == 5: return f"({s.cond(d-1)} ? {{ {s.int(d-1)} }} ?? {{ {s.int(d-1)} }})"
        if k == 6 and xs: return f"{r.choice(['at', 'via'])}({xs}, {s.idx()})"
        if k == 7 and xs: return f"{xs}[{r.randint(0, 2)}]"
        if k == 8 and g: return r.choice([f"{g}[{r.randint(0, 1)}][{r.randint(0, 2)}]", f"cell({g}, {s.idx()}, {s.idx()})"])
        if k == 9: return f"sum({s.list(d-1)})"
        if k == 10 and "Counter" in s.eff: return "Counter.Next"
        if k == 11 and f: return f"{f}({s.int(d-1)})"
        if k == 12 and xs: return r.choice([f"List.length({xs})", f"deep(3, {xs})", f"(List.get({xs}, {s.idx()}) ?? 7)"])
        return str(r.randint(0, 9))
    def idx(s): return s.r.choice([str(s.r.randint(0, 4)), str(s.r.randint(0, 2))])
    def cond(s, d=1):
        c = f"{s.int(d)} {s.r.choice(['<', '>', '<=', '>=', '==', '!='])} {s.int(d)}"
        return c if s.r.random() < .7 or d <= 0 else f"({c} {s.r.choice(['&&', '||'])} {s.cond(d-1)})"
    def list(s, d=2):
        r = s.r; xs = s.pick("l"); g = s.pick("g"); k = r.randint(0, 9)
        if xs and (d <= 0 or k < 4): return xs
        if g and k == 4: return r.choice([f"row({g}, {s.idx()})", f"last_row({g})", f"{g}[{r.randint(0, 1)}]", f"picked({g}, {s.idx()})"])
        if d > 0 and k == 5: return f"changed({s.list(d-1)}, {s.int(d-1)})"
        if d > 0 and k == 6: return f"same({s.list(d-1)})"
        if d > 0 and k == 7: return f"List.map({s.list(d-1)}, fn(x) {{ x + {s.int(d-1)} }})"
        if d > 0 and k == 8 and "Note" in s.eff: return f"Note.Seen({s.list(d-1)})"
        return f"[{s.int(d-1)}, {s.int(0)}, {s.int(0)}]"
    def grid(s, d=1):
        g = s.pick("g"); return g if g and s.r.random() < .5 else f"[{s.list(d)}, {s.list(d)}]"
    def of(s, k): return {"i": s.int, "l": s.list, "g": s.grid}[k]()
    def block(s, n, pad):
        keep = len(s.scope); out = [l for _ in range(n) for l in s.stmt(pad)]; del s.scope[keep:]; return out
    def stmt(s, p):
        r = s.r; s.fuel -= 1; k = r.randint(0, 19) if s.fuel > 0 else r.randint(0, 9); q = p + "    "
        if k < 3:
            t = r.choice("iillg"); m = r.random() < .75; e = s.of(t); n = s.name(t); s.scope.append((n, t, m))
            return [f"{p}{'mut' if m else 'let'} {n} = {e}"]
        if k < 5:
            t = r.choice("ilg"); v = s.pick(t, True)
            if v: return [f"{p}{v} = {s.of(t)}"]
        if k < 8:
            v = s.pick("l", True)
            if v: return [f"{p}{v}[{r.choice([str(r.randint(0, 2)), f'{s.int(1)} % 3'])}] = {s.int()}"]
        if k < 10:
            v = s.pick("g", True)
            if v: return [f"{p}{v}[{r.randint(0, 1)}]" + (f"[{r.randint(0, 2)}] = {s.int()}" if r.random() < .6 else f" = {s.list()}")]
        if k < 10: return [f"{p}let _ = {s.int()}"]
        if k < 12: return s.choice(p, q)
        if k == 12:
            n = s.name("n"); s.loop += 1; b = s.block(r.randint(1, 3), q); s.loop -= 1
            return [f"{p}mut {n} = 0", f"{p}while {n} < {r.randint(1, 4)} {{", f"{q}{n} = {n} + 1", *b, f"{p}}}"]
        if k == 13:
            t = r.choice("il"); src = s.list() if t == "i" else s.grid(); n = s.name(t); s.scope.append((n, t, False)); s.loop += 1
            b = s.block(r.randint(1, 3), q); s.loop -= 1; s.scope.pop()
            return [f"{p}for {n} in {src} {{", *b, f"{p}}}"]
        if k in (14, 15):
            f = s.name("f"); a = s.name("i"); keep = len(s.scope); s.scope.append((a, "i", False)); l, s.loop, e, s.eff = s.loop, 0, s.eff, []
            b = s.block(r.randint(1, 2), q); x = s.int(1); s.loop, s.eff = l, e; del s.scope[keep:]; s.scope.append((f, "f", False))
            return [f"{p}let {f} = fn({a}: Int) {{", *b, f"{q}{x}", f"{p}}}"]
        if k in (16, 17):
            e = r.choice(["Counter", "Note"]); s.eff.append(e); b = s.block(r.randint(1, 4), q); s.eff.pop()
            w = r.choice([f"counting_from({s.int(1)})", "answering()"]) if e == "Counter" else f"remembering({s.list(1)})"
            return [f"{p}{{", *b, f"{p}}} given {w}"]
        if k == 18 and s.loop: return [f"{p}{s.cond()} ? {{ {r.choice(['break', 'continue'])} }}"]
        if k == 19 and s.ret: return [f"{p}{s.cond()} ? {{ return {s.int(1)} }}"]
        f = s.pick("f")
        return [f"{p}let _ = {f}({s.int(1)})"] if f else [f"{p}let _ = {s.int()}"]
    def choice(s, p, q):
        r = s.r; c = s.cond(); a = s.block(r.randint(1, 3), q)
        return [f"{p}{c} ? {{", *a, f"{p}}}"] if r.random() < .5 else [f"{p}{c} ? {{", *a, f"{p}}} ?? {{", *s.block(r.randint(1, 2), q), f"{p}}}"]
    def program(s):
        s.ret = True; body = [l for _ in range(s.r.randint(4, 9)) for l in s.stmt("    ")]
        out = PRE + "fn part() -> Int {\n" + "\n".join(body) + f"\n    {s.int()}\n}}\n"
        s.scope, s.fuel, s.ret = [], 40, False
        body = [l for _ in range(s.r.randint(6, 12)) for l in s.stmt("    ")]
        vals = [n for n, t, _ in s.scope if t != "f"] or ["0"]
        return out + "fn main() {\n" + "\n".join(body) + f"\n    ({', '.join(['part()', *vals])})\n}}\n"
if __name__ == "__main__":
    out, count, seed = Path(sys.argv[1]), int(sys.argv[2]), int(sys.argv[3])
    out.mkdir(exist_ok=True)
    def make(k):
        p = out / f"s{seed}-{k}.telos"
        p.write_text(G(random.Random(seed * 100000 + k)).program())
        r = subprocess.run([T, "compile", "--out", str(p) + "c", p], capture_output=True, text=True)
        if r.returncode:
            if "-v" in sys.argv: print(r.stderr[:400] or r.stdout[:400])
            p.unlink(); return 0
        return 1
    with ThreadPoolExecutor(4) as pool: print("made", sum(pool.map(make, range(count))), "of", count)
