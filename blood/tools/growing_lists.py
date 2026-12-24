"""Programs that grow lists where other bindings, closures and handlers hold them too, for check_js.py. What one binding does to its
list must not show in another."""
import json, random

HEAD = """effect Tell =
    | Now -> Int
    | Put(xs: List<Int>) -> Unit
impl Told(start: Int) for Tell {
    mut n = start
    mut seen: List<Int> = []
    Now => {
        n += 1
        n
    }
    Put(xs) => {
        seen = [..seen, ..xs]
        n += List.length(seen)
    }
}
error Boom
fn last(xs: List<Int>) { match xs { [] => 0
 [.., x] => x } }
fn id(xs: List<Int>) { xs }
fn small(n: Int) -> Result<Int, Boom> { n > 3 ? { Err(Boom) } ?? { Ok(n) } }
"""
BEFORE = """mut a = [1]
mut b: List<Int> = []
mut s = { items: [2], n: 0 }
mut g = [[3], [4, 5]]
mut t: List<List<Int>> = []
mut j = 0
"""
TYPE = "Result<(List<Int>, List<Int>, List<Int>, List<List<Int>>, List<List<Int>>, Int), Boom>"
SPREAD = ["..a", "..b", "..s.items", "..g[0]", "..g[1]", "..id(a)", "..[1, 2]", "..[]"]
OTHER = [
    "b = a", "a = b", "s.items = a", "a = s.items", "g[1] = b", "b = g[0]", "g[0] = s.items", "g = [..g, a]", "t = [..t, a]", "j = 1 - j", "Tell.Put(a)", "add(4)",
    "match a { [x, ..rest] => { b = rest }\n _ => () }", "match b { [..rest, x, y] => { a = [x, ..rest, y] }\n [..all] => { a = all } }",
]


def item(r, depth):
    """One item of a list: some change the list that's being grown."""
    kind = r.randrange(12)
    if kind < 4: return str(r.randrange(9))
    if kind == 4 and depth < 2: return "{ %s\n %d }" % (statement(r, depth + 1), r.randrange(9))
    if kind == 5: return f"add({r.randrange(9)})"
    if kind == 6: return f"small({r.randrange(5)})!"
    return r.choice(["Tell.Now", "List.length(a)", "last(b)", "last(g[0])", "last(s.items)", "{ let k = id(a)\n last(k) }"])


def items(r, depth): return ", ".join(r.choice(SPREAD) if r.random() < 0.25 else item(r, depth) for _ in range(r.choice([1, 1, 1, 2, 3])))


def statement(r, depth=0):
    kind = r.randrange(12)
    place = r.choice(["a", "b"])
    if kind == 4: place = "s.items"
    if kind == 5: place = f"g[{r.choice(['0', '1', 'j'])}]"
    if kind < 6: return f"{place} = [..{place}, {items(r, depth)}]"
    if kind == 6: return f"{place} = [{items(r, depth)}, ..{place}]"
    if kind == 7: return f"List.length({place}) > 0 ? {{ {place}[0] = {item(r, depth + 1)} }}"
    if kind == 8 and depth < 2: return "for i in 0..2 {\n%s\n}" % statement(r, depth + 1)
    return r.choice(OTHER)


def growing_calls(count=400, seed=1):
    """A program with `count` functions, and a call of each."""
    r = random.Random(seed)
    text = HEAD
    for i in range(count):
        add = "{ a = [..a, n]\n n }" if r.random() < 0.5 else "{ n }"
        body = "\n".join(statement(r) for _ in range(r.randrange(3, 12)))
        text += f"fn p{i}() -> {TYPE} {{ {{\n{BEFORE}let add = fn(n: Int) {add}\n{body}\nOk((a, b, s.items, g, t, j))\n}} given Told(0) }}\n"
    return text, [{"call": f"p{i}", "args": []} for i in range(count)]
