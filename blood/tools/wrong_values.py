"""Every construct on values of every kind, for check_js.py. A host can pass a value of the wrong type: a parameter without a type is not
checked, and in an answer only the outermost type is. Then the operation that meets it is a defect, never an answer."""
import itertools

HEAD = """type Color = Red | Green(Int)
error Boom(n: Int)
effect Counter =
    | Next -> Int
    | Put(n: Int) -> Int
impl Count(from: Int) for Counter {
    mut at = from
    Next => {
        at += 1
        at
    }
    Put(n) => {
        at = n
        at
    }
}
fn early(x) { let y = x!
 Ok(y + 1) }
fn id(x) { x }
fn add(a, b) { a + b }
"""

# What a function does with its parameter `x`.
ONE = [
    '-x',
    'x ? 1 ?? 2',
    'x[0]',
    'x.name',
    'x._0',
    'List.length(x)',
    'List.get(x, 0)',
    '[x, 1]',
    '(x, 1)',
    '"a" == x',
    'x == 1',
    'x != ()',
    '1 < x',
    'x + 1',
    'x * 2',
    'x / 2',
    '7 % x',
    'x - 1',
    'x ?? 5',
    '{ name: x }',
    '{ name: 5, ..x }',
    '{ mut t = 0\n while x { t += 1\n t > 3 ? { break } }\n t }',
    '{ mut t = 0\n for i in 1..x { t += 1\n t > 5 ? { break } }\n t }',
    '{ mut t = 0\n for i in x..3 { t += i\n t > 5 ? { break } }\n t }',
    '{ mut t = [1, 2, 3]\n t[x] = 9\n t }',
    '{ mut t = x\n t[0] = 9\n t }',
    '{ mut t = x\n t.name = 9\n t }',
    '{ mut t = x\n t += 1\n t }',
    '{ let (a, b) = x\n a }',
    '{ let { name } = x\n name }',
    'match x { Some(y) => y\n None => 0 }',
    'match x { Ok(y) => y\n Err(e) => 0 }',
    'match x { Red => 1\n Green(n) => n }',
    'match x { (a, 1) => a\n _ => 0 }',
    'match x { "a" => 1\n _ => 0 }',
    'match x { true => 1\n _ => 0 }',
    '{ match x { Some(y) => y\n _ => 0 } + 1 }',
    'x > 2 && x < 5',
    '{ return x }',
    '({ x! })',
    'x + 1 == 2 ? x ?? 0',
    '{ mut t = 0\n while t < x { t += 1\n t > 5 ? { break } }\n t }',
    '{ mut t = 5\n while t > 2 && x { t -= 1 }\n t }',
    'early(x)',
    'bracket(fn { 1 }, x, id)',
    'boundary(x)',
    'Task.scope(x)',
    '{ Task.scope(fn { Task.Fork(x).Join }) }',
    'reversed(x)',
    'Some(x) ?? 1',
    '{ mut t = 0\n for i in x { t += 1\n t > 5 ? { break } }\n t }',
    '{ for i in x { return i }\n 0 }',
    '{ mut t = 0\n for (a, b) in x { t += a }\n t }',
    'List.map([x], id)',
    '[x][0] + 1',
    'seconds(x)',
    'Some(x)',
    'Ok(x)',
    'Err(x)',
    'Green(x)',
    'x(1)',
    'x()',
    'id(x)',
    'add(_, x)(1)',
    'List.map([1, 2], x)',
    'List.map(x, id)',
    'List.each(x, id)',
    'List.filled(x, 0)',
    'List.filled(2, x)',
    'String.scalars(x)',
    'Float.from(x)', 'Float.floor(x)', 'Float.sqrt(x)',
    'Range.by(1..5, x)',
    'Range.by(x, 2)',
    'x..5',
    '1..x',
    'x && true',
    'true && x',
    'x || false',
    'x!',
    'Int8.wrapping_add(x, 1)',
    'UInt8.wrapping_add(x, x)',
    'x + 1.5',
    'x < 1.5',
    '{ x } given Count(1)',
    'Counter.Next given Count(x)',
    'Counter.Put(x) given Count(1)',
    'Boom(x)',
    '[x..x]',
    'x?.name',
    '{ ..x, name: 1 }',
    '[..x]',
    '[1, ..x, 2]',
    '[..[1], ..x]',
    '{ mut t = x\n t = [..t, 1]\n t = [..t, 2]\n (t, x) }',
    '{ mut t = [1]\n t = [..t, ..x]\n t = [..t, 3]\n t }',
    '{ mut t = [1]\n t = [..t, { t = x\n 2 }]\n t = [..t, 3]\n (t, x) }',
    '{ mut t = [x]\n t[0] = [..t[0], 1]\n t[0] = [..t[0], 2]\n (t, x) }',
    '{ mut t = [[1]]\n t[x] = [..t[x], 1]\n t }',
    '{ mut t = x\n t.name = [..t.name, 1]\n t }',
    'match x { [] => 0\n [a] => a\n _ => 5 }',
    'match x { [1, ..] => 1\n [.., 2] => 2\n [a, ..b, c] => List.length(b)\n _ => 5 }',
    'match x { [..a] => a }',
    'match x { [[a, ..], ..] => a\n _ => 6 }',
    'match (x, 1) { ([1, ..a], b) => a\n _ => [] }',
    # What comes out of a list can be an `error`.
    'x[0] + 1',
    '2 * x[0]',
    'x[0] < 1.5',
    'x[0] == 1',
    'x[0]..2',
    '{ mut t = 0\n for i in 1..x[0] { t += 1\n t > 5 ? { break } }\n t }',
    'x[0][0]',
    '[1][x[0]]',
    'x[0].name',
    'List.length(x[0])',
    'List.get([1], x[0])',
    '{ mut t = x[0]\n t = [..t, 1]\n t }',
    '{ mut t = x\n t[0] = [..t[0], 1]\n t }',
    # A variable that was fine at first can get one later.
    '{ mut t = 1\n t = x[0]\n t * 2 }',
    '{ mut t = 1\n for _ in 0..1 { t = x[0] }\n [1][t] }',
    '{ mut t = 1\n t = x[0]\n let u = t\n u == 1 }',
    '{ mut t = 1\n let f = fn { t + 1 }\n t = x[0]\n f() }',
    '{ mut t = 1\n t = x[0]\n t += 1\n t }',
    '{ mut t = [1]\n t = x[0]\n t[0] }',
    '{ mut t = [1]\n t = x[0]\n (List.length(t), t) }',
    '{ mut t = [1]\n t = x[0]\n t = [..t, 1]\n t }',
    '{ mut t = [1]\n t = x[0]\n t[0] = 5\n t }',
    '{ mut t = 1\n t = x[0]\n (t, [t], -(t)) }',
    '{ mut t = 1\n mut u = 1\n for _ in 0..2 { u = t\n t = x[0] }\n u * 2 }',
    '{ mut t = 1\n for i in 0..1 { t = { let u = x[i]\n u } }\n t * 2 }',
    '{ mut t = 1\n for i in 0..1 { t = { mut u = 1\n u = x[i]\n u } }\n t * 2 }',
    '{ mut t = 1\n t = x[0]\n let u = match true { true => t\n _ => 2 }\n u * 2 }',
    '{ mut t = 1\n t = match x { [a, ..] => a\n _ => 3 }\n t * 2 }',
    '{ mut t = 1\n for a in x { t = a }\n t * 2 }',
]
# And with two, `x` and `y`.
TWO = [
    'x + y',
    'x - y',
    'x * y',
    'x / y',
    'x % y',
    'x < y',
    'x <= y',
    'x > y',
    'x >= y',
    'x ? y ?? 2',
    'x[y]',
    'x ?? y',
    'x(y)',
    'x..y',
    '[x, y]',
    '{ mut t = x\n t[y] = 1\n t }',
    '{ mut t = 0\n for i in x..y { t += i\n t > 50 ? { break } }\n t }',
    'List.map(x, y)',
    'List.get(x, y)',
    'List.filled(x, y)',
    'Range.by(x, y)',
    '{ name: x, ..y }',
    '[..x, ..y]',
    '{ mut t = x\n t = [..t, ..y, 1]\n t = [..t, ..t]\n (t, x, y) }',
    '{ mut t = x\n t[y] = [..t[y], 1]\n t }',
]

