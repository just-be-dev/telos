"""Byte parity of the Blood parser and dump with the Rust `dump` example.

    python3 -I tools/parity_syntax.py [--blood out/dump] [--rust PATH] [--mutants N] [--seed N] [--show N]

Sources: every tracked .telos file, every ```telos fence in tracked Markdown, every `source` of
crates/telos-syntax/tests/fixtures/corpus.txt, a deep-nesting set, and N seeded mutants of those.
Exits 1 when any answer differs.
"""
import argparse, json, os, random, re, subprocess, sys, collections

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.dirname(os.path.dirname(HERE))

def tracked(suffix):
    names = subprocess.run(["git", "-C", REPO, "ls-files", "-z", "*" + suffix], capture_output=True, check=True)
    return [os.path.join(REPO, n) for n in names.stdout.decode().split("\0") if n]


def read(path):
    with open(path, "rb") as f:
        return f.read().decode("utf-8")


def fences(text):
    # Indented fences lose their indentation, as Markdown reads them.
    for m in re.finditer(r"^([ \t]*)(`{3,})telos\b[^\n]*\n(.*?)^\1\2[ \t]*$", text, re.M | re.S):
        lines = m.group(3).split("\n")
        yield "\n".join(l[len(m.group(1)):] if l.startswith(m.group(1)) else l for l in lines)


def nesting():
    """Every nested construct around the depth limit of 256, and far past it."""
    for n in (1, 2, 3, 84, 85, 86, 125, 126, 127, 128, 129, 250, 251, 252, 253, 254, 255, 256, 257, 258, 1000, 20000):
        body = {
            "parens": "(" * n + "1" + ")" * n,
            "blocks": "{" * n + "1" + "}" * n,
            "lists": "[" * n + "1" + "]" * n,
            "negations": "- " * n + "1",
            "sums": "1" + " + 1" * n,
            "powers": "1" + " || 1 && 1 == 1 + 1 * 1" * n,
            "calls": "f" + "()" * n,
            "nested calls": "f(" * n + "1" + ")" * n,
            "closures": "f { " * n + "1" + " }" * n,
            "members": "x" + ".y" * n,
            "indices": "x" + "[0]" * n,
            "bangs": "x" + "!" * n,
            "absent": "x" + "? " * n,
            "options": "x" + "?.y" * n,
            "coalesce": "x ?? " * n + "x",
            "conditional": "(a ? " * n + "b" + ")" * n,
            "pipes": "x" + " |> f" * n,
            "delays": "x" + " -> f" * n,
            "left pipes": "f" + " <| x" * n,
            "givens": "(" * n + "x" + " given y)" * n,
            "provisions": "x given { " + "y, " * n + "}",
            "records": "{ a: " * n + "1" + " }" * n,
            "lambdas": "fn { " * n + "1" + " }" * n,
            "matches": "match " * n + "x" + " {\n_ => 1\n}" * n,
            "predicates": "match {\n" + "a => 1\n" * n + "_ => 2\n}",
            "loops": "loop { " * n + "1" + " }" * n,
            "whiles": "while a { " * n + "1" + " }" * n,
            "returns": "return " * n + "1",
            "caused": "a" + " caused_by a" * n,
            "forwards": "x" + "*" * n,
            "impls": "impl E { A => " * n + "1" + " }" * n,
        }
        for name, text in body.items():
            yield f"nesting {name} {n}", "fn main() {\n  " + text + "\n}"
        yield f"nesting types {n}", "fn main(a: " + "(" * n + "Int" + ", Int)" * n + ") { 1 }"
        yield f"nesting args {n}", "fn main(a: " + "List<" * n + "Int" + ">" * n + ") { 1 }"
        yield f"nesting options {n}", "fn main(a: Int" + "?" * n + ") { 1 }"
        yield f"nesting fn types {n}", "fn main(a: " + "fn(" * n + "Int" + ")" * n + ") { 1 }"
        yield f"nesting record types {n}", "fn main(a: " + "{ a: " * n + "Int" + " }" * n + ") { 1 }"
        yield f"nesting patterns {n}", "fn main() { let " + "(" * n + "a" + ", b)" * n + " = 1 }"
        yield f"nesting ctors {n}", "fn main() {\nmatch x {\n" + "A(" * n + "a" + ")" * n + " => 1\n}\n}"


