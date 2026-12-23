#!/usr/bin/env python3
"""Differential test of the integer types (§2.3.9) on generated programs.

    blood build telos.main -o out/telos           # and telos.run.main -o out/telos-run
    python3 tools/fuzz_integers.py [--seed N] [--count N] [--jobs N] [--keep DIR] [--wrong P]
    python3 tools/fuzz_integers.py --rewrite [--seed N] FILE...
    python3 tools/fuzz_integers.py --limits

Generates well-typed programs over Int8 to UInt64 and Int: literals wherever an expected type
decides them, arithmetic, every function of the types at and around their limits, conversions,
patterns and ranges that cover all values, miss some or repeat some, generics, records, unions,
closures, machines, handlers and host answers. With probability P a choice takes a value of
another type or a literal out of range, so that some programs are refused. --rewrite instead puts
fixed-width types in place of `Int` in the programs named, one type for all or one per place.
--limits calls every operator and function of every type on all pairs of values at its limits, at
the limits of the narrower types, at those of the runtime's small integers (61 bits) and of their
halves.

Compares the report of `telos check --types`, the artifact's bytes with standard error and
status of `telos compile`, and every event of every entry against telos-run-ref, from the
artifact. A difference is kept in DIR with the program that shows it.
"""
import argparse, collections, json, os, random, re, subprocess, sys
from concurrent.futures import ProcessPoolExecutor

# Both sides print a requirement error at its declaration (differences/messages.md).
os.environ["TELOS_AS_RUST"] = "1"

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(os.path.dirname(HERE))
RUST = os.path.join(ROOT, "target/release/telos")
REF = os.path.join(HERE, "reference/run-ref/target/release/telos-run-ref")
OUT = os.path.join(ROOT, "blood/out")

FIXED = ["Int8", "Int16", "Int32", "Int64", "UInt8", "UInt16", "UInt32", "UInt64"]
LIMITS = {t: (0, 2 ** int(t[4:]) - 1) if t[0] == "U" else (-2 ** (int(t[3:]) - 1), 2 ** (int(t[3:]) - 1) - 1) for t in FIXED}
BINARY = ["wrapping_add", "wrapping_sub", "wrapping_mul", "bit_and", "bit_or", "bit_xor"]
CHECKED = ["checked_add", "checked_sub", "checked_mul", "checked_div"]
FUNCTIONS = BINARY + CHECKED + ["bit_not", "shift_left", "shift_right", "checked_from", "wrapping_from", "from"]

PRELUDE = """error Bad(code: UInt8)
error Far(n: Int)
type Gen<A> = | One(A) | Two(A, A) | Zero
type Mix = | Small(UInt8, Int8) | Wide(UInt64) | Sized(n: Int32) | Plain(Int)
effect Host =
    | Ask(n: Int) -> Int
    | Byte(b: UInt8) -> UInt8
    | Deep(xs: List<Int16>) -> (UInt64, Int64?)
    | Risky(n: Int64) -> Result<UInt32, Bad>
fn id(x) { x }
fn pick<T>(flag: Bool, a: T, b: T) -> T { flag ? { a } ?? { b } }
fn twice(f, x) { f(f(x)) }
fn apply(f, a, b) { f(a, b) }
fn wrap<A>(x: A) -> Gen<A> { One(x) }
fn open<A>(g: Gen<A>, other: A) -> A {
    match g {
        One(x) => x
        Two(_, y) => y
        Zero => other
    }
}
"""


