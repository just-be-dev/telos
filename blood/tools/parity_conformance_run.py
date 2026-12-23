#!/usr/bin/env -S python3 -I
"""Parity of the conformance runner between the Blood port and the Rust reference.

Both run every shipped case, then thousands of cases with planted mistakes (values, locations, codes, kinds,
requests, script answers, capabilities, arguments, signatures, sources), and must print the same items
(subject, tier, verdict, every mismatch with its JSON path) and the same reports.

  blood build telos.conformance_run.main -o out/conformance-run
  (cd tools/reference/conformance-ref && CARGO_TARGET_DIR=... cargo build --release)
  tools/parity_conformance_run.py [--mutants N] [--seed S]
"""
import argparse
import copy
import json
import os
import random
import re
import shutil
import subprocess
import sys
import tempfile
from collections import Counter
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

HERE = Path(__file__).resolve().parent.parent
CORPUS = Path(__file__).resolve().parents[2] / "conformance"
CORPORA = ["cases", "spec/cases", "extensions/cases"]
SETTINGS = [[], ["--informative"], ["--artifacts"], ["--informative", "--artifacts"]]
SIZED = re.compile(r"\bU?Int(8|16|32|64)\b")


def gap(path, case):
    """Why this case differs whatever the runner does (differences/conformance-run.md), if it does."""
    files = [case["source"], *case.get("modules", {}).values()]
    if any(SIZED.search((path.parent / f).read_text()) for f in files if (path.parent / f).is_file()):
        return "sized integers"
    if path.parent.name == "interpolation" and path.name.startswith("not-displayable."):
        return "a message that counts the sized integers"
    return None


# --- mistakes --------------------------------------------------------------------------------------

LEAVES = [{"int": "0"}, {"int": "7"}, {"int": "-1"}, {"bool": True}, {"bool": False}, "unit", {"string": ""}, {"string": "é😀\n"}, {"float": "1.5"}, {"float": "-0.0"},
          {"tuple": [{"int": "1"}, {"int": "2"}]}, {"list": []}, {"list": [{"int": "3"}, {"int": "4"}]}, {"range": {"first": "1", "last": "3"}}, {"ok": "unit"}, {"ok": {"int": "1"}},
          {"err": {"error": {"name": "NotFound", "fields": []}}}, {"err": {"string": "no error"}}, {"error": {"name": "Nope", "fields": [{"int": "1"}]}},
          {"variant": {"family": "Option", "tag": "None", "fields": []}}, {"variant": {"family": "Option", "tag": "Some", "fields": [{"int": "1"}]}},
          {"variant": {"family": "Option", "tag": "Some", "fields": []}}, {"variant": {"family": "Result", "tag": "Ok", "fields": [{"int": "1"}]}}, {"variant": {"family": "Nope", "tag": "A", "fields": []}},
          {"variant": {"family": "error", "tag": "NotFound", "fields": []}}, {"opaque": "<closure>"}]
HUGE = {"int": "123456789012345678901234567890"}

VALUES = LEAVES + [HUGE, {"int": "-9223372036854775808"}, {"float": "5e-324"}, {"float": "1e16"}, {"float": "0.30000000000000004"}, {"string": '"\\\t\u0001\u2028'},
                   {"tuple": []}, {"tuple": [{"int": "1"}]}, {"list": [{"tuple": [{"ok": "unit"}, {"opaque": "<closure>"}]}]}, {"range": {"first": "3", "last": "-123456789012345678901234567890"}},
                   {"error": {"name": "Broken", "fields": [{"int": "1"}]}}, {"error": {"name": "Broken", "fields": []}}, {"err": {"error": {"name": "Broken", "fields": [{"int": "1"}]}}},
                   {"variant": {"family": "error", "tag": "Broken", "fields": [{"int": "1"}]}}, {"variant": {"family": "Result", "tag": "Err", "fields": [{"error": {"name": "Broken", "fields": [{"int": "1"}]}}]}},
                   {"variant": {"family": "Result", "tag": "Ok", "fields": []}}, {"variant": {"family": "Option", "tag": "Ok", "fields": [{"int": "1"}]}}, {"variant": {"family": "Tree", "tag": "Leaf", "fields": []}},
                   {"variant": {"family": "Tree", "tag": "Node", "fields": [{"variant": {"family": "Tree", "tag": "Leaf", "fields": []}}, {"int": "1"}]}}, {"variant": {"family": "Option", "tag": "Leaf", "fields": []}}]