# For messages and forms that the repository's own programs do not reach.
CASES = r"""
fn f() requires { a: A, a: B } { 1 }
fn f() requires { A, A } { 1 }
fn f() requires { a: A, A } { 1 }
fn f() requires { A<Int>, a: A< Int > } { 1 }
fn f() requires { a: A<Int>, b: A<String>, A } { a }
fn f(a: Int) requires { a: A } { 1 }
fn f((a, b)) requires { a: A } { 1 }
fn f((a, b), {c, d: e, ..r}, _, X.Op(q), (z as w)) requires { h: A, i: A, B, ..R, ..R } { 1 }
fn f((a, b), a) { 1 }
fn f((a, b), (c, b)) { 1 }
fn f(a, a) { 1 }
fn f() requires A | B { 1 }
fn f() requires { A | B } { 1 }
fn f() requires _ { 1 }
fn f() requires {} { 1 }
fn f() requires { A, B, } { 1 }
fn f<k>(x: {[k]: Int, ..R}) { x[k] }
fn f<k, R>(x: {[k]: Int, ..R}) { x[k].y x.[k] }
fn f<k, R>(x: {[k]: Int, ..R}) { x.[k] }
fn f<k, R>(x: {[k]: Int, ..R}) -> {[k]: Int, ..R} { { [k]: 1, ..x } }
fn f<k, R>(x: {[k]: Int, ..R}) { { [k], ..x } }
fn f<k, R>(x: {[k]: Int, ..R}) { let {[k]: a, ..r} = x\n a }
fn f<k, R>(x: {[k]: Int, ..R}) { let {[k], ..r} = x\n a }
fn f<k, j>(x: {[k]: Int, [j]: Int}) { x }
fn f<k>(x: {[k]: Int, y: Int}) { x }
fn f<k>(x: {[j]: Int}) { x }
fn f<k>(x: Int) { x }
fn f<k>(x: Int) { x[k] }
fn f(x: Int) { x.y({[k]: 1}) }
fn f<k>(k: {[k]: Int}) { k }
fn f<k>(x: {[k]: Int}, (k, j)) { k }
fn f<k>(x: {[k]: Int}) requires { k: A } { k }
fn f<k, k>(x: {[k]: Int}) { k }
fn f<k>(x: {[k]: Int}) { match x {\n [k](v) => v\n ..rest => 1\n [k] => 2\n [k](v) as z => 3\n} }
fn f() { match x {\n [k](v) => v\n ..rest => 1\n} }
opaque type T = Int
pub opaque type T = Int
pub opaque fn f() { 1 }
pub fn f() { 1 }
pub\nfn f() { 1 }
pub import a/b.{x, Y as Z,}
import a.*
import a.{}
import a.{x as Y}
import a as b c
import a/b/c as d\nimport x.y
impl<A, R> Encode<{[k](A), ..R}> { X => 1 }
impl<k, A, R> Encode<{[k](A), ..R}> { X => 1 }
impl<k, A, R> Encode<{[k](A) -> R} as W> requires { a: Encode<A> } { X => 1 }
impl<k, A, B, R> Encode<{[k](A) -> B, ..R} as W> { X => 1 }
impl<k, A, B, R> Encode<{[k](A) -> B, ..R} as A> { X => 1 }
impl<k, A, B, R> Encode<{[k](A) -> A, ..R} as W> { X => 1 }
impl<k, A, B, R> Encode<{[k](A) -> C, ..R} as W> { X => 1 }
impl<k, A, R> Encode<{[k]: A, ..R} as W> { X => 1 }
impl<k, A, R> Encode<{[k]: A, ..R} as A> { X => 1 }
impl<k, A, R> Encode<{[k]: A, ..R}, Int> { X => 1 }
impl<k, A, R> Encode<{[k]: A, ..R} as W, Int> { X => 1 }
impl<A> Encode<A as W> { X => 1 }
impl<A, R> Encode<{k: A, ..R} as W> { X => 1 }
impl Encode<Int as W as V> { X => 1 }
impl e<A>((a, b), c: Int) for q.E<A> requires { d: D } {\n ..a\n ..q.B\n let x = 1\n Op(p as q, 1), k => k(1)\n Op2 => 2\n op3(_), _ => 3\n return(x) => x\n}
impl E {\n ..a\n ..a\n}
impl E {\n Op => 1\n ..a\n}
impl E {\n Op => 1\n let x = 1\n}
impl E {\n Op => 1 Op2 => 2\n}
impl E {\n Op ?> x => 1\n}
impl E {\n Op(x) as y => 1\n}
impl E {\n return(x) => x\n return(x) => x\n}
impl E {\n return(x)\n Op => 1\n}
impl E {\n return(x\n
let a = impl E { X => 1 }
let a = impl<T>(x: T) for E<T> { X => 1 }
let a = impl<T> E<T> { X => 1 }
let a: T = impl E { X => 1 }
let a b impl E { X => 1 }
let a = 1
machine m(x) for E {\n effect = A\n}
machine m() for E requires A {\n state = Int\n initial 1\n _, Op => 1\n}
machine m((a, b)) {\n effect = Op(Int) -> Int | get\n state = Idle | Busy(n: Int, _)\n let k = 1\n initial Idle\n Idle | Busy(_, _), Op(x) => Busy(x, 1)\n Busy(n, _) as z {\n Op(x) => 1\n get => 2\n }\n}
machine m() {\n effect = | Op\n state = | Idle\n initial Idle\n Idle, Op, k => 1\n}
machine m() {\n effect = | Op\n state = | Idle\n initial Idle\n Idle {\n Op, k => 1\n }\n}
machine m() {\n effect = | Op\n state = | Idle\n initial Idle\n Idle {\n Idle, Op => 1\n }\n}
machine m() {\n effect = | Op\n state = | Idle\n initial Idle\n Idle {\n Idle { Op => 1 }\n }\n}
machine m() {\n effect = | Op\n state = | Idle\n initial Idle\n Idle {\n Op => 1 Op => 2\n }\n}
machine m() {\n effect = | Op\n state = | Idle\n initial = 1\n initial Idle\n Idle, Op => 1\n}
machine m() {\n effect = | Op\n state = | Idle | Idle\n}
machine m() {\n effect = | Op\n state =\n Idle | Busy\n}
machine m() {\n effect = | Op\n state = Int\n Idle, Op => 1\n}
machine m() {\n effect = ..E\n}
fn main() { a ? b ? c }
fn main() { a ? b }
fn main() { a ? b ?? c }
fn main() { a ? b ?? c ?? d }
fn main() { b ?> a ?? c }
fn main() { { b } ?> a ?? { c } }
fn main() { a ?b }
fn main() { a ?>b }
fn main() { a ??b }
fn main() { a?? b }
fn main() { a ?? b ? c }
fn main() { x given { ..a } }
fn main() { x given {} }
fn main() { x given a as b given c }
fn main() { x given a as b }
fn main() { x given { a as b } }
fn main() { 1..2..3 }
fn main() { match x {\n 1..2..3 => 1\n} }
fn main() { match x {\n -1..-2 => 1\n -x => 2\n} }
fn main() { match {\n _ => 1\n} }
fn main() { match {\n a => 1\n _ => 2\n b => 3\n} }
fn main() { match {\n a => 1\n b(1) => 2\n _ => 3\n} }
fn main() { match { a } {\n A => 1\n} }
fn main() { match { a: 1 } {\n A ?> x > 1 => 1\n A(x) | B(x) ?> x => 1\n} }
fn main() { f(_, 1, _) |> g }
fn main() { 1 |> f(_, 2) |> g(3) |> h }
fn main() { 1 |> f(_, _) }
fn main() { f(1, 2) <| 3 }
fn main() { f(1) { 2 } <| 3 }
fn main() { (f(1) { 2 }) <| 3 }
fn main() { (f(1)) <- 3 }
fn main() { 3 -> f(1) -> g }
fn main() { 3 -> f(_) }
fn main() { 3 |> (f(1)) }
fn main() { f() { 1 } { 2 } }
fn main() { f { a: 1 } }
fn main() { f fn(x) { x } }
fn main() { f fn { 1 }.y }
fn main() { f(1) fn(x: Int) -> Int requires A { x } }
fn main() { f(1) fn() { x } }
fn main() { while f { 1 } }
fn main() { while (f { 1 }) { 2 } }
fn main() { for (a, b) in f(x { 1 }) { 2 } }
fn main() { let (a, b): (Int, Int) = x\n mut (c, _ as d) = y\n mut _ = 1 }
fn main() { mut z: Int = 1\n let _ = 2\n z += 1\n z -= 2\n z *= 3\n z /= 4\n z %= 5\n z + = 1\n z = = 1 }
fn main() { x.y[1][a[2]].z = 3\n x\n [1] = 2 }
fn main() { x[1, 2] }
fn main() { x?[1] }
fn main() { x? \n [1] }
fn main() { Effect<A>.Next\n Effect<c>.Next }
fn main() { A < B > . c\n A<B, C | ..R>.d\n a.b.C<D>.e }
fn main() { A<..R>.d }
fn main() { A<B>.d.e!\n x*\n x*!\n x * y\n x*(y) }
fn main() { fn(a) { a } catch { 1 } }
fn main() { { 1 } catch { 1 } }
fn main() { ({ 1 }) catch { 1 } }
fn main() { ({ 1 }) }
fn main() { ({ 1 }.x) }
fn main() { ({ 1 }, 2) }
fn main() { a caused_by b caused_by c }
fn main() { return\n break 1\n continue\n return, }
fn main() { "a{x}b{y.z}c{w}" }
fn main() { "{x.}" }
fn main() { "{x" }
type T = A
type T = | A
type T = A | B(x: Int, Int) | ..C<D>
type T = ..C
type T<A, B,> = fn(A, B?) -> C ..R ..S requires { x: Y }
type T = fn() -> fn() -> A requires B
type T =\nA | B
type T = {a: Int, b: {c: Int?}, ..R,}
error A
error A(x: Int, y)
error A = B | ..C | q.D
error A { B(x: Int)\n C }
error A { }
error A { B C }
effect E = A | B
effect E = A\n| B(x: Int, Y) -> Z\n| ..F<G>\n| ..F
effect E = A | A
effect E =\nA
effect E<K -> V> = A
effect E<K -> V -> W> = A
effect E< -> V> = A
effect E<> = A
fn main() { "é" + 中 }
fn main() {\r\n\t"é😀" ? }
""".strip().split("\n")
CASES = [c.replace("\\n", "\n").replace("\\r", "\r").replace("\\t", "\t") for c in CASES]