int_ = lambda n: {"int": str(n)}
named = lambda family, tag, *fields: {"variant": {"family": family, "tag": tag, "fields": list(fields)}}
boom = {"error": {"name": "Boom", "fields": [int_(1)]}}
BIG = [int_(2**53), int_(2**70)]
VALUES = [
    *map(int_, (0, 1, 3, -2)), *BIG, {"float": "1.5"}, {"float": "2.0"}, {"bool": True}, {"bool": False}, {"string": "a"}, {"string": "0"}, {"string": ""}, "unit",
    {"list": []}, {"list": [int_(1), int_(2)]}, {"list": [{"string": "a"}]}, {"list": [{"list": [int_(1)]}]}, {"list": [boom]}, {"tuple": [int_(1), int_(2)]}, {"range": {"first": "1", "last": "3"}},
    named("Option", "Some", int_(1)), named("Option", "None"), {"ok": int_(1)}, {"err": boom}, boom, named("Color", "Red"), named("Color", "Green", int_(2)),
]


def wrong_calls():
    """A program with a function for every construct, and calls of each with every value."""
    text, calls = HEAD, []
    for params, bodies in ("x", ONE), ("x, y", TWO):
        for i, body in enumerate(bodies):
            name = f"f{len(params)}_{i}"
            text += f"fn {name}({params}) {{ {body} }}\n"
            for args in itertools.product(VALUES, repeat=params.count(",") + 1):
                # These would fill the memory first.
                if "filled" not in body or not any(v in BIG for v in args): calls.append({"call": name, "args": list(args)})
    return text, calls
