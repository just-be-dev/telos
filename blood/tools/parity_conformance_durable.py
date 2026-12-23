#!/usr/bin/env -S python3 -I
"""Parity of the host scenarios (JournalHost) between the Blood port and the Rust reference.

Both run every scenario of the pending programs, then of edited copies of them: lines dropped, doubled and
swapped, texts, numbers and names changed, and the hand-written edits below. They must agree on the state of
every scenario and on the evidence of every one that passes. The differences of
differences/conformance-durable.md are recognised by what Blood says and counted.

At the end: how many edits fail in some scenario although the program loads, and for each scenario how many of
them make it fail. A scenario no edit fails is an error.

  blood build telos.conformance_durable.main -o out/conformance-durable
  (cd tools/reference/conformance-ref && CARGO_TARGET_DIR=... cargo build --release)
  tools/parity_conformance_durable.py [--reference .../release/durable] [--per-program N] [--seed S] [-v]
  tools/parity_conformance_durable.py --faults     no Rust: plants the faults below in a copy of blood/, one at a
                                                   time, and prints the scenarios each makes fail (about 5 s each)
"""
import argparse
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
PENDING = Path(__file__).resolve().parents[2] / "conformance/extensions/pending"
TARGET = Path(os.environ.get("CARGO_TARGET_DIR", HERE / "tools/reference/conformance-ref/target"))

BRACKET = 'bracket(fn { Log.Ev("acq") }, fn(_) { Log.Ev("rel") }, fn(_) { Log.Ev("use") })'
# The first occurrence outside the comments of each left side becomes the right side.
SCOPED = [
    ('fn(_) { Log.Ev("rel") }', "fn(_) { () }"), ('fn(_) { Log.Ev("rel") }', 'fn(_) { Log.Ev("rel")\n Log.Ev("rel") }'),
    ('fn { Log.Ev("acq") }', "fn { () }"), ('fn(_) { Log.Ev("use") }', "fn(_) { () }"), ('fn(_) { Log.Ev("use") }', 'fn(_) { Log.Ev("use")\n Log.Ev("use") }'),
    (BRACKET, 'Log.Ev("acq")\n    Log.Ev("use")\n    Log.Ev("rel")'), (BRACKET, BRACKET + "\n    " + BRACKET), (BRACKET, BRACKET + '\n    Log.Ev("end")'), (BRACKET, 'Log.Ev("start")\n    ' + BRACKET),
    (BRACKET, BRACKET.replace('fn(_) { Log.Ev("use") }', f"fn(_) {{ {BRACKET} }}")),
]
RELEASE_FAILURE = 'error First\nerror Second\n\nfn main() requires Log {\n    bracket(fn { Log.Ev("acq") }, fn(_) { Second }, fn(_) { First })!'
FAIL_FAST = 'error Boom\n\nfn main() requires Log {\n    Task.scope(fn {\n        let b = Task.Fork(fn { Log.Ev("b") })\n        let a = Task.Fork(fn { Boom })'
SELECTIVE = """type Next =
    | Received(String)
    | TimedOut

fn next(incoming: Effect<Wait, String>) -> Effect<Wait, Next> {
    let message = Effect<Wait>.Map(incoming, Received)"""