def rust_strings(path):
    """Every string literal of a Rust test file, raw or not: programs, and harmless noise."""
    for m in re.finditer(r'r#"(.*?)"#|"((?:\\.|[^"\\])*)"', read(path), re.S):
        if m.group(1) is not None:
            yield m.group(1)
            continue
        text = re.sub(r"\\\n\s*", "", m.group(2))
        yield re.sub(r"\\(.)", lambda e: {"n": "\n", "t": "\t", "r": "\r"}.get(e.group(1), e.group(1)), text)


PIECES = (
    "( ) { } [ ] < > , . : = | + - * / % ! ? _ |> <| -> <- => == != <= >= && || .. ?? ?> ?. "
    "effect impl for fn let mut requires as match given true false return break continue loop while in "
    "error machine state initial type pub opaque import catch caused_by x y k name Int Option A B T Ask "
    "0 1 007 1.5 123456789012345678901234567890 \"\" \"a\" \"{x}\" \"{x.y}\" \"\\{\" \"\\q\" \"é\" # @ é 中 😀 \\ \" // ; $ ' ` ~ ^ &"
).split(" ") + ["\n", " ", "\t", "\r\n", "// c\n", "\n\n", "[k]", "<k>", "..R", " as x ", "\u0001", "\u00a0"]