class Gen:
    def __init__(self, rng, wrong):
        self.rng, self.wrong, self.n, self.depth, self.vars, self.mut = rng, wrong, 0, 0, [], []
        # A program uses few widths, so that its values meet.
        self.widths = rng.sample(FIXED, rng.randint(1, 3))

    def pick(self, *weighted):
        return self.rng.choices([w[1] for w in weighted], [w[0] for w in weighted])[0]()

    def name(self, stem="v"):
        self.n += 1
        return f"{stem}{self.n}"

    def width(self):
        return self.rng.choice(self.widths if self.rng.random() < 0.85 else FIXED)

    def scalar(self):
        return "Int" if self.rng.random() < 0.2 else self.width()

    def type(self, d=0):
        r = self.rng.random()
        if d >= 2 or r < 0.55: return self.scalar()
        return self.pick(
            (3, lambda: ("option", self.type(d + 1))), (3, lambda: ("tuple", self.type(d + 1), self.type(d + 1))),
            (3, lambda: ("list", self.type(d + 1))), (3, lambda: ("record", self.type(d + 1), self.type(d + 1))),
            (2, lambda: ("gen", self.type(d + 1))), (2, lambda: "Mix"), (1, lambda: "Bool"), (1, lambda: "String"))

    def show(self, t):
        if isinstance(t, str): return "BigInt" if t == "Int" and self.rng.random() < 0.1 else t
        kind, a = t[0], self.show(t[1])
        if kind == "option": return f"{a}?" if self.rng.random() < 0.5 and t[1][0] != "option" else f"Option<{a}>"
        if kind == "tuple": return f"({a}, {self.show(t[2])})"
        if kind == "list": return f"List<{a}>"
        if kind == "record": return f"{{ a: {a}, b: {self.show(t[2])} }}"
        return f"Gen<{a}>"

    # --- values ------------------------------------------------------------------

    def number(self, t):
        """An integer that a literal of type `t` can hold, often near a limit."""
        rng = self.rng
        if t == "Int":
            n = rng.choice([0, 1, 2, 7, 255, 256, 2**31, 2**59, 2**60, 2**61, 2**63, 2**64, 10**30, rng.getrandbits(90)]) + rng.randint(-2, 2)
            return n if rng.random() < 0.6 else -n
        lo, hi = LIMITS[t]
        if rng.random() < self.wrong: return rng.choice([lo - 1, hi + 1, -hi - 5, hi * 3 + 7])
        edges = [lo, lo + 1, hi, hi - 1, hi // 2, hi // 2 + 1, 0, 1, 2, 3, 10, -1, -2] + [s * 2**k + e for k in (7, 15, 31, 59, 60, 61, 63) for s in (1, -1) for e in (-1, 0, 1)]
        n = rng.choice(edges) if rng.random() < 0.7 else rng.randint(lo, hi) if rng.random() < 0.5 else rng.randint(0, 20)
        return min(max(n, lo), hi)

    def literal(self, t):
        n = self.number(t)
        return str(n) if n >= 0 or self.rng.random() < 0.7 else f"({n})"

    def visible(self, t):
        return [n for n, u in self.vars + self.mut if u == t]

    def value(self, t, known=True):
        """An expression of type `t`. `known`: its position gives the expected type, so that a
        literal may stand alone; otherwise the expression decides its own type."""
        if self.rng.random() < self.wrong: t = self.scalar()
        self.depth += 1
        try:
            if t in LIMITS: return self.fixed(t, known)
            if t == "Int": return self.int()
            if t == "Bool": return self.bool()
            if t == "String": return self.string()
            if t == "Mix": return self.mix()
            return self.compound(t, known)
        finally:
            self.depth -= 1

    def loose(self, t):
        """An argument for a generic parameter whose type something else decides: a literal
        follows it, an expression that only contains literals does not."""
        return self.literal(t) if (t in LIMITS or t == "Int") and self.rng.random() < 0.4 else self.value(t, False)

    def leaf(self, t, known):
        seen = self.visible(t)
        if seen and self.rng.random() < 0.7: return self.rng.choice(seen)
        if known: return self.literal(t)
        return self.pick((2, lambda: f"{t}.{self.rng.choice(['min_value', 'max_value'])}"), (3, lambda: f"{t}.wrapping_from({self.literal('Int')})"),
                         (1, lambda: f"id_{t}({self.literal(t)})"))

    def fixed(self, t, known):
        if self.depth > 4 or self.rng.random() < 0.25: return self.leaf(t, known)
        v = lambda: self.value(t)
        own = lambda: self.value(t, False)
        loose = lambda: self.loose(t)
        def arithmetic():
            op = self.rng.choice(["+", "-", "*", "/", "%", "+", "-"])
            a, b = (v(), v()) if known else self.rng.choice([(own(), loose()), (self.literal(t), own())])
            return f"({a} {op} {b})"
        def call():
            f = self.rng.choice(BINARY)
            return f"{t}.{f}({v()}, {v()})"
        def shift():
            bits = int(t.lstrip("UInt"))
            count = self.rng.choice([0, 1, bits - 1, bits // 2]) if self.rng.random() < 0.93 else self.rng.choice([bits, -1, 2**70])
            return f"{t}.{self.rng.choice(['shift_left', 'shift_right'])}({v()}, {count if self.rng.random() < 0.8 else self.value('Int') if self.rng.random() < 0.2 else f'List.length([1, 2, 3])'})"
        def widen():
            inner = [u for u in FIXED if LIMITS[u][0] >= LIMITS[t][0] and LIMITS[u][1] <= LIMITS[t][1]]
            return f"{t}.from({self.value(self.rng.choice(inner if self.rng.random() > self.wrong else FIXED), False)})"
        forms = [
            (6, arithmetic), (5, call), (3, shift), (2, lambda: f"{t}.bit_not({v()})"), (2, widen),
            (2, lambda: f"{t}.wrapping_from({self.value(self.scalar(), False)})"),
            (3, lambda: f"({self.checked(t)} ?? {v()})"), (2, lambda: f"id_{t}({v()})"), (1, lambda: f"add_{t}({v()}, {v()})"),
            (2, lambda: f"id({own()})"), (2, lambda: f"pick({self.value('Bool')}, {own()}, {loose()})"), (2, lambda: f"pick({self.value('Bool')}, {self.literal(t)}, {own()})"),
            (2, lambda: f"({self.value('Bool')} ? {{ {self.value(t, known)} }} ?? {{ {self.value(t, known)} }})"),
            (2, lambda: self.match(t, known)), (1, lambda: f"({own()} |> {t}.bit_not)"),
            (1, lambda: f"twice({t}.bit_not, {loose()})"), (1, lambda: f"apply({t}.{self.rng.choice(BINARY)}, {loose()}, {loose()})"),
            (1, lambda: f"({t}.{self.rng.choice(BINARY)}(_, {v()}))({v()})"), (1, lambda: f"open({self.compound(('gen', t), False)}, {loose()})"),
            (1, lambda: f"[{own()}, {v()}, {v()}][{self.rng.randint(0, 3) if self.rng.random() < 0.3 else self.rng.randint(0, 2)}]"),
            (1, lambda: f"{{ a: {own()}, b: 1 }}.a"),
        ]
        if LIMITS[t][0] < 0 or self.rng.random() < self.wrong: forms.append((2, lambda: f"(-{self.value(t, known)})"))
        for n, u in self.vars + self.mut:
            if u == ("list", t): forms.append((2, lambda n=n: f"{n}[{self.rng.choice(['0', '1', 'Int.from(UInt8.wrapping_from(0))'])}]"))
            if isinstance(u, tuple) and u[0] == "record" and t in u[1:]: forms.append((3, lambda n=n, u=u: f"{n}.{'ab'[u[1:].index(t)]}"))
            if u == ("option", t): forms.append((2, lambda n=n: f"({n} ?? {v()})"))
        return self.pick(*forms)

    def checked(self, t):
        if self.rng.random() < 0.3: return f"{t}.checked_from({self.value(self.scalar(), False)})"
        return f"{t}.{self.rng.choice(CHECKED)}({self.value(t)}, {self.value(t)})"

    def int(self):
        if self.depth > 4 or self.rng.random() < 0.35:
            seen = self.visible("Int")
            return self.rng.choice(seen) if seen and self.rng.random() < 0.6 else self.literal("Int")
        v = lambda: self.value("Int", False)
        return self.pick(
            (4, lambda: f"({v()} {self.rng.choice('+-*/%')} {v()})"), (5, lambda: f"Int.from({self.value(self.width(), False)})"),
            (1, lambda: f"List.length({self.value(('list', self.width()), False)})"), (1, lambda: self.match("Int", True)),
            (1, lambda: f"id({v()})"), (1, lambda: f"(-{v()})"), (1, lambda: f"pick({self.value('Bool')}, {v()}, {v()})"))

    def bool(self):
        if self.depth > 4: return self.rng.choice(["true", "false"])
        t = self.scalar()
        own, any_ = self.value(t, False), self.loose(t)
        if self.rng.random() < 0.3: own, any_ = any_, own
        return self.pick((6, lambda: f"({own} {self.rng.choice(['<', '<=', '>', '>=', '==', '!='])} {any_})"),
                         (1, lambda: f"({self.checked(self.width())} == {self.rng.choice(['None', 'Some(1)', 'Some(127)'])})"),
                         (1, lambda: f"({self.value('Bool')} {self.rng.choice(['&&', '||'])} {self.value('Bool')})"),
                         (1, lambda: self.rng.choice(["true", "false"])))

    def string(self):
        seen = [n for n, u in self.vars + self.mut if u in LIMITS or u in ("Int", "Bool", "String")]
        return f'"s{{{self.rng.choice(seen)}}}"' if seen else '"s"'

    def mix(self):
        return self.pick((2, lambda: f"Small({self.value('UInt8')}, {self.value('Int8')})"), (2, lambda: f"Wide({self.value('UInt64')})"),
                         (1, lambda: f"Mix.Sized({self.value('Int32')})"), (1, lambda: f"Plain({self.value('Int')})"))

    def compound(self, t, known):
        seen = self.visible(t)
        if seen and self.rng.random() < 0.35: return self.rng.choice(seen)
        kind, a = t[0], t[1]
        inner = lambda: self.loose(a) if known else self.value(a, False)
        if kind == "option":
            if a in LIMITS and self.rng.random() < 0.4: return self.checked(a)
            if known and self.rng.random() < 0.3 and not (isinstance(a, tuple) and a[0] == "option"): return f"({self.value('Bool')} ? {self.value(a, False)})"
            return f"Some({inner()})" if not known or self.rng.random() < 0.8 else "None"
        if kind == "tuple": return f"({self.value(a, known)}, {self.value(t[2], known)})"
        if kind == "record": return f"{{ a: {self.value(a, known)}, b: {self.value(t[2], known)} }}"
        if kind == "list":
            if a in LIMITS and self.rng.random() < 0.25: return f"List.map({self.compound(t, False)}, {a}.bit_not)"
            if self.rng.random() < 0.15: return f"List.filled({self.rng.randint(0, 3)}, {inner()})"
            return "[" + ", ".join([self.value(a, known)] + [self.value(a, known) for _ in range(self.rng.randint(0, 3))]) + "]"
        if self.rng.random() < 0.3: return f"wrap({self.value(a, False)})"
        return f"One({inner()})" if self.rng.random() < 0.5 else f"Two({self.value(a, False)}, {inner()})"

    # --- patterns ----------------------------------------------------------------

    def cuts(self, t):
        """Patterns over every value of `t`, in order; `None` marks where a catch-all is needed."""
        if t == "Int": return list(dict.fromkeys(self.literal("Int").strip("()") for _ in range(self.rng.randint(1, 3)))), False
        lo, hi = LIMITS[t]
        at = sorted({min(max(self.number(t), lo), hi) for _ in range(self.rng.randint(0, 4))} | {lo})
        out = []
        for i, a in enumerate(at):
            b = at[i + 1] - 1 if i + 1 < len(at) else hi
            out.append(str(a) if a == b else f"{a}..{b}")
        return out, True

    def arms(self, t):
        """Patterns that together match every value of `t` (now and then not), each with what it binds."""
        rng = self.rng
        if t == "Bool": return [("true", []), ("false", [])]
        if t in LIMITS or t == "Int":
            pieces, whole = self.cuts(t)
            if rng.random() < 0.3: rng.shuffle(pieces)
            if len(pieces) > 2 and rng.random() < 0.3: pieces[:2] = [" | ".join(pieces[:2])]
            out = []
            for p in pieces:
                if rng.random() < 0.25:
                    n = self.name("p")
                    out.append((f"({p}) as {n}" if "|" in p else f"{p} as {n}", [(n, t)]))
                else: out.append((p, []))
            if not whole or len(out) > 1 and rng.random() < 0.15:
                if whole: out.pop(rng.randrange(len(out)))
                n = self.name("p")
                out.append(("_", []) if rng.random() < 0.5 else (n, [(n, t)]))
            if whole and rng.random() < 0.004 and len(out) > 1: out.pop(rng.randrange(len(out)))
            if rng.random() < 0.004: out.insert(rng.randrange(len(out) + 1), out[0])
            return out
        if t == "Mix":
            return [(f"Small({p}, {q})", b + c) for p, b in self.arms("UInt8") for q, c in [("_", [])]] + [(f"Wide({p})", b) for p, b in self.arms("UInt64")] + [("Sized(_)", []), ("Plain(_)", [])]
        if isinstance(t, tuple) and t[0] == "option":
            return [(f"Some({p})", b) for p, b in self.arms(t[1])] + [("None", [])]
        if isinstance(t, tuple) and t[0] == "gen":
            return [(f"One({p})", b) for p, b in self.arms(t[1])] + [("Two(_, _)", []), ("Zero", [])]
        if isinstance(t, tuple) and t[0] in ("tuple", "record"):
            left, right = self.arms(t[1]), self.arms(t[2])
            if len(left) * len(right) > 24: right = [("_", [])]
            form = "({}, {})" if t[0] == "tuple" else "{{ a: {}, b: {} }}"
            return [(form.format(p, q), b + self.rename(q, c, b)) for p, b in left for q, c in right]
        n = self.name("p")
        return [(n, [(n, t)])]

    def rename(self, _pattern, bound, _others):
        return bound

    def match(self, result, known):
        t = self.type(1)
        if t == "String" or (isinstance(t, tuple) and t[0] == "list"): t = self.width()
        subject = self.value(t, False)
        out = []
        for p, bound in self.arms(t):
            self.vars += bound
            guard = f" ?> {self.bool()}" if self.rng.random() < 0.03 else ""
            out.append(f"{p}{guard} => {self.value(result, known)}")
            if guard and self.rng.random() < 0.95: out.append(f"{p} => {self.value(result, known)}")
            if bound: del self.vars[-len(bound):]
        return f"match {subject} {{\n" + "\n".join(out) + "\n}"

    # --- statements and declarations -----------------------------------------------

    def stmt(self):
        t = self.type()
        n = self.name()
        def let():
            out = f"let {n}: {self.show(t)} = {self.value(t)}"
            self.vars.append((n, t))
            return out
        def plain():
            out = f"let {n} = {self.value(t, False)}"
            self.vars.append((n, t))
            return out
        def cell():
            out = f"mut {n}: {self.show(t)} = {self.value(t)}"
            self.mut.append((n, t))
            return out
        def assign():
            x, u = self.rng.choice(self.mut)
            if isinstance(u, tuple) and u[0] == "record": return f"{x}.{self.rng.choice('ab')[0]} = {self.value(u[1])}" if u[1] == u[2] else f"{x}.b = {self.value(u[2])}"
            if isinstance(u, tuple) and u[0] == "list": return f"{x}[0] = {self.value(u[1])}"
            return f"{x} = {self.value(u)}"
        def loop():
            w = self.width()
            total, i = self.name("t"), self.name("i")
            step = self.rng.choice([f"{total} = {total} + {i}", f"{total} = {w}.wrapping_mul({w}.bit_xor({total}, {i}), {self.literal(w)})", f"{total} = {w}.checked_add({total}, {i}) ?? {self.literal(w)}"])
            out = f"mut {total}: {w} = {self.literal(w)}\nfor {i} in {self.compound(('list', w), False)} {{ {step} }}"
            self.mut.append((total, w))
            return out
        def count():
            w = self.width()
            i, xs = self.name("i"), self.name("xs")
            out = f"mut {i}: {w} = 0\nmut {xs}: List<{w}> = List.filled(4, {self.literal(w)})\nwhile {i} < 4 {{ {xs}[Int.from({i})] = {w}.wrapping_add({xs}[Int.from({i})], {i})\n{i} = {i} + 1 }}"
            self.mut += [(i, w), (xs, ("list", w))]
            return out
        def closure():
            w, f, x = self.width(), self.name("f"), self.name("x")
            saved, cells = list(self.vars), self.mut
            self.vars.append((x, w))
            self.mut = []
            body = self.value(w)
            self.vars, self.mut = saved, cells
            out = f"let {f} = fn({x}: {w}){self.rng.choice([f' -> {w}', ''])} {{ {body} }}\nlet {n} = {f}({self.value(w)})"
            self.vars.append((n, w))
            return out
        def destructure():
            a, b, u, w = self.name("d"), self.name("d"), self.width(), self.width()
            out = f"let ({a}, {b}) = {self.compound(('tuple', u, w), False)}"
            self.vars += [(a, u), (b, w)]
            return out
        return self.pick((5, let), (4, plain), (3, cell), (4 if self.mut else 0, assign), (2, loop), (1, count), (1, closure), (1, destructure))

    def body(self, t, n=5):
        out = [self.stmt() for _ in range(self.rng.randint(0, n))]
        return "\n".join(out + [self.value(t)])

    def function(self, name, params, t, row=""):
        self.vars, self.mut = [(f"a{i}", p) for i, p in enumerate(params)], []
        written = ", ".join(f"a{i}: {self.show(p)}" for i, p in enumerate(params))
        return f"fn {name}({written}) -> {self.show(t)}{row} {{\n{self.body(t)}\n}}"

    def declared(self):
        """An effect with fixed-width payloads, a machine and an implementation for it."""
        w, u, s = self.width(), self.scalar(), self.width()
        out = [f"effect Reg =\n    | Put(x: {w}) -> {u}\n    | Take(x: {u}, y: {w}) -> {s}?\n    | Peek -> {w}"]
        self.vars, self.mut = [("k", w)], []
        def arms(op, types, pre, answer):
            rows = self.arms(types[0])
            rest = ["_"] * (len(types) - 1)
            lines = []
            for p, bound in rows:
                self.vars += bound
                lines.append(f"{pre}{op}({', '.join([p] + rest)}) => {answer()}")
                if bound: del self.vars[-len(bound):]
            return lines
        clauses = arms("Put", [w], "", lambda: self.value(u)) + arms("Take", [u, w], "", lambda: self.pick((2, lambda: self.value(s)), (1, lambda: "None"))) + [f"Peek => {self.value(w)}"]
        out.append(f"impl fixed(k: {w}) for Reg {{\n" + "\n".join(clauses) + "\n}")
        self.vars = []
        inner = arms("Put", [w], "state, ", lambda: f"(state, {self.value(u)})")
        state = [("state", w)]
        def with_state(make):
            self.vars += state
            try: return make()
            finally: self.vars = self.vars[:-1]
        inner = with_state(lambda: arms("Put", [w], "state, ", lambda: f"({self.value(w)}, {self.value(u)})"))
        inner += with_state(lambda: arms("Take", [u, w], "state, ", lambda: f"({self.value(w)}, {self.value(s)})"))
        inner += [f"{p}, Peek => ({self.value(w)}, {self.value(w)})" for p, _ in self.arms(w)]
        out.append(f"machine reg() for Reg {{\nstate = {w}\ninitial {self.value(w)}\n" + "\n".join(inner) + "\n}")
        use = lambda: f"(Reg.Put({self.value(w)}), Reg.Take({self.value(u)}, {self.value(w)}), Reg.Peek, Reg.Put({self.value(w)}))"
        out.append(f"fn use_fixed() {{ {use()} given fixed({self.value(w)}) }}")
        out.append(f"fn use_reg() {{ {use()} given reg() }}")
        return out, ["use_fixed", "use_reg"]

    def program(self):
        out, entries = [PRELUDE], []
        for t in FIXED: out.append(f"fn id_{t}(x: {t}) -> {t} {{ x }}\nfn add_{t}(a: {t}, b: {t}) -> {t} {{ a + b }}")
        for i in range(self.rng.randint(2, 6)):
            out.append(self.function(f"f{i}", [], self.type()))
            entries.append((f"f{i}", []))
        if self.rng.random() < 0.6:
            params = [self.type() for _ in range(self.rng.randint(1, 3))]
            out.append(self.function("g", params, self.type()))
            entries.append(("g", params))
        if self.rng.random() < 0.4:
            self.vars, self.mut = [], []
            t = self.width()
            out.append(f"fn ask() requires Host {{\nlet n = Host.Ask({self.value('Int')})\nlet b = Host.Byte({self.value('UInt8')})\nlet (x, y) = Host.Deep([{self.value('Int16')}, {self.value('Int16')}])\n"
                       f"let r = Host.Risky({self.value('Int64')})\n(n, b, UInt8.checked_add(b, 1), x, y ?? 0, r, {t}.wrapping_from(n))\n}}")
            entries.append(("ask", []))
        if self.rng.random() < 0.5:
            more, names = self.declared()
            out += more
            entries += [(n, []) for n in names]
        return "\n".join(out) + "\n", entries

    # --- host values -------------------------------------------------------------------

    def host(self, t, bad=0.05):
        """A JSON value of type `t`, sometimes one the host may not pass."""
        rng = self.rng
        if rng.random() < bad / 4: return rng.choice(["unit", {"bool": True}, {"float": "1.5"}, {"string": "1"}])
        if t in LIMITS and rng.random() < bad: return {"int": str(rng.choice([LIMITS[t][0] - 1, LIMITS[t][1] + 1, 2**70, -2**70]))}
        if t in LIMITS or t == "Int":
            saved, self.wrong = self.wrong, 0
            n, self.wrong = self.number(t), saved
            return {"int": str(n)}
        if t == "Bool": return {"bool": rng.random() < 0.5}
        if t == "String": return {"string": "x"}
        if t == "Mix": return {"variant": {"family": "Mix", "tag": "Small", "fields": [self.host("UInt8", bad), self.host("Int8", bad)]}}
        kind, a = t[0], t[1]
        if kind == "option": return {"variant": {"family": "Option", "tag": "Some", "fields": [self.host(a, bad)]}} if rng.random() < 0.8 else {"variant": {"family": "Option", "tag": "None", "fields": []}}
        if kind == "tuple": return {"tuple": [self.host(a, bad), self.host(t[2], bad)]}
        if kind == "list": return {"list": [self.host(a, bad) for _ in range(rng.randint(0, 3))]}
        if kind == "gen": return {"variant": {"family": "Gen", "tag": "Two", "fields": [self.host(a, bad), self.host(a, bad)]}}
        return "unit"

    def commands(self, entries):
        out = []
        for name, params in entries:
            for _ in range(4 if params else 1):
                out.append({"call": name, "args": [self.host(p) for p in params], "grant": ["Host"] if name == "ask" else []})
            if name == "ask":
                answers = [("Int",), ("UInt8",), (("tuple", "UInt64", ("option", "Int64")),)]
                for (t,) in answers:
                    # A refused answer leaves the request pending, so a good one follows.
                    out += [{"resume": self.host(t, 0.5)}, {"resume": self.host(t, 0)}]
                out += [{"resume": {"ok": self.host("UInt32", 0.5)}}, {"resume": {"err": {"error": {"name": "Bad", "fields": [self.host("UInt8", 0.5)]}}}}]
        return out


def run(command, stdin=None):
    try:
        r = subprocess.run(command, capture_output=True, input=stdin, cwd=ROOT, timeout=20)
        return r.stdout, r.stderr, r.returncode
    except subprocess.TimeoutExpired:
        return b"", b"[timeout]", -1


def events(binary, artifact, commands):
    out, err, code = run([binary, artifact], ("\n".join(map(json.dumps, commands)) + "\n").encode())
    return [json.loads(l) for l in out.splitlines()], code


def rewritten(rng, text):
    """`text` with fixed-width types for `Int`, and commands that run its entries without parameters."""
    types = [rng.choice(FIXED)] if rng.random() < 0.6 else rng.sample(FIXED + ["Int"], 3)
    share = rng.choice([1, 1, 0.6])
    text = re.sub(r"\bInt\b(?!\.\w)", lambda m: rng.choice(types) if rng.random() < share else m[0], text)
    grant = re.findall(r"(?m)^effect (\w+)", text)
    commands = []
    for name in re.findall(r"(?m)^(?:pub )?fn (\w+)\(\)", text):
        commands.append({"call": name, "args": [], "grant": grant})
        commands += [{"resume": rng.choice(["unit", {"int": "1"}, {"int": "200"}, {"int": "-1"}, {"string": "s"}, {"ok": {"int": "2"}}, {"list": [{"int": "1"}]}])} for _ in range(6)]
    return text, commands


def limit_calls():
    """A program with a function for every operation, and the calls that take each to its limits."""
    near = lambda ns: sorted({n + d for n in ns for d in (-1, 0, 1)})
    points = near([0, 7, 10] + [s * 2**k for k in (7, 8, 15, 16, 29, 30, 31, 32, 59, 60, 61, 62, 63, 64) for s in (1, -1)])
    text, calls = "", []
    def add(name, params, result, body, arguments):
        nonlocal text
        text += f"fn {name}({', '.join(f'{n}: {t}' for n, t in zip('ab', params))}) -> {result} {{ {body} }}\n"
        calls.extend({"call": name, "args": [{"int": str(n)} for n in ns]} for ns in arguments)
    for t in FIXED + ["Int"]:
        held = [n for n in points if t == "Int" or LIMITS[t][0] <= n <= LIMITS[t][1]]
        if t == "Int": held += [2**90 + 5, -(2**90) - 5, 2**64 + 255, -(2**64) - 129]
        pairs = [(a, b) for a in held for b in held]
        bits = int(t.lstrip("UInt") or 0)
        for i, op in enumerate("+-*/%"): add(f"op{i}_{t}", [t, t], t, f"a {op} b", pairs)
        for i, op in enumerate(["<", "<=", "==", "!="]): add(f"cmp{i}_{t}", [t, t], "Bool", f"a {op} b", pairs)
        for u in FIXED + ["Int"]:
            if t == "Int" or u in LIMITS and LIMITS[t][0] <= LIMITS[u][0] and LIMITS[u][1] <= LIMITS[t][1]: add(f"from_{t}_{u}", [u], t, f"{t}.from(a)", [(n,) for n in points])
            if t == "Int": continue
            add(f"checked_{t}_{u}", [u], t + "?", f"{t}.checked_from(a)", [(n,) for n in points])
            add(f"wrapping_{t}_{u}", [u], t, f"{t}.wrapping_from(a)", [(n,) for n in points + [2**90 + 200, -(2**90) - 200, 2**64 + 2**63, -(2**65) - 1]])
        if t == "Int": continue
        if LIMITS[t][0] < 0: add(f"negate_{t}", [t], t, "-a", [(n,) for n in held])
        add(f"not_{t}", [t], t, f"{t}.bit_not(a)", [(n,) for n in points])
        for f in BINARY: add(f"{f}_{t}", [t, t], t, f"{t}.{f}(a, b)", pairs)
        for f in CHECKED: add(f"{f}_{t}", [t, t], t + "?", f"{t}.{f}(a, b)", pairs)
        for f in ("shift_left", "shift_right"): add(f"{f}_{t}", [t, "Int"], t, f"{t}.{f}(a, b)", [(a, b) for a in held for b in [-2**70, -1, *range(bits + 1), 2**61, 2**64, 2**70]])
        add(f"show_{t}", [t], "String", '"{a}"', [(n,) for n in points])
        add(f"match_{t}", [t], "Int", f"match a {{ {LIMITS[t][0]}..0 => 0\n1..{LIMITS[t][1] // 2} => 1\n{LIMITS[t][1] // 2 + 1}..{LIMITS[t][1] - 1} => 2\n{LIMITS[t][1]} => 3 }}", [(n,) for n in held])
    return text, calls


def limits(keep):
    """Every operation at the limits, called from the host with exact arguments."""
    text, calls = limit_calls()
    f = os.path.join(keep, "limits.telos")
    with open(f, "w") as o: o.write(text)
    a, b = run([RUST, "compile", "--out", "-", f]), run([OUT + "/telos", "compile", "--out", "-", f])
    if a != b or a[2]: sys.exit(f"{f}: not compiled alike\n{a[1].decode()[:500]}")
    with open(f + "c", "wb") as o: o.write(a[0])
    (x, p), (y, q) = events(REF, f + "c", calls), events(OUT + "/telos-run", f + "c", calls)
    wrong = [(c, m, n) for c, m, n in zip(calls, x, y) if m != n]
    kinds = collections.Counter("done" if "done" in e else e["failed"]["code"] for e in x)
    print(f"{len(calls)} calls, {len(x)} and {len(y)} events, {len(wrong)} differ; statuses {p} and {q}; {dict(kinds)}")
    for w in wrong[:10]: print(*map(json.dumps, w), sep="\n  ")
    sys.exit(1 if wrong or len(x) != len(calls) or len(y) != len(calls) else 0)


def one(job):
    seed, i, keep, wrong, source = job
    rng = random.Random(f"{seed} {i}")
    g, commands = Gen(rng, wrong if rng.random() < 0.5 else 0), None
    if source: text, commands = rewritten(rng, open(source, encoding="utf-8", newline="").read())
    else: text, entries = g.program()
    f = os.path.join(keep, f"p-{seed}-{i}.telos")
    with open(f, "w", encoding="utf-8", newline="") as o: o.write(text)
    stats, bad = collections.Counter(), []
    a, b = run([RUST, "check", "--types", f]), run([OUT + "/telos", "check", "--types", f])
    if (a[0], a[2]) != (b[0], b[2]): bad.append("check")
    a, b = run([RUST, "compile", "--out", "-", f]), run([OUT + "/telos", "compile", "--out", "-", f])
    if a != b: bad.append("compile")
    if b"error[syntax]" in a[1]: stats["programs with a syntax error"] += 1
    elif a[2]: stats["programs refused"] += 1
    else: stats["programs accepted"] += 1
    if a[2]:
        for l in {l.split(b"error[")[1].split(b"]")[0].decode() for l in a[1].splitlines() if b"error[" in l}: stats[f"  refused with {l}"] += 1
    else:
        c = f + "c"
        with open(c, "wb") as o: o.write(a[0])
        if commands is None: commands = g.commands(entries)
        (x, p), (y, q) = events(REF, c, commands), events(OUT + "/telos-run", c, commands)
        if x != y or p != q: bad.append("run")
        for e in x:
            k = next(k for k in e if k != "display")
            stats[f"  event {k}" + (f" {e[k]['code']}" if k == "failed" else "")] += 1
        if not bad: os.remove(c)
    if bad: stats["programs that differ in " + ", ".join(bad)] += 1
    else: os.remove(f)
    return stats, f if bad else None


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--seed", type=int, default=1)
    p.add_argument("--count", type=int, default=1000)
    p.add_argument("--jobs", type=int, default=2)
    p.add_argument("--wrong", type=float, default=0.004)
    p.add_argument("--keep", default="/tmp/fuzz-integers")
    p.add_argument("--rewrite", action="store_true")
    p.add_argument("--limits", action="store_true")
    p.add_argument("files", nargs="*")
    a = p.parse_args()
    if a.rewrite: a.count = len(a.files)
    os.makedirs(a.keep, exist_ok=True)
    if a.limits: limits(a.keep)
    stats, bad = collections.Counter(), []
    with ProcessPoolExecutor(a.jobs) as pool:
        for s, f in pool.map(one, ((a.seed, i, a.keep, a.wrong, a.files[i] if a.rewrite else None) for i in range(a.count)), chunksize=8):
            stats += s
            if f: bad.append(f)
    for k, n in sorted(stats.items(), key=lambda x: (x[0].startswith("  "), x[0])): print(f"{n:8} {k}")
    print("\n".join(bad[:40]))
    sys.exit(1 if bad else 0)


if __name__ == "__main__": main()