EDITS = {
    "cleanup/cancel-while-suspended": SCOPED,
    "cleanup/masked-release": SCOPED,
    "durability/worker-loss": SCOPED,
    "cleanup/release-failure": [
        ("fn(_) { Second }", "fn(_) { () }"), ("fn(_) { Second }", "fn(_) { First }"), ("fn(_) { First }", "fn(_) { Second }"), ("fn(_) { First }", "fn(_) { 1 }"), ("fn(_) { First })!", "fn(_) { Log.Ev(\"use\")\n First })!"),
        ("fn(_) { First }", "fn(_) { Err((First, 1)) }"), ("fn(_) { Second }", "fn(_) { Err((Second, 1)) }"), ("fn(_) { First }", 'fn(_) { Err("First") }'), ("fn(_) { First })!", "fn(_) { First })"), ("fn(_) { First })!", "fn(_) { First })! ?? { () }"),
        ('bracket(fn { Log.Ev("acq") }, fn(_) { Second }, fn(_) { First })!', 'bracket(fn { () }, fn(_) { Second }, fn(_) { bracket(fn { Log.Ev("acq") }, fn(_) { Second }, fn(_) { First })! })!'),
        ("error First\n", "error First(why: String)\n"), (RELEASE_FAILURE, RELEASE_FAILURE.replace("First", "FirstOfAll")), (RELEASE_FAILURE, RELEASE_FAILURE.replace("Second", "Secondary")), ("fn main() requires Log {", 'fn main() requires Log {\n    "First"\n}\n\nfn other() requires Log {'),
    ],
    "cleanup/file-open": [
        ("        body() given to_file(file)\n", ""), ("        body() given to_file(file)\n", "        body() given to_file(file)\n        body() given to_file(file)\n"), ('Logger.Info("two")', 'Logger.Info("two")\n        Logger.Info("three")'),
        ("    file_logger(\"dashboard.log\"", '    file_logger("dashboard.log", fn { Logger.Info("zero") })\n    file_logger("dashboard.log"'), ("Info(message) => file.Write(message)", "Info(message) => ()"),
        ("Info(message) => file.Write(message)", "Info(message) => {\n        file.Write(message)\n        file.Write(message)\n    }"), ('Logger.Info("two")', 'let x = 1 / 0\n        Logger.Info("two")'),
        ("})!\n}\n\nfn main", "})\n    ()\n}\n\nfn main"), ("fn file_logger(path: String, body) {\n    File.open(path,", 'fn file_logger(path: String, body) {\n    File.open("other.log",'), ("fn main() {\n", 'fn main() {\n    file_logger("other.log", fn { () })\n'),
        ("    File.open(path, fn(file) {", '    File.open("./" + path, fn(file) {'), ('fn main() {\n    file_logger("dashboard.log", fn {\n        Logger.Info("one")\n        Logger.Info("two")\n    })\n}', "fn main() {\n    Ok(1)\n}"),
        ('Logger.Info("two")\n    })\n', 'Logger.Info("two")\n    })\n    7\n'), ("        body() given to_file(file)\n    })!", '        body() given to_file(file)\n        file.ReadAll()\n    })!\n    ()'),
    ],
    "control/recursion-limit": [
        ("n == 0 ? { 0 } ?? { 1 + deep(n - 1) }", "0"), ("1 + deep(n - 1)", "1 / 0 + deep(n - 1)"), ('fn(_) { Log.Ev("rel") }', "fn(_) { () }"), ('fn(_) { Log.Ev("rel") }', 'fn(_) { Log.Ev("rel")\n Log.Ev("rel") }'),
        ('fn { Log.Ev("acq") }', "fn { () }"), ("fn main() {\n    deep(1000000000)", "fn main() {\n    deep(100)"), ("fn main() {\n    deep(1000000000)", "fn main() {\n    1 / 0"), ("fn(_) { deep(1000000000) }", "fn(_) { deep(100) }"), ("fn(_) { deep(1000000000) }", "fn(_) { 1 / 0 }"),
        ("fn(_) { deep(1000000000) }", 'fn(_) { Log.Ev("use")\n deep(1000000000) }'), ('fn(_) { Log.Ev("rel") }', "fn(_) { deep(1000000000)\n () }"), ("fn main() {\n    deep(1000000000)", "fn main() {\n    deep(20000)"),
    ],
    "concurrency/fail-fast": [
        ("fn { Boom }", "fn { 1 }"), ("fn { Boom }", "fn { 1 == 1 ? { 1 } ?? { Boom } }"), ("fn { Boom }", 'fn { Log.Ev("a")\n Boom }'), ('fn { Log.Ev("b") }', "fn { () }"), ('fn { Log.Ev("b") }', 'fn { bracket(fn { () }, fn(_) { Log.Ev("rel") }, fn(_) { Log.Ev("b") }) }'),
        ("(a.Join!, b.Join)\n    })!", "(a.Join!, b.Join)\n    })\n    ()"), ("(a.Join!, b.Join)", "(a.Join, b.Join)"), ("(a.Join!, b.Join)", "(b.Join, a.Join!)"), ("        let a = Task", '        let c = Task.Fork(fn { Log.Ev("c") })\n        let a = Task'),
        ("(a.Join!, b.Join)\n    })!", '(a.Join!, b.Join)\n    })\n    Log.Ev("b")\n    Err(Boom)'), ("(a.Join!, b.Join)\n    })!", "(a.Join!, b.Join)\n    })\n    Err((Boom, 1))"), ("(a.Join!, b.Join)\n    })!", "(a.Join!, b.Join)\n    })\n    Ok(Err(Boom))"), (FAIL_FAST, FAIL_FAST.replace("Boom", "Boomerang")),
    ],
    "concurrency/scheduling-order": [
        ('fn { Log.Ev("a") }', 'fn { Log.Ev("b") }'), ('fn { Log.Ev("a") }', "fn { () }"), ('fn { Log.Ev("b") }', 'fn { Log.Ev("b")\n Log.Ev("c") }'), ("(a.Join, b.Join)", "(a.Join, 1)"), ("(a.Join, b.Join)", "(b.Join, a.Join)"), ("(a.Join, b.Join)", "a.Join"),
        ("(a.Join, b.Join)", "(a.Join, b.Join, ())"), ("    })!", '    })!\n    Log.Ev("end")'), ("    Task.scope(fn {", '    Log.Ev("start")\n    Task.scope(fn {'), ('fn { Log.Ev("a") }', 'fn { Task.scope(fn { Task.Fork(fn { Log.Ev("a") }).Join })! }'),
        ("        (a.Join, b.Join)", '        let c = Task.Fork(fn { Log.Ev("c") })\n        (a.Join, b.Join)'), ("    })!", "    })"), ('let b = Task.Fork(fn { Log.Ev("b") })', 'a.Join\n        let b = Task.Fork(fn { Log.Ev("b") })'),
    ],
    "concurrency/selective-waiting": [
        ("[message, timeout]", "[timeout, message]"), ("[message, timeout]", "[message]"), ("[message, timeout]", "[message, timeout, timeout]"), ("[message, timeout]", "[message, message]"), ("[message, timeout]", "[]"), ("fn(unit) { TimedOut }", 'fn(unit) { Received("late") }'),
        ("Map(incoming, Received)", 'Map(incoming, fn(s) { Received(s + "!") })'), ("Map(incoming, Received)", "Map(incoming, fn(s) { TimedOut })"), ("seconds(5)", "seconds(6)"), ('Receive("inbox")', 'Receive("outbox")'),
        ('    Effect.perform(next(Effect<Wait>.Receive("inbox")))', '    let first = Effect.perform(next(Effect<Wait>.Receive("inbox")))\n    Effect.perform(next(Effect<Wait>.Receive("inbox")))'), ('    Effect.perform(next(Effect<Wait>.Receive("inbox")))', '    [Effect.perform(next(Effect<Wait>.Receive("inbox")))]'),
        ("Received(String)", "ReceivedOne(String)"), (SELECTIVE, SELECTIVE.replace("Received", "ReceivedOne")), ('    Effect.perform(next(Effect<Wait>.Receive("inbox")))', '    Wait.Sleep(seconds(1))\n    Effect.perform(next(Effect<Wait>.Receive("inbox")))'),
    ],
    "durability/collection-independence": [
        ("items += 1", "items += 2"), ("mut items = 0", "mut items = 1"), ('["a", "b", "c"]', '["a", "c", "b"]'), ('["a", "b", "c"]', '["a", "b"]'), ('["a", "b", "c"]', '["a", "b", "c", "d"]'), ('["a", "b", "c"]', "[]"), ("Log.Ev(label)", "()"),
        ("Log.Ev(label)", "Log.Ev(label)\n        Log.Ev(label)"), ("    items\n", "    items == 3\n"), ("    items\n", "    (items, 3)\n"), ('["a", "b", "c"]', '["a", "b", "c"].map(fn(x) { x + x })'), ("    items\n", "    items / 0\n"), ("Log.Ev(label)", "Log.Ev([label, label][0])"),
        ("        items += 1", "        items += 1\n        items == 2 ? { Log.Ev(\"two\") } ?? { () }"),
    ],
    "durability/replay": [
        ("let text = Model.Draft(topic)!", 'let text = "draft about cats"'), ("let text = Model.Draft(topic)!", "let first = Model.Draft(topic)!\n    let text = Model.Draft(topic)!"), ("let text = Model.Draft(topic)!", "let text = topic"), ("Approval.Wait(text) ?", "Approval.Wait(topic) ?"),
        ("Approval.Wait(text) ?", "true ?"), ("Approval.Wait(text) ?", "Approval.Wait(text) && Approval.Wait(text) ?"), ("Some(url)", "Some(text)"), ("Some(url)", "None"), ("let url = Reports.Publish(text)!", "let url = text"), ("let url = Reports.Publish(text)!", "let url = Reports.Publish(topic)!"),
        ("let url = Reports.Publish(text)!", "let first = Reports.Publish(text)!\n        let url = Reports.Publish(text)!"), ("let text = Model.Draft(topic)!", "let text = Model.Draft(topic) ?? { \"none\" }"), ("Approval.Wait(text) ?", "Approval.Wait(\"fixed\") ?"),
        ("Approval.Wait(text) ?", "!Approval.Wait(text) ?"), ("let text = Model.Draft(topic)!", "let text = Model.Draft(topic + topic)!"),
    ],
    "ownership/state-counter-aliases": [
        ("let alias = a", "let alias = b"), ("count += 1", "count += 2"), ("mut count = 0", "mut count = 1"), ("(a.Next, alias.Next, b.Next)", "(a.Next, b.Next, alias.Next)"), ("(a.Next, alias.Next, b.Next)", "(a.Next, alias.Next)"), ("(a.Next, alias.Next, b.Next)", "(1, 2, 1)"),
        ("(a.Next, alias.Next, b.Next)", "[a.Next, alias.Next, b.Next]"), ("        count\n", "        count - 1\n"), ("        count += 1\n        count\n", "        count\n"), ("(a.Next, alias.Next, b.Next)", "(a.Next, alias.Next, b.Next / 0)"),
        ("fn main() requires {} {", "effect Log =\n    | Ev(label: String) -> Unit\n\nfn main() requires Log {\n    Log.Ev(\"x\")"), ("effect Counter = Next -> Int", "effect Counter = Next -> Int\neffect Heap = Get -> Int"),
    ],
}