TOKEN = re.compile(r'"(?:\\.|[^"\\\n])*"|//[^\n]*|[A-Za-z_0-9]+|\s+|[|<>=!&.?-]{2}|.', re.S)


def mutate(rng, sources):
    text = rng.choice(sources)
    if len(text) > 6000 and rng.random() < 0.8:
        at = rng.randrange(len(text) - 3000)
        text = text[at : at + 3000]
    for _ in range(rng.choice((1, 1, 1, 2, 3))):
        kind = rng.randrange(8)
        toks = TOKEN.findall(text)
        if not toks:
            return rng.choice(PIECES)
        i = rng.randrange(len(toks))
        if kind == 0:
            text = text[: rng.randrange(len(text) + 1)]
        elif kind == 1:
            text = text[rng.randrange(len(text) + 1) :]
        elif kind == 2:
            del toks[i]
            text = "".join(toks)
        elif kind == 3:
            toks.insert(i, rng.choice(PIECES))
            text = "".join(toks)
        elif kind == 4:
            toks[i] = rng.choice(PIECES)
            text = "".join(toks)
        elif kind == 5:
            j = rng.randrange(len(toks))
            toks[i], toks[j] = toks[j], toks[i]
            text = "".join(toks)
        elif kind == 6:
            j = min(len(toks), i + rng.randrange(1, 6))
            toks[i:j] = toks[i:j] * 2
            text = "".join(toks)
        else:
            at = rng.randrange(len(text))
            text = text[:at] + rng.choice(PIECES) + text[at + rng.randrange(2) :]
    return text


