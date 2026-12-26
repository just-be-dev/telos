#!/usr/bin/env python3
"""Check that the TypeScript declarations of compiled programs are true: `telos compile --js` against the recordings of golden/.

  blood build telos.main -o out/telos
  python3 -I tools/check_js_types.py [--only NAME] [GROUP...]

Every program of golden/expected with calls is compiled. For each call that went well a TypeScript file says that the arguments,
the answer, and what passed between the program and its host on the way have the types of `app.telos.d.ts`. The type checker of
bun.lock reads them all, and the declarations themselves.
"""

import argparse, collections, json, os, re, subprocess, sys, tempfile, time
from concurrent.futures import ThreadPoolExecutor

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
from golden import GOLDEN, ROOT, corpus, recording

BLOOD = os.path.dirname(HERE)
CONFIG = {"compilerOptions": {"target": "ESNext", "module": "NodeNext", "lib": ["ESNext"], "types": [], "strict": True, "noEmit": True, "skipLibCheck": False}, "include": ["*.ts"]}


# What the types say less or more about than the program does, each with the reason.
KNOWN = {
    # The checker prints `Never` for the errors of a parameter that it doesn't know (`fn raise(r) { match r { Err(e) => e ...`).
    "conformance/cases/failures/intrinsic-errors/typed.telos", "conformance/cases/patterns/match.telos",
    # Two instances of an effect have one handler, and nothing in a request says which it is for.
    "conformance/extensions/cases/rows/other-keys.telos", "host-types",
    # `Task.scope` in a generic function: the type says `Result<Result<A, E>, Never>`, and the value is a `Result<A, E>`.
    "test/std/inbox.telos",
    # Calls `keep(n, f)` with `()` for the function.
    "eval-a4ccbd8b",
}


def value(v, hidden=()):
    """A recorded value as a TypeScript expression. `hidden`: the families of opaque types, which only a program can make."""
    if v == "unit": return "UNIT"
    (tag, x), *_ = v.items()
    if tag == "variant" and x["family"] in hidden: return "any"
    many = lambda xs: "[" + ", ".join(value(y, hidden) for y in xs) + "]"
    if tag == "int": return f"({x}n)"
    if tag == "float": return "NaN" if x in ("NaN", "inf", "-inf") else f"({x})"
    if tag in ("bool", "string"): return json.dumps(x)
    if tag == "list": return many(x)
    if tag == "tuple": return f"new Tuple({many(x)})"
    if tag in ("ok", "err"): return f'new Variant("Result", "{tag.capitalize()}", {many([x])})'
    if tag == "error": return f'new Variant("error", {json.dumps(x["name"])}, {many(x["fields"])})'
    if tag == "variant": return f'new Variant({json.dumps(x["family"])}, {json.dumps(x["tag"])}, {many(x["fields"])})'
    if tag == "range": return f'new RangeValue({x["first"]}n, {x["last"]}n)'
    return "any"  # A recording has only the text of a record or a function.


def event(text):
    """What a recorded event says, and the value if it is the end of a call. A long one is cut short, and says nothing."""
    try: e, _ = json.JSONDecoder().raw_decode(text)
    except ValueError: return {}, None
    return ({}, e) if e == "unit" or next(iter(e)) in VALUES else (e, None)


VALUES = {"int", "float", "bool", "string", "list", "tuple", "ok", "err", "error", "variant", "range", "opaque"}