# What few shipped cases reach: every form of value in and out, records and functions as results, what the runtime does
# not have, an incomplete check, cleanup that waits on the host, tasks, and operations that are not granted.
PROGRAM = """effect Ask =
    | Get -> Int
    | Put(n: Int) -> Unit
effect Other =
    | Get -> Int
error Broken(n: Int)
type Tree =
    | Leaf
    | Node(Tree, Int)

impl twice() for Ask {
    Get, resume => {
        resume(1)
    }
    Put(n), resume => {
        resume(())
    }
}

fn same(x) { x }
fn typed(x: Tree) { x }
fn record() { { b: 1, a: (true, "x") } }
fn mixed() { (fn { 1 }, { a: 2.5 }) }
fn fails(n: Int) -> Result<Int, Broken> {
    n < 0 ? { Broken(n) }
    n
}
fn divide(a: Int, b: Int) { a / b }
fn ask() { Ask.Get + Ask.Get }
fn both() { Ask.Get + Other.Get }
fn cleanup() { bracket(fn { Ask.Get }, fn(n) { Ask.Put(n) }, fn(n) { Ask.Get + n }) }
fn forked() {
    Task.scope(fn(tasks) {
        let a = tasks.Fork(fn { Ask.Get })
        a.Join
    })! given twice()
}
fn tasks() {
    Task.scope(fn(tasks) {
        let a = tasks.Fork(fn { Ask.Get })
        let b = tasks.Fork(fn { Ask.Put(7) })
        (a.Join, b.Join)
    })!
}
"""
INCOMPLETE = "effect A =\n    | Get -> Int\neffect B =\n    | Get -> Int\nfn f(x) {\n    let n = x.Get\n    g(x)\n}\nfn g(y: A) -> Int { f(y) }\n"


def extra(root):
    """Write the cases of `PROGRAM` and `INCOMPLETE` below `root`."""
    get, put = {"effect": "Ask", "op": "Get", "args": []}, {"effect": "Ask", "op": "Put", "args": [{"int": "4"}]}
    used = {"kind": "host", "loc": None, "message": "This suspension token was already resumed; a token is one-shot"}
    answer = {"request": get, "resume": {"int": "4"}}

    def call(entry, *args, expect="unit"):
        return {"name": f"call {entry}", "mode": "call", "entry": entry, "args": list(args), "expect": {"value": expect, "display": "?"}}

    def start(entry, *script, grant=("Ask",), args=(), expect={"value": "unit"}):
        return {"name": f"start {entry}", "mode": "start", "entry": entry, "args": list(args), "capabilities": list(grant), "script": list(script), "expect": expect}

    cancelled = {"cancelled": True}
    runs = {
        "values": [call(f, v, expect=v) for v in VALUES for f in ("same", "typed")] + [call("record"), call("mixed"), call("fails", {"int": "-1"}), call("fails", {"int": "1"}), call("divide", {"int": "1"}, {"int": "0"})],
        "requests": [call("ask"), start("ask"), start("ask", answer, answer), start("ask", answer), start("ask", answer, answer, answer), start("ask", grant=()), start("both", answer, grant=("Ask",)),
                     start("both", answer, grant=("Ask", "Other")), start("ask", {**answer, "resume": {"bool": True}}, {"reuse": "resume", "answer": {"int": "4"}, "expect": used}),
                     start("ask", answer, {"reuse": "cancel", "expect": used}, {"reuse": "resume", "expect": used}, answer), start("same", args=[{"int": "1"}]), start("divide", args=[{"int": "1"}, {"int": "0"}])],
        "cleanup": [start("cleanup", answer, answer, {"request": put, "resume": "unit"}), start("cleanup", answer, {"request": get, "cancel": True}, expect=cancelled),
                    start("cleanup", answer, {"request": get, "cancel": True}, {"reuse": "resume", "answer": "unit", "expect": used}, {"reuse": "cancel", "expect": used}, expect=cancelled),
                    start("cleanup", answer, answer, {"request": put, "cancel": True}, {"reuse": "cancel", "expect": used}, expect=cancelled), start("cleanup", {"request": get, "cancel": True}, expect=cancelled)],
        "tasks": [call("forked"), start("forked"), start("tasks", answer, {**answer, "request": {**put, "args": [{"int": "7"}]}, "resume": "unit"}), start("tasks", {"request": get, "cancel": True}, expect=cancelled)],
        "incomplete": [call("f", {"int": "1"})],
    }
    (root / "extra").mkdir(parents=True)
    for name, listed in runs.items():
        case = {"format": "telos-conformance/1", "title": name, "source": f"{name}.telos", "tier": "normative", "load": "ok", "check": {"status": "verified", "diagnostics": [], "types": {}},
                "signatures": {"f": {"params": [], "requirements": []}, "ask": {"params": [], "requirements": ["Ask"]}}, "runs": listed}
        (root / "extra" / f"{name}.telos").write_text(INCOMPLETE if name == "incomplete" else PROGRAM)
        (root / "extra" / f"{name}.json").write_text(json.dumps(case, ensure_ascii=False))


