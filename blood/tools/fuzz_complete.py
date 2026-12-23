#!/usr/bin/env python3
"""Differential test of completions (§8.3.2) on generated programs.

    python3 tools/fuzz_complete.py [--seed N] [--count N] [--keep DIR]

Generates mostly well-typed programs whose functions, closures, capturing blocks, implementation
clauses and machine transitions return through every mix of plain, optional and fallible tails,
and compares what the two `telos compile` make of them, artifact bytes included, and the
signatures and interfaces (see parity_compile.py). A quarter of the programs also get one token
or completion edit (fuzz_check.py's kind) by hand of the generator.
"""
import argparse, collections, os, random, sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from parity_compile import REF, ROOT, run, without_prelude

# Both sides print a requirement error at its declaration (differences/messages.md).
os.environ["TELOS_AS_RUST"] = "1"

PAYLOADS = {"Int": ["0", "7", "n", "n + 1", "size(\"a\")", "id(n)"], "String": ['"s"', '"a${n}"', "id(\"t\")"], "Bool": ["true", "n == 1", "flag"],
            "(Int, Bool)": ["(n, flag)", "(1, true)"], "List<Int>": ["[n]", "[1, 2]"], "Unit": ["()", "note(n)", "n", "id(n)", "(n, 1)", "opt_of(n, flag)"], "{ a: Int }": ["{ a: n }"]}
HELPERS = """error Zero
error Big(n: Int)
type Shape = | Dot | Box(Int)
effect Log =
    | Info(m: String) -> Unit
fn id(x) { x }
fn size(s: String) -> Int { 1 }
fn note(n: Int) { let _ = n }
fn wrap(x) { Some(x) }
fn both(x) { Ok(x) }
fn opt_of(x, flag: Bool) { flag ? { Some(x) } ?? { None } }
fn res_of(x, flag: Bool) { flag ? { x } ?? { Zero } }
fn resopt_of(x, flag: Bool) -> Result<_, Big> { flag ? { Some(x) } ?? { Big(1) } }
"""