# How Blood words what the Rust scenario does not check, by program and scenario.
STRICTER = [
    (r"cleanup/release-failure#", r"^(primary outcome|secondary causes) ", "a value that only contains First or Second"),
    (r"concurrency/fail-fast#", r"^(returned|the run gave) ", "a value that only contains Err and Boom"),
    (r"concurrency/selective-waiting#", r"^(returned|the run gave) ", "a value that only contains Received or TimedOut"),
    (r"concurrency/selective-waiting#ready-together", r"^outstanding ", "two requests that are not the receive and the timer"),
    (r"cleanup/file-open#", r"main ended ", "a value that only contains the expected name"),
]


# What is broken, the file, and the text there that becomes another.
FAULTS = [
    ("recovery appends a record", "journal/run.blood", "    r.launch(mut h, p.begin(r.header.entry, r.header.args, bound)?)?\n    r\n",
     "    r.launch(mut h, p.begin(r.header.entry, r.header.args, bound)?)?\n    if !read_only { r.append(encoded(Record.Terminal(.Cancelled))?)? }\n    r\n"),
    ("a recovered operation is not marked", "journal/run.blood", "b == h.bytes[n] { return true }", "b == h.bytes[n] { return false }"),
    ("recovery forgets dispatches", "journal/run.blood", "                r.pending[i].op.delivery = .MaybeDelivered(attempt)\n            }", "            }"),
    ("replay takes any request for the recorded one", "journal/run.blood", "if bytes is .Ok(b) && b == h.bytes[n] { return true }", "if bytes is .Ok(_) { return true }"),
    ("another source is accepted", "journal/run.blood", '    check_pin("program source", header.program.source.show(), p.version.source.show())?\n', ""),
    ("operation numbers do not advance", "journal/run.blood", "r.seqs.insert(path.clone(), seq + 1)", "r.seqs.insert(path.clone(), seq)"),
    ("a stale answer is taken for no news", "journal/run.blood", "pub fn DurableRun.answer(mut r: DurableRun, c: Correlation, value: embed.HostValue) -> Status needs { Store } fails { JournalError } {\n", "pub fn DurableRun.answer(mut r: DurableRun, c: Correlation, value: embed.HostValue) -> Status needs { Store } fails { JournalError } {\n    if r.find(c.op).is_none() { return r.status() }\n"),
    ("the cancel is not journaled", "journal/run.blood", "    r.commit(Record.Cancelled { op: c.op.clone() })?\n", ""),
    ("the withdrawal is not journaled", "journal/run.blood", "if !r.settle(mut h, Record.Withdrawn { op: op.correlation.op.clone() })? { r.withdrawn.push(move op) }", "r.withdrawn.push(move op)"),
    ("verification does not execute the run", "journal/run.blood", "pub fn DurableRun.verify(p: DurableProgram, bindings: Vec<Binding>) -> DurableRun needs { Store } fails { JournalError } { DurableRun.open(p, bindings, true)? }", "pub fn DurableRun.verify(p: DurableProgram, bindings: Vec<Binding>) -> DurableRun needs { Store } fails { JournalError } { let r = DurableRun.open(p, bindings, true)?\n    r.status = .Finished(.Cancelled)\n    r }"),
    ("a journaled run ignores its limits", "journal/run.blood", "[b.effect.clone() for b in bindings], p.limits)", "[b.effect.clone() for b in bindings], embed.Limits { max_frames: 0, max_scopes: 0, max_list_items: 0 })"),
    ("a journaled request has no arguments", "journal/run.blood", "args: move q.args, binding", "args: [], binding"),
    ("an error loses its family in the journal", "journal/codec.blood", "else if family == 'E' { f.family = .Error }", "else if family == 'E' { f.family = .Option }"),
    ("a used token is taken again", "embed/execution.blood", "answer: HostValue) fails { CallError } {\n    let i = x.find(token)?\n    let v = x.check_answer", "answer: HostValue) fails { CallError } {\n    if token.index < x.issued && x.pending.find_index({ w => w.index == token.index }).is_none() { return }\n    let i = x.find(token)?\n    let v = x.check_answer"),
    ("only the oldest request can be answered", "embed/execution.blood", "answer: HostValue) fails { CallError } {\n    let i = x.find(token)?\n", "answer: HostValue) fails { CallError } {\n    let i = x.find(token)?\n    if i > 0 { fail host(\"not the oldest\") }\n"),
    ("the first answer of a batch wins", "embed/execution.blood", "if e is .Some(o) && o.0 == d.0 && o.1 < d.1 { wins = false }", "if e is .Some(o) && o.0 == d.0 && o.1 > d.1 { wins = false }"),
    ("a cancel does not wait for a release", "embed/execution.blood", "{ return .Deferred }", "{ x.finish()\n        return .Unwinding }"),
    ("secondary causes are lost", "embed/execution.blood", "    x.causes = [value_of(x.machine, w) for w in x.machine.causes]\n", ""),
    ("any capability is granted", "embed/program.blood", "if !p.grantable.contains(c) { fail", "if c == \"\" { fail"),
    ("a run ignores its frame limit", "embed/program.blood", "if limits.max_frames != default {", "if false {"),
    ("requests are listed newest first", "embed/execution.blood", "pub fn Execution.outstanding(x: Execution) -> Vec<Outstanding> { [x.show(w) for w in x.pending] }", "pub fn Execution.outstanding(x: Execution) -> Vec<Outstanding> { let all = [x.show(w) for w in x.pending]\n    all.reverse()\n    all }"),
    ("a normal exit releases nothing", "runtime/builtins.blood", "        F_BRACKET => leave_bracket(mut m, NX_VALUE, v, 0, 0)?\n", "        F_BRACKET => pop(mut m)\n"),
    ("a limit releases nothing", "runtime/machine.blood", 'd.code == "internal" { return false }', '(d.code == "internal" || d.code == "frame-limit") { return false }'),
    ("a collection resets variables", "runtime/heap.blood", "        m.to_hp = to + n\n", "        m.to_hp = to + n\n        if h & 255 == O_CELL && (h >> 40) & 1 == 1 { m.to[to + 1] = 0 }\n"),
    ("collection cannot be forced", "runtime/heap.blood", "-> bool { m.hp > m.gc_at ||", "-> bool { m.hp > 131072 && m.hp > m.gc_at ||"),
    ("a file is never closed", "syntax/library.blood", 'call(file_op("Close", at), one_expr(var("#file", at)), at, open)', "node(.Unit, at)"),
    ("a file closes twice", "syntax/library.blood", "    Write(text) => File.Write(handle, text)", "    Write(text) => {\n        File.Write(handle, text)\n        File.Close(handle)\n    }"),
    ("a failed open is a value", "runtime/builtins.blood", "            if c == C_ERR { return }\n", ""),
    ("the host opens files outside the grant", "conformance/files.blood", "{ fail denied }", "{ }"),
    ("the host makes missing files", "conformance/files.blood", "    std.sys.Fs.open(full, .ReadWrite)?", "    std.sys.Fs.open(full, .ReadWriteCreate)?"),
    ("the host loses writes", "conformance/files.blood", "append_text(f.files.view_linear()[i], text)", 'append_text(f.files.view_linear()[i], "")'),
    ("the journal does not force collection", "journal/run.blood", "{ p.program.collect_always(); p }", "{ p }"),
]
# No check can see these: embed does not count collections (differences/conformance-durable.md).
UNSEEN = {"the journal does not force collection"}