def soup(rng):
    """Random tokens inside something that parses, for paths no real program takes."""
    n = rng.randrange(1, 14)
    text = rng.choice(("", " ")).join(rng.choice(PIECES) for _ in range(n))
    return rng.choice(("%s", "fn main() { %s }", "fn main() {\n match x {\n %s => 1\n}\n}", "type T = %s", "effect E = %s",
                       "fn f<k, R>(x: %s) { x }", "impl<A, R> E<%s> { }", "machine m() {\n effect = %s", "fn f() requires %s { 1 }",
                       "impl E {\n %s => 1\n}", "import a/b%s", "error E %s", "fn f() { let %s = 1 }")) .replace("%s", text)


def run(binary, sources):
    data = ("\0".join(sources) + "\0").encode()
    r = subprocess.run([binary], input=data, capture_output=True, timeout=300)
    if r.returncode != 0:
        print(f"{binary}: exit {r.returncode}: {r.stderr.decode(errors='replace')[:400]}")
    return r.returncode, r.stdout


def answers(out):
    result, lines, i = [], out.decode().split("\n"), 0
    while i < len(lines) - 1:
        head = lines[i]
        n = int(head[3:]) if head.startswith("ok ") else 0
        result.append("\n".join(lines[i : i + 1 + n]))
        i += 1 + n
    return result