class Gen:
    def __init__(self, rng):
        self.rng, self.depth, self.temps, self.body = rng, 0, 0, True

    def pick(self, *weighted):
        return self.rng.choices([w[1] for w in weighted], [w[0] for w in weighted])[0]

    def value(self, payload):
        return self.rng.choice(PAYLOADS[payload if self.rng.random() > 0.003 else self.rng.choice(list(PAYLOADS))])

    def type(self, d):
        payload, opt, res = d
        t = payload + "?" if opt and self.rng.random() < 0.5 else f"Option<{payload}>" if opt else payload
        return f"Result<{t}, {self.rng.choice(['Zero | Big'] * 12 + ['Zero', 'Big'])}>" if res else t

    def stmts(self, d, n):
        out = []
        for _ in range(self.rng.randint(0, n)):
            payload, opt, res = d
            self.temps += 1
            v = f"v{self.temps}"
            out.append(self.pick(
                (3, lambda: f"let {v} = {self.value('Int')}"),
                (2 if opt and self.body else 0, lambda: f"let {v} = opt_of({self.value('Int')}, flag)?"),
                (2 if res else 0, lambda: f"let {v} = res_of({self.value('Int')}, flag)!"),
                (1 if res and opt and self.body else 0, lambda: f"let {v} = resopt_of({self.value('Int')}, flag)!?"),
                (1, lambda: f"let {v} = {self.closure()}"),
                (1, lambda: f"let {v} = {self.capture()}"),
                (1, lambda: f"let _ = {self.tail(d)}" if self.depth < 3 else "let _ = 1"),
                (self.body, lambda: f"flag ? {{ return {self.leaf(d)} }}"),
                (1, lambda: f"note({self.value('Int')})"),
                (self.body, lambda: f"for i in [1, 2] {{ i == n ? {{ return {self.leaf(d)} }} }}"),
            )())
        return out

    def leaf(self, d):
        payload, opt, res = d
        p = self.value(payload)
        o = self.pick((3, p), (2, f"Some({p})"), (2, "None"), (1, f"wrap({p})"), (1, f"opt_of({p}, flag)")) if opt else p
        if not res: return o
        return self.pick((5, o), (1, f"Ok({o})"), (1, "Zero"), (1, "Big(n)"), (1, "Err(Zero)"), (1, f"res_of({o}, flag)"), (1, f"res_of({o}, flag)!"), (1, f"both({o})"),
                         (1 if opt else 0, f"resopt_of({p}, flag)"), (1 if opt else 0, f"resopt_of({p}, flag)!"))

    def block(self, d, n=2):
        return "{\n" + "\n".join(self.stmts(d, n) + [self.tail(d)]) + "\n}"

    def tail(self, d):
        if self.depth >= 4 or self.rng.random() < 0.35: return self.leaf(d)
        self.depth += 1
        try:
            return self.pick(
                (4, lambda: f"flag ? {self.block(d)} ?? {self.block(d)}"),
                (3, lambda: f"n == {self.rng.randint(0, 9)} ? {self.block(d)} ?? {self.block(d)}"),
                (2, lambda: f"flag ? {self.block(d)} ?? n < 3 ? {self.block(d)} ?? {self.block(d)}"),
                (3, lambda: f"match n {{\n0 => {self.tail(d)}\n1 => {self.block(d)}\n_ => {self.tail(d)}\n}}"),
                (2, lambda: f"match opt_of(n, flag) {{\nSome(k) => {self.tail(d)}\nNone => {self.tail(d)}\n}}"),
                (2, lambda: f"match res_of(n, flag) {{\nOk(k) => {self.tail(d)}\nErr(e) => {self.tail(d)}\n}}"),
                (self.body, lambda: f"return {self.leaf(d)}"),
                (1, lambda: self.block(d)),
                (1, lambda: f"({self.leaf(d)})"),
                (1, lambda: f"{self.leaf(d)} |> id"),
                (1, lambda: f"id({self.leaf(d)})"),
                (1, lambda: f"{self.capture(d)}!" if d[2] else self.leaf(d)),
                (1, lambda: self.capture(d) if d[2] else self.leaf(d)),
                (1, lambda: f"loop {{ break {self.leaf(d)} }}"),
                (1, lambda: f"({self.block(d)} given quiet())"),
            )()
        finally:
            self.depth -= 1

    def capture(self, d=None):
        payload, opt, _ = d or self.shape()
        self.depth += 1
        out = f"({{\n" + "\n".join([f"let c{self.temps} = res_of(n, flag)!"] * self.rng.randint(0, 1) + [self.leaf((payload, False, True)) if not opt else self.leaf((payload, True, True))]) + "\n})"
        self.depth -= 1
        return out

    def closure(self):
        d = self.shape()
        self.depth, outer, self.body = self.depth + 2, self.body, True
        ret = f" -> {self.type(d)}" if self.rng.random() < 0.5 else ""
        out = f"fn(n: Int, flag: Bool){ret} {self.block(d, 1)}"
        self.depth, self.body = self.depth - 2, outer
        return out

    def shape(self):
        return self.rng.choice(list(PAYLOADS)[: 4 if self.rng.random() < 0.7 else None]), self.rng.random() < 0.45, self.rng.random() < 0.5

    def program(self):
        out = [HELPERS, "impl quiet() for Log { Info(m) => () }"]
        for i in range(self.rng.randint(1, 3)):
            d = self.shape()
            ret = f" -> {self.type(d)}" if self.rng.random() < 0.6 else ""
            row = self.pick((6, ""), (1, " requires {}"), (2, " requires Log"))
            typed = self.rng.random() < 0.7
            log = "Log.Info(\"x\")\n" if row == " requires Log" or not row and self.rng.random() < 0.2 else ""
            out.append(f"fn f{i}({'n: Int, flag: Bool' if typed else 'n, flag'}){ret}{row} {{\n{log}" + self.block(d)[2:])
        if self.rng.random() < 0.6:
            ds = [self.shape() for _ in range(2)]
            out.append("effect Door =\n    | Open(n: Int, flag: Bool) -> " + self.type(ds[0]) + "\n    | Shut(n: Int, flag: Bool) -> " + self.type(ds[1]))
            self.body = False
            if self.rng.random() < 0.6:
                last = self.pick((3, ""), (1, "\nreturn(v) => Some(v)"))
                out.append(f"impl door(k: Int) for Door {{\nOpen(n, flag) => {self.tail(ds[0])}\nShut(n, flag) => {self.block(ds[1])}{last}\n}}")
            self.body = False
            def clause(d):
                reply = lambda: self.value(d[0]) if self.rng.random() < 0.95 else self.leaf(d)
                if d[0] == "Unit" and self.rng.random() < 0.8: return "Up(n)"
                return self.pick((4, f"(Up(n), {reply()})"), (2, f"flag ? {{ (Down, {reply()}) }} ?? {{ (Up(1), {reply()}) }}"), (1, f"{{\nlet r = {reply()}\n(Down, r)\n}}"))
            out.append("machine gate() for Door {\nstate =\n| Up(k: Int)\n| Down\ninitial Down\n" + "\n".join(f"{s}, {op}(n, flag) => {clause(d)}" for s in ("Up(k)", "Down") for op, d in zip(("Open", "Shut"), ds)) + "\n}")
        return "\n".join(out) + "\n"


def compare(f):
    out = os.path.join(ROOT, "blood/out")
    got = run([out + "/telos", "compile", "--out", "-", f])
    if got[2] == 69 and "]: unported: " in got[1]: return "unported " + got[1].split("]: unported: ")[1].split("\n")[0]
    want = run([os.path.join(ROOT, "target/release/telos"), "compile", "--out", "-", f])
    if want != got: return "different"
    if "error[syntax]" in want[1]:
        return "syntax error " + want[1].splitlines()[0].split("]: ")[1][:60]
    a, b = run([REF, "dump", f])[0].decode(), run([out + "/dump_report", f])[0].decode(errors="replace")
    if without_prelude(a, b) != b: return "different"
    return "same: artifact" if want[2] == 0 else "same: incomplete" if want[2] == 2 else "same: rejected"


def main():
    p = argparse.ArgumentParser()
    p.add_argument("--seed", type=int, default=1)
    p.add_argument("--count", type=int, default=1000)
    p.add_argument("--keep", default="/tmp/fuzz-complete")
    a = p.parse_args()
    rng = random.Random(a.seed)
    os.makedirs(a.keep, exist_ok=True)
    stats, bad = collections.Counter(), []
    for i in range(a.count):
        f = os.path.join(a.keep, f"p-{a.seed}.telos")
        open(f, "w").write(Gen(rng).program())
        verdict = compare(f)
        stats[verdict] += 1
        if verdict == "different":
            bad.append(os.path.join(a.keep, f"diff-{a.seed}-{i}.telos"))
            os.rename(f, bad[-1])
    for k, n in stats.most_common(): print(f"{n:6} {k}")
    print("\n".join(bad))


main()