def plant_faults(names):
    """Whether every fault makes a scenario fail, and every scenario is failed by a fault."""
    shipped = [(str(p.relative_to(PENDING))[:-6], str(p), str(PENDING)) for p in sorted(PENDING.rglob("*.telos"))]
    failing, everything, bad = Counter(), set(), []
    with tempfile.TemporaryDirectory(prefix="telos-faults-") as d:
        copy = Path(d) / "blood"
        shutil.copytree(HERE, copy, ignore=shutil.ignore_patterns("out", ".blood", "tools"))
        for name, file, old, new in FAULTS:
            if names and not any(n in name for n in names):
                continue
            at, text = copy / file, (HERE / file).read_text()
            if old not in text:
                sys.exit(f"{name}: {file} lacks {old!r}")
            at.write_text(text.replace(old, new))
            tool = Path(d) / "tool"
            tool.unlink(missing_ok=True)
            r = subprocess.run(["blood", "build", "telos.conformance_durable.main", "--dev", "-o", tool], cwd=copy, capture_output=True, text=True)
            at.write_text(text)
            if not tool.exists():
                sys.exit(f"{name}: does not build\n{r.stdout[-2000:]}{r.stderr[-2000:]}")
            hit = []
            for job in shipped:
                for key, state, detail in run(str(tool), [job])[job[1]]:
                    if state != "crash":
                        everything.add(key)
                    if state != "pass":
                        key = f"{job[0]} (trap)" if state == "crash" else key
                        hit.append(f"  {key}: {detail[:150]}")
                        failing[key] += 1
            print(f"{name}: {len(hit)} failed" + "".join("\n" + h for h in hit), flush=True)
            if (name in UNSEEN) != (not hit):
                bad.append(name)
    print(f"{len(FAULTS)} faults; no fault fails: {', '.join(sorted(everything - set(failing))) or 'none'}; unexpected: {', '.join(bad) or 'none'}")
    return not bad and (names or everything <= set(failing))