def tweak(rng, v, huge=True):
    """A value near `v`: one leaf changed, an item more or fewer, another tag, or something else."""
    if rng.random() < 0.15:
        return copy.deepcopy(rng.choice(VALUES))
    if isinstance(v, str):
        return copy.deepcopy(rng.choice(VALUES))
    ((tag, x),) = v.items()
    if tag == "int":
        return HUGE if huge and rng.random() < 0.1 else {"int": str(int(x) + rng.choice([-1, 1, 2]))} if len(x) < 6 else {"int": x[:-1]}
    if tag == "bool":
        return {"bool": not x}
    if tag in ("string", "opaque"):
        return {tag: rng.choice([x + "x", x[1:], x.upper(), ""])}
    if tag == "float":
        return {"float": rng.choice(["0.0", "-0.0", "1e300", "0.1", repr(float(x) + 1)])}
    if tag == "range":
        return {"range": {**x, rng.choice(["first", "last"]): str(rng.randint(-3, 5))}}
    if tag in ("ok", "err"):
        return {"err" if tag == "ok" else "ok": x} if rng.random() < 0.3 else {tag: tweak(rng, x, huge)}
    if tag in ("error", "variant"):
        choice = rng.randrange(4)
        if choice == 0 and tag == "variant":
            return {tag: {**x, "family": rng.choice(["Option", "Result", "error", x["family"] + "x"])}}
        if choice == 1:
            key = "name" if tag == "error" else "tag"
            return {tag: {**x, key: x[key] + "x"}}
        return {tag: {**x, "fields": items(rng, x["fields"], huge)}}
    return {tag: items(rng, x, huge)}


def items(rng, xs, huge=True):
    xs = list(xs)
    choice = rng.random()
    if xs and choice < 0.6:
        i = rng.randrange(len(xs))
        xs[i] = tweak(rng, xs[i], huge)
    elif xs and choice < 0.75:
        xs.pop(rng.randrange(len(xs)))
    elif len(xs) > 1 and choice < 0.85:
        rng.shuffle(xs)
    else:
        xs.insert(rng.randrange(len(xs) + 1), copy.deepcopy(rng.choice(VALUES)))
    return xs


def loc(rng, at):
    if at is None:
        return {"line": rng.randint(1, 9), "col": rng.randint(1, 9)}
    return rng.choice([None, {**at, "line": at["line"] + 1}, {**at, "col": at["col"] + 1}, {**at, "col": max(1, at["col"] - 1)}])


def failure(rng, f):
    f = dict(f)
    key = rng.choice(["kind", "loc", "message"])
    if key == "kind":
        f["kind"] = rng.choice([k for k in ("syntax", "runtime", "host") if k != f["kind"]])
    elif key == "loc":
        f["loc"] = loc(rng, f["loc"])
    elif "message" in f and rng.random() < 0.3:
        del f["message"]
    else:
        f["message"] = f.get("message", "") + "!"
    return f


def request(rng, r):
    key = rng.choice(["effect", "op", "args"])
    return {**r, key: items(rng, r["args"]) if key == "args" else r[key] + "x"}