def build_groups(mutants, seed):
    """The sources compared, by group; also what tools/parity_tree.py compares."""
    groups = collections.OrderedDict()
    telos = tracked(".telos")
    groups[f".telos files ({len(telos)})"] = [read(p) for p in telos]
    md = tracked(".md") + tracked(".mdx")
    groups["Markdown fences"] = [f for p in md for f in fences(read(p))]
    corpus = read(os.path.join(REPO, "crates/telos-syntax/tests/fixtures/corpus.txt"))
    groups["corpus.txt sources"] = [json.loads(l[7:]) for l in corpus.split("\n") if l.startswith("source ")]
    # `parse` refuses imports, which would hide the rest of a module: compare it with them blanked.
    IMPORT = re.compile(r"^(?:pub )?import [^\n{]*(?:\{[^}]*\})?[^\n]*$", re.M)
    modules = [t for g in list(groups.values()) for t in g if IMPORT.search(t)]
    groups["modules, imports blanked"] = [IMPORT.sub("", t) for t in modules]
    groups["hand-written cases"] = CASES
    tests = [os.path.join(REPO, "crates/telos-syntax", f) for f in ("tests/parser.rs", "tests/ranges.rs", "src/lexer.rs", "src/layout.rs")]
    groups["strings in the Rust tests"] = [t for f in tests for t in rust_strings(f)]
    groups["nesting"] = [t for _, t in nesting()]
    rng = random.Random(seed)
    real = [t for g in list(groups.values())[:6] for t in g] + CASES * 6
    groups["mutants"] = [mutate(rng, real) for _ in range(mutants)]
    groups["token soup"] = [soup(rng) for _ in range(mutants)]
    return groups


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--blood", default=os.path.join(REPO, "blood/out/dump"))
    ap.add_argument("--rust", default=os.path.join(os.path.dirname(os.path.abspath(__file__)), "../../target/release/examples/dump"))
    ap.add_argument("--mutants", type=int, default=20000)
    ap.add_argument("--seed", type=int, default=20261222)
    ap.add_argument("--show", type=int, default=8)
    args = ap.parse_args()
    groups = build_groups(args.mutants, args.seed)
    bad = 0
    messages = collections.Counter()
    raw = set()
    for name, sources in groups.items():
        sources = [s.replace("\0", "") or " " for s in sources]
        (rc, rust), (bc, blood) = run(args.rust, sources), run(args.blood, sources)
        a, b = answers(rust), answers(blood) if bc == 0 or blood else []
        assert len(a) == len(sources), (len(a), len(sources))
        diff = [i for i in range(len(a)) if i >= len(b) or a[i] != b[i]]
        ok = sum(x.startswith("ok ") for x in a)
        for x in a:
            if x.startswith("error "):
                raw.add(x.split(" ", 2)[2])
                messages[re.sub(r"found .*|'[^']*'|\bstring .*|\b[A-Z]\w*\.\w+|\d+", "_", x.split(" ", 2)[2])] += 1
        print(f"{name}: {len(sources)} sources, {ok} accepted, {len(a) - ok} rejected, {len(diff)} mismatches; bytes identical: {rust == blood}")
        bad += len(diff) + (rust != blood and not diff)
        for i in diff[: args.show]:
            x, y = a[i], b[i] if i < len(b) else "(no answer)"
            k = next((k for k in range(min(len(x), len(y))) if x[k] != y[k]), min(len(x), len(y)))
            print(f"  --- #{i} {sources[i][:300]!r}\n   rust  {x[max(0, k - 60) : k + 120]!r}\n   blood {y[max(0, k - 60) : k + 120]!r}")
    # Which message templates of the Rust sources did the runs above produce?
    templates = set()
    for f in ("src/parser.rs", "src/lexer.rs"):
        body = read(os.path.join(REPO, "crates/telos-syntax", f)).split("#[cfg(test)]")[0]
        body = re.sub(r"^\s*//.*$", "", body, flags=re.M)
        for m in re.finditer(r'(?:error_here|syntax_error|error|format!|expected|message\w* = (?:if delayed )?\{?)\(?\s*(?:here,\s*here \+ 1,|start, \w+(?:\.len\(\))?,|i, i,)?\s*(?:format!\()?\s*"((?:\\.|[^"\\])*)"', body):
            text = re.sub(r"\\\n\s*", "", m.group(1))
            text = re.sub(r"\\u\{a7\}", "§", text)
            text = re.sub(r"\\(.)", r"\1", text)
            if " " in text and "\n" not in text and not text.startswith(("impl {}", "string \"")):
                templates.add(text)
    raw_messages = [json.loads(x) for x in raw]
    unseen = []
    for t in sorted(templates):
        parts = re.split(r"\{\w*\}", t.replace("{{", "\1").replace("}}", "\2")) if ".into()" not in t else [t]
        pattern = re.compile(".*".join(re.escape(x.replace("\1", "{").replace("\2", "}")) for x in parts), re.S)
        if not any(pattern.search(x) for x in raw_messages):
            unseen.append(t)
    print(f"message templates in parser.rs and lexer.rs: {len(templates)}, not produced: {len(unseen)}")
    for t in unseen:
        print("  not produced:", t)
    print(f"distinct error messages (normalized) seen: {len(messages)}")
    if args.show > 100:
        for m, n in messages.most_common():
            print(f"{n:7} {m}")
    print("mismatches:", bad)
    sys.exit(bad != 0)


if __name__ == "__main__":
    main()