def edited(rng, program, text, count):
    """`count` systematic edits, spread over the kinds, and every hand-written one."""
    lines = text.split("\n")
    code = [i for i, l in enumerate(lines) if l.strip() and not l.lstrip().startswith("//")]
    start = len("\n".join(lines[:code[0]]))
    out = []
    for old, new in EDITS[program]:
        at = text.find(old, start)
        if at < 0:
            sys.exit(f"{program} lacks {old!r}")
        out.append(text[:at] + new + text[at + len(old):])
    kinds = [[], [], [], []]
    for i in code:
        for new in ([], [lines[i], lines[i]]):
            kinds[0].append("\n".join(lines[:i] + new + lines[i + 1:]))
        if i + 1 in code:
            kinds[0].append("\n".join(lines[:i] + [lines[i + 1], lines[i]] + lines[i + 2:]))
    body = [m.span() for m in re.finditer(r"[^\n]*\n?", text) if m.group().strip() and not m.group().lstrip().startswith("//")]
    tokens = [(m.start() + a, m.end() + a) for a, b in body for m in re.finditer(r'"[^"]*"|\d+|\w+|[-+!=]+', text[a:b])]
    words = [text[a:b] for a, b in tokens]
    for (a, b), w in zip(tokens, words):
        if w[0] == '"':
            for new in sorted({x for x in words if x[0] == '"' and x != w} | {'"zz"', '""'}):
                kinds[1].append(text[:a] + new + text[b:])
        elif w.isdigit():
            for new in ("0", "1", str(int(w) + 1), "7"):
                kinds[2].append(text[:a] + new + text[b:])
        else:
            kinds[3].append(text[:a] + rng.choice([x for x in words if x[0] != '"' and x != w]) + text[b:])
            kinds[3].append(text[:a] + text[b:])
    for k in kinds:
        k = sorted(set(k))
        rng.shuffle(k)
        out += k[:count // 4]
    return [x for x in dict.fromkeys(out) if x != text]


def run(tool, lines):
    """What `tool` prints, by source: [(scenario, state, detail)]. A source it does not finish is alone in its retry."""
    with tempfile.NamedTemporaryFile("w", suffix=".list") as f:
        f.write("".join("\t".join(l) + "\n" for l in lines))
        f.flush()
        try:
            r = subprocess.run([tool, f.name], capture_output=True, text=True, timeout=120)
            broken = r.returncode != 0
            shown = r.stdout
        except subprocess.TimeoutExpired:
            broken = True
    if broken and len(lines) > 1:
        half = len(lines) // 2
        return {**run(tool, lines[:half]), **run(tool, lines[half:])}
    if broken:
        return {lines[0][1]: [("-", "crash", "ended early")]}
    out = {}
    for l in shown.splitlines():
        if l.startswith("= "):
            here = out.setdefault(l[2:], [])
        else:
            program, scenario, state, detail = l.split("\t")
            here.append((f"{program}#{scenario}", state, detail))
    return out


def unwrap(text, name):
    """`text` with every `name(x)` as `x`."""
    while (at := text.find(name + "(")) >= 0:
        depth, end = 0, at + len(name)
        while True:
            depth += {"(": 1, ")": -1}.get(text[end], 0)
            if depth == 0:
                break
            end += 1
        text = text[:at] + text[at + len(name) + 1:end] + text[end + 1:]
    return text


def evidence(text):
    """The detail of a pass, with Rust's debug forms as Telos text, and folder names and collector counts gone."""
    text = text.replace('\\\\"', '"').replace('["Variant', "[Variant").replace('}"]', "}]")
    while (new := re.sub(r'Variant \{ family: \w+(?:\("\w+"\))?, tag: "(\w+)", fields: \[([^\[\]]*)\] \}', lambda m: f"{m[1]}({m[2]})" if m[2] else m[1], text)) != text:
        text = new
    text = unwrap(re.sub(r"\bUnit\b(?!\))|(?<=\()Unit(?=\))", "()", text), "String")
    text = unwrap(text, "Done").replace("done ", "")
    text = re.sub(r'Failed \{ kind: "(\w+)", code: "([\w-]+)", message: "([^"]*)" \}', r"failed (\1 \2): \3", text)
    text = re.sub(r'(?<=[ "])/[^ "]*(?=/dashboard\.log)', "DIR", text)
    if m := re.fullmatch(r"a, b, c then 3 with 0 and (\d+) collections in memory, .* and across a lost .*worker recovered by a forced-collecting one", text):
        return "collected" if int(m[1]) > 3 else text
    return re.sub(r"^\(1, 2, 1\) with \d+ collections", "(1, 2, 1) with collections", text)


def main():
    a = argparse.ArgumentParser()
    a.add_argument("--blood", default=HERE / "out/conformance-durable")
    a.add_argument("--reference", default=TARGET / "release/durable")
    a.add_argument("--per-program", type=int, default=120, help="systematic edits of each program")
    a.add_argument("--seed", type=int, default=1)
    a.add_argument("-v", action="store_true", help="show the recognised differences")
    a.add_argument("--faults", nargs="*", metavar="TEXT", help="plant the faults, or those whose name holds TEXT")
    o = a.parse_args()
    if o.faults is not None:
        sys.exit(not plant_faults(o.faults))
    rng = random.Random(o.seed)
    temporary = Path(tempfile.gettempdir())
    leftovers = lambda: {p.name for p in temporary.iterdir() if "telos-file-open" in p.name}
    before = leftovers()
    bad, known, fails, shipped, useful, loaded, scenarios = [], Counter(), Counter(), 0, 0, 0, 0
    with tempfile.TemporaryDirectory(prefix="telos-parity-") as d:
        jobs, names = [], {}
        for program in sorted(EDITS):
            text = (PENDING / f"{program}.telos").read_text()
            for i, source in enumerate([text] + edited(rng, program, text, o.per_program)):
                at = Path(d) / f"{program.replace('/', '-')}-{i}.telos"
                at.write_text(source)
                jobs.append((program, str(at), str(PENDING)))
                names[str(at)] = (program, i)
        if {j[0] for j in jobs} != {str(p.relative_to(PENDING))[:-6] for p in PENDING.rglob("*.telos")}:
            sys.exit("the edits do not cover the pending programs")
        chunks = [jobs[i:i + 40] for i in range(0, len(jobs), 40)]
        with ThreadPoolExecutor(2) as pool:
            sides = [{k: v for r in pool.map(lambda c: run(t, c), chunks) for k, v in r.items()} for t in (o.reference, o.blood)]
        for source, (program, i) in names.items():
            rust, blood = sides[0].get(source, []), sides[1].get(source, [])
            text = Path(source).read_text()
            loads = any(not x[2].startswith("load: ") for x in rust)
            loaded += loads and i > 0
            useful += i > 0 and any(x[1] == "fail" and not x[2].startswith("load: ") for x in rust)
            scenarios += len(rust)
            if [x[0] for x in rust] != [x[0] for x in blood]:
                bad.append((source, text, rust, blood))
                continue
            for r, b in zip(rust, blood):
                if i == 0:
                    shipped += r[1] == b[1] == "pass"
                if r[1] == b[1] == "fail" and not r[2].startswith("load: ") and not b[2].startswith("load: "):
                    fails[r[0]] += 1
                if r[1] == b[1] and (r[1] != "pass" or evidence(r[2]) == evidence(b[2])):
                    continue
                why = [w for key, said, w in STRICTER if r[1] == "pass" and b[1] == "fail" and re.match(key, r[0]) and re.search(said, b[2])]
                if why and i > 0:
                    known[why[0]] += 1
                    if o.v:
                        print(f"-- {r[0]}, {why[0]}\n   rust:  {r[2]}\n   blood: {b[2]}")
                else:
                    bad.append((source, text, r, b))
        everything = sorted({x[0] for v in sides[0].values() for x in v if x[0] != "-"})
    for source, text, r, b in bad[:8]:
        print(f"== {Path(source).name}\n{text}\n   rust:  {r}\n   blood: {b}")
    print(f"{len(names)} programs, {scenarios} scenario runs; {shipped} of {len(everything)} scenarios of the shipped programs pass on both sides with the same evidence")
    print(f"{loaded} edited programs load; {useful} of them fail some scenario in Rust")
    for w, n in known.items():
        print(f"known: {n} times {w}")
    print("fail in both, by scenario: " + ", ".join(f"{s} {fails[s]}" for s in everything))
    unmoved = [s for s in everything if not fails[s]]
    if unmoved:
        print("no edit fails: " + ", ".join(unmoved))
    left = leftovers() - before
    print(f"{len(left)} temporary folders left; {len(bad)} differences")
    sys.exit(bool(bad or left or unmoved or shipped != len(everything)))


if __name__ == "__main__":
    main()
