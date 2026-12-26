"""Made-up programs that calculate, for check_js.py. Their operands come from parameters, lists, records, patterns and variables, and
are numbers at the ends of their types or, as a host can pass them, values that are no numbers at all."""
import random

HEAD = """type Point = Point(x: Float, y: Float)
type Cell = Cell(at: Int, next: Int)
error Boom(n: Int)
"""
INT = ["0", "1", "2", "-3", "7", "255", "1048576", "9007199254740991", "-9007199254740991", "9007199254740993", "99999999999999999999"]
FLOAT = ["0.0", "1.0", "-1.5", "0.1", "3.0", "255.5", "1.0e160", "-1.0e300", "1.0e-300"]


def constant(r, float_):
    n = r.choice(FLOAT[:6] if float_ else INT)
    return f"({n})" if n[0] == "-" else n


def tree(r, float_, leaves, depth):
    if depth == 0 or r.random() < 0.2: return r.choice(leaves) if r.random() < 0.7 else constant(r, float_)
    op = r.choice("+-*/" if float_ else "+-*/%")
    if r.random() < 0.08: return f"-({tree(r, float_, leaves, depth - 1)})"
    return f"({tree(r, float_, leaves, depth - 1)} {op} {tree(r, float_, leaves, depth - 1)})"


def body(r, float_):
    """Statements that read their operands from everywhere: parameters, lists, records, patterns and variables."""
    pattern = "Point(u, v)" if float_ else "Cell(u, v)"
    lines, leaves = [f"let {pattern} = p", "let q = { d: { z: c }, w: d }"], ["a", "b", "u", "v", "xs[0]", "xs[1]", "q.w", "q.d.z"]
    # What isn't written as a Float or used next to one is taken for an Int. A type on the parameter would have the host's value checked.
    if float_: lines.append("false ? { 0.5 + a + b + xs[0] + q.w + q.d.z }")
    if r.random() < 0.8: leaves += ["s"]; lines.append(f"mut s = {r.choice(FLOAT[:6] if float_ else INT[:4]).replace('-', '')}")
    if not float_ and r.random() < 0.5: leaves += ["xs[a]", "xs[n]"]; lines.append(f"let n = {tree(r, False, ['a', 'v'], 1)}")
    for i in range(r.randrange(1, 5)):
        e, kind = tree(r, float_, leaves, r.choice([1, 2, 2, 3])), r.randrange(4)
        if kind == 0 and "s" in leaves: lines.append(f"s = {e}")
        elif kind == 1 and "s" in leaves:
            lines.append(f"{e} {r.choice(['<', '<=', '>', '>=', '==', '!='])} {tree(r, float_, leaves, 1)} ? {{ s = {tree(r, float_, leaves, 1)} }}")
        elif kind == 2 and "s" in leaves: lines.append(f"for _ in 1..2 {{ s = {tree(r, float_, leaves + ['s'], 2)} }}")
        else:
            lines.append(f"let k{i} = {e}")
            leaves.append(f"k{i}")
    zero = "0.0" if float_ else "0"
    lines.append(f"({tree(r, float_, leaves, 2)}, {tree(r, float_, leaves, 1)} < {tree(r, float_, leaves, 1)}, {'s' if 's' in leaves else zero})")
    return "\n".join(lines)


def number_calls(count=300, seed=1):
    r = random.Random(seed)
    text, calls = HEAD, []
    boom = {"error": {"name": "Boom", "fields": [{"int": "1"}]}}
    junk = [{"int": "1"}, {"float": "1.5"}, {"bool": True}, {"string": "7"}, {"string": ""}, "unit", {"list": []}, {"ok": {"int": "2"}}, {"variant": {"family": "Option", "tag": "None", "fields": []}}, {"int": str(2**70)}, boom]
    for i in range(count):
        float_ = i % 2 == 0
        text += f"fn n{i}(a, b, p, xs, c, d) {{ {body(r, float_)} }}\n"
        number = lambda: {"float": r.choice(FLOAT)} if float_ else {"int": r.choice(INT)}
        for k in range(24):
            # A third of the calls have one value that is something else.
            wrong = r.randrange(9) if k % 3 == 2 else None
            of = lambda at: r.choice(junk) if at == wrong else number()
            args = [
                of(0), of(1), {"variant": {"family": "Point" if float_ else "Cell", "tag": "Point" if float_ else "Cell", "fields": [of(2), of(3)]}},
                r.choice(junk) if wrong == 8 else {"list": [of(4), of(5)]}, of(6), of(7),
            ]
            calls.append({"call": f"n{i}", "args": args})
    return text, calls