def claims(commands, events, hidden):
    """(type, expression) for what the recorded calls show."""
    many = lambda xs: "[" + ", ".join(value(x, hidden) for x in xs) + "]"
    entry, asked = None, {}
    for command, text in zip(commands, events):
        c, (e, done) = json.loads(command), event(text)
        name = c.get("call", c.get("begin"))
        if name is not None: entry, asked = f"Entries[{json.dumps(name)}]", {}
        if "refused" in e or e.get("failed", {}).get("kind") == "host": continue  # It didn't fit.
        if name is not None: yield f'{entry}["args"]', many(c.get("args") or [])
        given = [(0, c["resume"])] if "resume" in c else [(c["answer"], c.get("with", "unit"))] if "answer" in c else c.get("answers", [])
        for i, v in given:
            if i in asked: yield f"Awaited<ReturnType<{asked[i]}>>", value(v, hidden)
        s = e.get("suspended")
        if not e and done is None: asked = {}
        requests = [(0, s["effect"], s["op"], s["args"])] if isinstance(s, dict) else [(i, *what.split(" ")[1].rsplit(".", 1), args) for i, what, args in e.get("waiting", [])]
        for i, effect, op, args in requests:
            asked[i] = f'{entry}["handlers"][{json.dumps(effect)}][{json.dumps(op)}]'
            yield f"Parameters<{asked[i]}>", many(args)
        if done is not None: yield f'{entry}["result"]', value(done, hidden)


def main():
    a = argparse.ArgumentParser()
    a.add_argument("--binary", default=os.path.join(BLOOD, "out/telos"))
    a.add_argument("--checker", default=os.path.join(ROOT, "node_modules/.bin/tsrs"))
    a.add_argument("--jobs", type=int, default=os.cpu_count())
    a.add_argument("--limit", type=int, default=20, help="how many errors to show")
    a.add_argument("--only", metavar="NAME")
    a.add_argument("--keep", metavar="DIR", help="where the declarations go")
    a.add_argument("groups", nargs="*")
    a = a.parse_args()
    binary, began, count = os.path.abspath(a.binary), time.monotonic(), collections.Counter()
    with tempfile.TemporaryDirectory() as tmp:
        folder = a.keep or os.path.join(tmp, "types")
        os.makedirs(folder, exist_ok=True)
        todo = []
        for group, (cwd, names) in corpus(tmp).items():
            if a.groups and group not in a.groups: continue
            for name, lines in recording(f"{GOLDEN}/expected/{group}.txt").items():
                commands = [l[2:] for l in lines if l.startswith("> ")]
                if not commands or name not in names or name in KNOWN and not a.only or a.only and a.only != name: continue
                todo.append((f"{group} {name}", cwd, names[name], commands, [l[2:] for l in lines if l.startswith("< ")], f"p{len(todo)}"))

        def made(t):
            name, cwd, path, commands, events, module = t
            p = subprocess.run([binary, "compile", "--js", "--out", os.path.join(folder, module + ".js"), path], cwd=cwd, capture_output=True, text=True)
            if p.returncode: return p.stderr.strip()
            with open(os.path.join(folder, module + ".d.ts")) as f: hidden = re.findall(r'\[\$held\]: readonly \["([^"]*)"', f.read())
            said = list(dict.fromkeys(claims(commands, events, hidden)))
            text = [f"// {name}", f'import {{ RangeValue, Tuple, UNIT, Variant, type Entries }} from "./{module}.js";', "declare const any: any;"]
            text += [f"export const c{i}: {ty} = {x};" for i, (ty, x) in enumerate(said)]
            with open(os.path.join(folder, module + "_use.ts"), "w") as f: f.write("\n".join(text) + "\n")
            return len(said)

        with ThreadPoolExecutor(a.jobs) as pool: results = list(pool.map(made, todo))
        for t, r in zip(todo, results):
            if isinstance(r, str): count["not compiled"] += 1; print(f"=== {t[0]}: {r}")
            else: count["programs"] += 1; count["values"] += r
        with open(os.path.join(folder, "tsconfig.json"), "w") as f: json.dump(CONFIG, f)
        with open(os.path.join(folder, "package.json"), "w") as f: f.write('{"type": "module"}')
        p = subprocess.run([a.checker, "--pretty", "false", "-p", folder], cwd=folder, capture_output=True, text=True)
        names = {t[5]: t[0] for t in todo}
        for line in (p.stdout + p.stderr).splitlines():
            m = re.match(r"(p\d+)", line)
            if m: count["wrong"] += 1
            if count["wrong"] <= a.limit: print(f"=== {names[m[1]]}: {line}" if m else line)
    print(f"{dict(count)} in {time.monotonic() - began:.0f} s")
    sys.exit(1 if p.returncode or count["not compiled"] else 0)


if __name__ == "__main__": main()