def outcome(rng, e, start):
    if rng.random() < 0.15:
        return copy.deepcopy(rng.choice([{"value": "unit"}, {"failure": {"kind": "host", "loc": None}}, {"failure": {"kind": "runtime", "loc": {"line": 1, "col": 1}, "message": "m"}}]
                                        + ([{"cancelled": True}, {"pending": {"effect": "Io", "op": "Read", "args": []}}] if start else [])))
    if "failure" in e:
        return {"failure": failure(rng, e["failure"])}
    if "pending" in e:
        return {"pending": request(rng, e["pending"])}
    if "value" in e:
        if rng.random() < 0.25:
            return {**e, "display": e.get("display", "") + "?"}
        return {**e, "value": tweak(rng, e["value"])}
    return {"value": "unit"}


def names(source):
    return re.findall(r"^(?:pub )?fn (\w+)", source, re.M), re.findall(r"^(?:pub )?effect (\w+)", source, re.M)


def plant(rng, case, source):
    """One mistake in `case`, in place: its name, or None when it does not apply. Text returned
    with it replaces the source."""
    runs = case["runs"]
    kind = rng.choice("value value request request answer answer capability arguments signature location code tier entry mode script reuse load failure source types module".split())
    run = rng.choice(runs) if runs else None
    start = run is not None and run["mode"] == "start"
    script = run.get("script") if run else None
    steps = [s for s in script or [] if "request" in s]
    fns, effects = names(source)
    if kind == "value":
        if not run:
            return None
        run["expect"] = outcome(rng, run["expect"], start)
    elif kind == "failure":
        failing = [r for r in runs if "failure" in r["expect"]]
        reuses = [s for r in runs for s in r.get("script") or [] if "reuse" in s]
        if not failing and not reuses:
            return None
        at = rng.choice(failing + reuses)
        if "reuse" in at:
            at["expect"] = failure(rng, at["expect"])
        else:
            at["expect"] = {"failure": failure(rng, at["expect"]["failure"])}
    elif kind == "request":
        if not steps:
            return None
        s = rng.choice(steps)
        s["request"] = request(rng, s["request"])
    elif kind == "answer":
        answers = [s for s in steps if "resume" in s]
        if not answers:
            return None
        s = rng.choice(answers)
        s["resume"] = tweak(rng, s["resume"], huge=False)
    elif kind == "script":
        if not steps:
            return None
        i = rng.randrange(len(script))
        choice = rng.randrange(4)
        if choice == 0:
            del script[i:]
        elif choice == 1:
            script.insert(i, copy.deepcopy(rng.choice(steps)))
        elif choice == 2:
            script.pop(i)
        else:
            j = script.index(rng.choice(steps))
            script[j:] = [{"request": script[j]["request"], "cancel": True}]
            run["expect"] = {"cancelled": True}
    elif kind == "reuse":
        if not steps:
            return None
        at = script.index(rng.choice(steps)) + 1
        for _ in range(rng.randint(1, 2)):
            step = {"reuse": rng.choice(["resume", "cancel"]), "expect": {"kind": "host", "loc": None, "message": "This suspension token was already resumed; a token is one-shot"}}
            if step["reuse"] == "resume" and rng.random() < 0.8:
                step["answer"] = copy.deepcopy(rng.choice(VALUES))
            script.insert(at, step)
    elif kind == "capability":
        if not start:
            return None
        granted = run.get("capabilities", [])
        run["capabilities"] = rng.choice([[], granted + ["Nope"], granted[1:], granted + effects, granted[::-1], granted * 2, granted + ["Wait"], granted + ["Iterate"]])
    elif kind == "arguments":
        if not run:
            return None
        run["args"] = items(rng, run["args"], huge=False)
    elif kind == "signature":
        known = case.setdefault("signatures", {})
        if known and rng.random() < 0.7:
            s = known[rng.choice(list(known))]
            key = rng.choice(["params", "requirements"])
            s[key] = rng.choice([s[key] + ["x"], s[key][1:], s[key][::-1], [x + "x" for x in s[key]]])
        else:
            known[rng.choice(fns + ["nope"])] = {"params": [], "requirements": rng.choice([[], effects])}
    elif kind == "location":
        check = case.get("check")
        if not check or not check["diagnostics"]:
            return None
        d = rng.choice(check["diagnostics"])
        d["loc"] = loc(rng, d["loc"])
    elif kind == "code":
        check = case.setdefault("check", {"status": "verified", "diagnostics": []})
        choice = rng.randrange(4)
        if choice == 0 or not check["diagnostics"]:
            check["status"] = rng.choice(["verified", "incomplete", "rejected"])
            if rng.random() < 0.5:
                check["diagnostics"].insert(0, {"code": "made-up", "severity": "warning", "loc": None})
        else:
            d = rng.choice(check["diagnostics"])
            if choice == 1:
                d["code"] += "-x"
            elif choice == 2:
                d["severity"] = rng.choice(["error", "warning", "incomplete"])
            else:
                rng.choice([lambda: check["diagnostics"].remove(d), check["diagnostics"].reverse, lambda: d.update(message=d.get("message", "") + ".")])()
    elif kind == "types":
        check = case.setdefault("check", {"status": "verified", "diagnostics": []})
        types = check.setdefault("types", {})
        types[rng.choice([*types, *fns, "nope"])] = rng.choice(["Int", "fn() -> Unit", ""])
    elif kind == "tier":
        if run and rng.random() < 0.6:
            run["tier"] = "legacy" if run.get("tier", case["tier"]) == "normative" else "normative"
        else:
            case["tier"] = "legacy" if case["tier"] == "normative" else "normative"
    elif kind == "entry":
        if not run:
            return None
        run["entry"] = rng.choice(fns + ["nope", ""])
    elif kind == "mode":
        if not run:
            return None
        if start:
            run["mode"] = "call"
            run.pop("script", None)
            run.pop("capabilities", None)
            if "value" not in run["expect"]:
                run["expect"] = {"failure": {"kind": "host", "loc": None}}
        else:
            run.update(mode="start", script=[], capabilities=rng.choice([[], effects]))
    elif kind == "load":
        if case["load"] == "ok":
            case["load"] = {"failure": {"kind": rng.choice(["syntax", "runtime"]), "loc": rng.choice([None, {"line": 1, "col": 1}])}}
            case["runs"] = []
            case.pop("signatures", None)
        elif rng.random() < 0.2:
            case["load"] = "ok"
            case["runs"] = [{"name": "never", "mode": "call", "entry": "main", "args": [], "expect": {"value": "unit"}, "tier": rng.choice(["normative", "legacy"])}]
            case["signatures"] = {"main": {"params": [], "requirements": []}}
        else:
            case["load"] = {"failure": failure(rng, case["load"]["failure"])}
    elif kind == "module":
        modules = case.get("modules")
        choice = rng.randrange(3)
        if choice == 0 and not modules:
            case["modules"] = {}
        elif modules and choice == 1:
            modules.pop(rng.choice(list(modules)))
        elif modules:
            modules[rng.choice([*modules, "other"])] = rng.choice(list(modules.values()))
        else:
            return None
    else:
        return kind, damage(rng, source)
    return kind, None


