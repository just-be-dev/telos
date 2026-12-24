"""Random concurrent programs that the checker accepts: gen-tasks.py OUTDIR COUNT SEED"""
import random, subprocess, sys
from pathlib import Path
T = Path(__file__).resolve().parents[3] / "blood/out/telos"
PRE = '''effect Log =
    | Ev(label: String) -> Unit
effect Ask =
    | Get(label: String) -> Int
effect Counter =
    | Next -> Int
impl CountingFrom(start: Int) for Counter {
    mut current = start
    Next => {
        let value = current
        current = current + 1
        value
    }
}
impl AskingCounter(k: Int) for Counter {
    Next => Ask.Get("clause") + k
}
// Answers at once, but with its reply, which it keeps too.
impl PromptCounter(k: Int) for Counter {
    mut calls = k
    mut last = Nobody
    Next, reply => {
        calls = calls + 1
        last = Kept(reply)
        Ask.Get("prompt") > 4 ? {
            reply(calls) ? { calls = calls + 100 }
        } ?? {
            reply(calls)
        }
    }
}
type Kept =
    | Nobody
    | Kept(fn(Int) -> Bool)
// Every other call answers the one before.
impl PairedCounter(k: Int) for Counter {
    mut first = Nobody
    Next, reply => match first {
        Nobody => { first = Kept(reply) }
        Kept(earlier) => {
            first = Nobody
            let n = Ask.Get("pair")
            reply(earlier(n + k) ? n ?? k)
        }
    }
}
error Boom
'''
class G:
    def __init__(s, r): s.r, s.n = r, 0
    def name(s, p): s.n += 1; return f"{p}{s.n}"
    def e(s, d, scope, counter):
        r = s.r; o = ["lit", "ask", "ask", "log"]
        if counter: o += ["next", "next"]
        if d > 0: o += ["bracket", "scope", "scope", "scope", "actor", "given", "wait", "seq", "boundary", "nested", "div", "list"]
        if scope: o += ["fork", "fork"] if d > 0 else []
        k = r.choice(o); l = s.name("n")
        sub = lambda c=counter, sc=scope: s.e(d - 1, sc, c)
        if k == "lit": return str(r.randint(0, 9))
        if k == "ask": return f'Ask.Get("{l}")'
        if k == "log": return f'{{ Log.Ev("{l}")\n {r.randint(0, 5)} }}'
        if k == "next": return "Counter.Next"
        if k == "div": return f'(10 / (Ask.Get("{l}") - 1))'
        if k == "seq": return f'{{ let {l} = {sub()}\n {l} * 2 + {sub()} }}'
        if k == "list": return f'{{ mut {l} = 0\n for x in [1, 2] {{ {l} = {l} + {sub()} + x }}\n {l} }}'
        if k == "bracket":
            rel = r.choice([f'Log.Ev("rel {l}")', f'{{ Log.Ev("rel {l}")\n () }}', "()"])
            return f'bracket(fn {{ {sub()} }}, fn(_) {{ {rel} }}, fn({l}) {{ {l} + {sub()} }})'
        if k == "boundary": return f'boundary(fn({l}) {{ bracket(fn {{ 0 }}, fn(_) {{ Log.Ev("out {l}") }}, fn(_) {{ {l}({sub(sc=False)}) }}) }})'
        if k == "given": return f'({{ {sub(True)} }} given {r.choice(["CountingFrom", "AskingCounter"])}({r.randint(0, 9)}))'
        if k == "actor": return f'actor({r.choice(["CountingFrom", "AskingCounter", "PromptCounter", "PairedCounter"])}({r.randint(0, 9)}), fn {{ {sub(True, False)} }})'
        if k == "fork": return f'Task.Fork(fn {{ {sub(sc=False)} }}).Join'
        if k == "nested" or k == "scope":
            m = r.randint(1, 3); hs = [s.name("h") for _ in range(m)]
            fail = lambda: f'Ask.Get("f{l}") > 1 ? {{ Boom }} ?? {{ {s.e(d-1, False, counter)} }}' if r.random() < 0.3 else s.e(d-1, False, counter)
            b = "\n".join(f"let {h} = Task.Fork(fn {{ {fail()} }})" for h in hs)
            js = [f"{h}.Join" for h in hs if r.random() < 0.7] or ["1"]
            r.shuffle(js)
            v = s.name("v")
            tail = f"{sub(sc=True)}"
            # `Join` of a child that can fail gives a Result, hence the match.
            return f'match Task.scope(fn {{ {b}\n let {v} = {tail}\n ({v}, {", ".join(js)}) }}) {{ Ok(_) => {r.randint(1, 9)}\n Err(_) => {r.randint(10, 19)} }}'
        if k == "wait":
            opts = []
            for i in range(r.randint(0, 3) or 1):
                base = f'Effect<Wait>.Sleep(seconds({i}))' if r.random() < 0.5 else f'Effect<Wait>.Receive("{l}{i}")'
                opts.append(f'Effect<Wait>.Map({base}, fn(_) {{ {sub(sc=False)} }})')
            w = f'Effect<Wait>.Choose([{", ".join(opts)}])'
            if r.random() < 0.4: w = f'Effect<Wait>.Map({w}, fn(n) {{ n * 3 }})'
            return f'Effect.perform({w})'
out, count, seed = Path(sys.argv[1]), int(sys.argv[2]), int(sys.argv[3])
out.mkdir(exist_ok=True)
ok = tried = 0
while ok < count and tried < count * 12:
    tried += 1
    g = G(random.Random(seed * 100000 + tried))
    p = out / f"g{seed}-{tried}.telos"
    p.write_text(PRE + "fn main() {\n" + g.e(g.r.randint(2, 4), False, False) + "\n}\n")
    r = subprocess.run([T, "compile", "--out", str(p) + "c", p], capture_output=True, text=True)
    if r.returncode or "Fork" not in p.read_text() and "actor" not in p.read_text() and "Wait" not in p.read_text():
        if "-v" in sys.argv and r.returncode: print(r.stderr[:300] or r.stdout[:300])
        p.unlink(); Path(str(p) + "c").unlink(missing_ok=True)
    else: ok += 1
print("made", ok, "of", tried)
