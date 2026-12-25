#!/usr/bin/env -S python3 -I
"""Check that a compiled program carries only what it can use.

    blood build telos.main -o out/telos
    python3 -I tools/check_size.py            exit status 1 and what is too large, or there without a use

Each program below has the parts of js/runtime.js that it must not carry, and a limit with room to grow in, about a fifth
over its size: a small change of the runtime passes, a part that every program carries again doesn't. A limit is there to
be raised when the runtime does more for the programs that carry it.
"""
import argparse, gzip, os, re, subprocess, sys, tempfile

BLOOD = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
STD = os.path.join(os.path.dirname(BLOOD), "lib/std")

HANDLERS = ["$given", "installed", "resumeHandler/CLAUSE", "resumeKont"]
TASKS = ["switchTask", "taskScope", "joinTask", "closeTasks"]
ACTORS = ["startActor", "callActor", "leaveActor"]
DELEGATES = ["taskDelegate", "abandonTasks"]
BRACKET = ["leaveBracket", "released"]
OTHERS = ["$fixed", "traversalStep", "invokeWait", "$join", "$place"]

SMALL = "fn main() -> Int { 6 * 7 }\n"
IMPORTS = "".join(f"import std/{f[:-6]}\n" for f in sorted(os.listdir(STD)) if f.endswith(".telos"))
CLOCK = "effect Clock =\n    | Now -> Int\n"
# Each call of `encode` needs an implementation for every part of the type.
CODEC = """import std/codec {encode}
import std/json {Json}
type Shape =
    | Dot
    | Line(from: (Int, Int), to: (Int, Int))
    | Group(shapes: List<Shape>, name: String?)
fn one(shape: Shape) -> Json { encode(shape) }
fn all(shapes: List<Shape>) -> Json { encode(shapes) }
fn named(shapes: List<(String, Shape)>) -> Json { encode(shapes) }
fn main() -> (Json, Json, Json) { (one(Dot), all([Dot]), named([("a", Dot)])) }
"""
# Name: the program, its limit in kilobytes, and what it has no use for.
PROGRAMS = {
    "small": (SMALL, 57, HANDLERS + TASKS + ACTORS + DELEGATES + BRACKET + OTHERS),
    "small, importing all of std": (IMPORTS + SMALL, 59, HANDLERS + TASKS + ACTORS + DELEGATES + BRACKET + OTHERS),
    "host": (CLOCK + "fn main() -> Int requires Clock { Clock.Now + 1 }\n", 61, HANDLERS + TASKS + ACTORS + DELEGATES + BRACKET + OTHERS),
    "handler": (CLOCK + "impl Noon for Clock {\n    Now => 12\n}\nfn main() -> Int { Clock.Now given Noon }\n", 77, ["resumeKont"] + TASKS + ACTORS + DELEGATES + BRACKET + OTHERS),
    "codec": (CODEC, 178, TASKS + ACTORS + DELEGATES + BRACKET),
    "tasks": ("fn main() {\n    Task.scope(fn { Task.Fork(fn { 1 }).Join })\n}\n", 81, HANDLERS + ACTORS + DELEGATES + BRACKET + OTHERS),
    "bracket": ('fn main() { bracket(fn { 1 }, fn(n) { () }, fn(n) { n }) }\n', 61, HANDLERS + TASKS + ACTORS + DELEGATES + OTHERS),
}


def carried(text):
    """The names that the runtime in front of a compiled program declares, and `function/CASE` for the cases in one."""
    runtime = text[:text.index("\n{\n")]
    names, here = set(), ""
    for line in runtime.split("\n"):
        if m := re.match(r"(?:const|let|class|function\*?) ([\w$]+)", line): names.add(here := m[1])
        elif m := re.match(r"case ([A-Z_]+):", line): names.add(f"{here}/{m[1]}")
    return names


def main():
    a = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    a.add_argument("--binary", default=os.path.join(BLOOD, "out/telos"))
    a = a.parse_args()
    wrong = []
    known = set(re.findall(r"^(?:const|let|class|function\*?) ([\w$]+)", open(os.path.join(BLOOD, "js/runtime.js"), encoding="utf-8").read(), re.M))
    print(f"{'':30}{'JavaScript':>12}{'gzip':>10}{'limit':>10}")
    with tempfile.TemporaryDirectory() as tmp:
        for name, (text, limit, useless) in PROGRAMS.items():
            source, out = os.path.join(tmp, "main.telos"), os.path.join(tmp, "main.js")
            with open(source, "w", encoding="utf-8") as f: f.write(text)
            subprocess.run([a.binary, "compile", "--js", "--out", out, source], check=True)
            with open(out, encoding="utf-8") as f: js = f.read()
            size = len(js.encode())
            print(f"{name:30}{size:12,}{len(gzip.compress(js.encode(), 9)):10,}{limit * 1000:10,}")
            if size > limit * 1000: wrong.append(f"{name}: {size:,} bytes of JavaScript, and the limit is {limit * 1000:,}")
            there = carried(js)
            for part in useless:
                if part.split("/")[0] not in known: wrong.append(f"js/runtime.js has no {part}: update this script")
                if part in there: wrong.append(f"{name}: carries {part}, which it can't use")
    for w in wrong: print(w)
    sys.exit(1 if wrong else 0)


if __name__ == "__main__": main()