def damage(rng, text):
    """The source with a small edit that often still parses, or often still checks."""
    tokens = list(re.finditer(r'"[^"\n]*"|\w+|[^\w\s]', text))
    choice = rng.randrange(6)
    if choice == 0:
        lines = text.split("\n")
        lines.pop(rng.randrange(len(lines)))
        return "\n".join(lines)
    if choice == 1:
        return re.sub(r"\n", rng.choice(["\r\n", "\n\n", " // é😀\n"]), text, count=rng.randint(1, 9))
    t = rng.choice(tokens)
    if choice == 2:
        return text[: t.start()] + text[t.end():]
    if choice == 3:
        return text[: t.start()] + t[0] + " " + text[t.start():]
    numbers = [t for t in tokens if t[0].isdigit()]
    if choice == 4 and numbers:
        t = rng.choice(numbers)
        return text[: t.start()] + rng.choice(["0", "1", '"é"', "true"]) + text[t.end():]
    return text[: t.start()] + rng.choice(tokens)[0] + text[t.end():]


# --- running ---------------------------------------------------------------------------------------


def run(binary, directory, options, timeout):
    """The output for each case, the lines after the last one, and how a run that did not finish ended."""
    try:
        done = subprocess.run([binary, directory, *options], capture_output=True, timeout=timeout)
        out, end = done.stdout, f"exit {done.returncode}: {done.stderr[-300:]!r}" if done.returncode or done.stderr else None
    except subprocess.TimeoutExpired as e:
        out, end = e.stdout or b"", "timeout"
    cases, tail, current = {}, [], None
    for line in out.decode(errors="replace").removesuffix("\n").split("\n"):
        if tail or line == "" or line[:5] in ("ok   ", "FAIL ", "pend "):
            tail.append(line)
        elif line.startswith("  ") and current is not None:
            cases[current].append(line)
        else:
            current = line
            cases[current] = []
    return cases, tail, end


DISPLAY = re.compile(r'((?:"display":|\.display: expected "(?:[^"\\]|\\.)*", observed ))("(?:[^"\\]|\\.)*")')


def rendering(ours, theirs):
    """Whether two lines differ only as differences/embed.md says: Rust shows a value that holds a function in its own debug form."""
    a, b = ([m[2] for m in DISPLAY.finditer(line)] for line in (ours, theirs))
    return DISPLAY.sub(r"\1", ours) == DISPLAY.sub(r"\1", theirs) and all(x == y or 'Opaque(\\"' in y and "Opaque(" not in x for x, y in zip(a, b))


class Comparison:
    def __init__(self, args):
        self.args, self.bad, self.shown, self.endless, self.renderings, self.slow = args, 0, 0, 0, 0, []

    def differ(self, ours, theirs):
        if len(ours) != len(theirs):
            return True
        unlike = [(a, b) for a, b in zip(ours, theirs) if a != b]
        known = sum(rendering(a, b) for a, b in unlike)
        self.renderings += known
        return known < len(unlike)

    def report(self, what, ours, theirs):
        self.bad += 1
        if self.shown < self.args.show:
            self.shown += 1
            lines = [(a, b) for a, b in zip(ours + ["(end)"] * len(theirs), theirs + ["(end)"] * len(ours)) if a != b][:3]
            print(f"  DIFFERS {what}")
            for a, b in lines:
                print(f"    rust:  {b[:400]}\n    blood: {a[:400]}")

    def compare(self, what, directory, options):
        """Run both on `directory`. A case that stops either is taken out and the rest run again."""
        while True:
            with ThreadPoolExecutor(2) as pool:
                ours, theirs = pool.map(lambda b: run(b, directory, options, self.args.timeout), (self.args.bin, self.args.reference))
            stopped = {side: (list(r[0])[-1], r[2]) for side, r in (("blood", ours), ("rust", theirs)) if r[2] and r[0]}
            if not stopped:
                break
            same = len(stopped) == 2 and stopped["blood"] == stopped["rust"]
            for side, (case, end) in stopped.items():
                if end != "timeout":
                    self.report(f"{what} {' '.join(options)} {case}: {side} stopped", [end], ["(goes on)"])
                elif same:
                    self.endless += 1
                else:
                    # A mistake made a loop endless; it stops at a limit of the runtime, which one side takes longer to reach.
                    self.slow.append(f"{side}: {what} {' '.join(options)} {case}")
                (directory / f"{case}.json").unlink(missing_ok=True)
                if same:
                    break
        for case in dict.fromkeys([*ours[0], *theirs[0]]):
            a, b = ours[0].get(case, ["(missing)"]), theirs[0].get(case, ["(missing)"])
            if self.differ(a, b):
                self.report(f"{what} {' '.join(options)} {case}", a, b)
        if self.differ(ours[1], theirs[1]):
            self.report(f"{what} {' '.join(options)} report", ours[1], theirs[1])
        return ours[0], theirs[0]


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--bin", default=HERE / "out/conformance-run")
    ap.add_argument("--reference", default=Path(os.environ.get("CARGO_TARGET_DIR", Path(__file__).resolve().parent / "reference/conformance-ref/target")) / "release/run")
    ap.add_argument("--mutants", type=int, default=6000)
    ap.add_argument("--seed", type=int, default=20261223)
    ap.add_argument("--timeout", type=float, default=60, help="seconds for one run over a directory")
    ap.add_argument("--show", type=int, default=10, help="how many differences to print")
    ap.add_argument("--all", action="store_true", help="leave no case out: for a reference from before the sized integers (1d77ff5)")
    ap.add_argument("--keep", type=Path, help="write the mutants here and leave them")
    args = ap.parse_args()
    both = Comparison(args)
    with tempfile.TemporaryDirectory() as tmp:
        tmp = args.keep or Path(tmp)
        extra(tmp / "made")
        corpora = {**{name: CORPUS / name for name in CORPORA}, "extra": tmp / "made/extra"}
        usable = []
        for name, origin in corpora.items():
            shutil.copytree(origin, tmp / "all" / name)
            shutil.copytree(origin, tmp / "gaps" / name)
            gaps = Counter()
            for path in sorted((tmp / "all" / name).rglob("*.json")):
                case = json.loads(path.read_text())
                why = None if args.all else gap(path, case)
                gaps[why] += 1
                other = tmp / "gaps" / name / path.relative_to(tmp / "all" / name)
                (path if why else other).unlink()
                if not why:
                    usable.append((name, path, case))
            for options in SETTINGS:
                for unpinned in ([], ["--unpinned"]):
                    ours, _ = both.compare(name, tmp / "all" / name, options + unpinned)
                    lines = Counter(line.split("\t")[2].split(" ")[0] for case in ours.values() for line in case if "\t" in line)
                    print(f"{name} {' '.join(options + unpinned)}: {len(ours)} cases, {sum(lines.values())} items: {dict(lines)}")
            left = {k: v for k, v in gaps.items() if k}
            if left:
                quiet = [run(b, tmp / "gaps" / name, ["--informative", "--unpinned"], args.timeout)[0] for b in (args.bin, args.reference)]
                print(f"{name}: left out {left}; {sum(quiet[0][c] != quiet[1][c] for c in quiet[1])} of them differ")
        print(f"shipped cases: {both.bad} differences")

        rng = random.Random(args.seed)
        running = [u for u in usable if u[2]["runs"]]
        scripted = [u for u in usable if any(r.get("script") for r in u[2]["runs"])]
        kinds, seen, items_seen, caught = Counter(), Counter(), Counter(), Counter()
        for part, options in enumerate(SETTINGS):
            planted = {}
            root = tmp / f"mutants{part}"
            for name, origin in corpora.items():
                shutil.copytree(origin, root / name, ignore=shutil.ignore_patterns("*.json"))
            for n in range(args.mutants // len(SETTINGS)):
                name, path, case = rng.choice(rng.choice([usable, running, scripted, scripted]))
                case = copy.deepcopy(case)
                folder = root / name / path.relative_to(tmp / "all" / name).parent
                source = (folder / case["source"]).read_text()
                done = []
                while len(done) < 1 or rng.random() < 0.25:
                    try:
                        made = plant(rng, case, source)
                    except (IndexError, ValueError):
                        continue
                    if not made:
                        continue
                    done.append(made[0])
                    if made[1] is not None:
                        source = made[1]
                        case["source"] = f"{path.stem}.m{n}.telos"
                        (folder / case["source"]).write_text(source, newline="")
                (folder / f"{path.stem}.m{n}.json").write_text(json.dumps(case, ensure_ascii=False))
                planted[f"{name}/{path.relative_to(tmp / 'all' / name).with_suffix('')}.m{n}"] = done
            before = both.bad
            ours, _ = both.compare("mutant", root, options + (["--unpinned"] if part % 2 else []))
            for case, lines in ours.items():
                verdicts = [line.split("\t")[2].split(" ")[0] for line in lines if "\t" in line]
                items_seen.update(verdicts)
                state = "malformed" if lines == ["  malformed"] else "failing" if "fail" in verdicts else "pending" if "pending" in verdicts else "passing"
                seen[state] += 1
                for kind in planted[case]:
                    kinds[kind] += 1
                    caught[kind] += state in ("failing", "pending")
            print(f"mutants {' '.join(options)}: {len(ours)}, {both.bad - before} differences")
        print(f"mutants: {dict(seen)}; items {dict(items_seen)}")
        print("planted (with a mismatch or pending / all): " + ", ".join(f"{k} {caught[k]}/{kinds[k]}" for k in sorted(kinds)))
    if both.endless:
        print(f"{both.endless} mutants do not end within the time limit in either")
    for case in both.slow:
        print(f"not compared, over the time limit in {case}")
    if both.renderings:
        print(f"{both.renderings} lines differ only in how a value holding a function is shown (differences/embed.md)")
    print(f"{both.bad} differences")
    sys.exit(1 if both.bad else 0)


if __name__ == "__main__":
    main()
