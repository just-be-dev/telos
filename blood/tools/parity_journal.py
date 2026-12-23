#!/usr/bin/env -S python3 -I
"""Compare the durable runs of blood/journal with telos-journal, byte for byte.

    (cd tools/reference/journal-ref && cargo build --release --offline --bin drive)
    blood build telos.journal_drive.main -o out/journal-drive
    python3 -I tools/parity_journal.py [--runs N] [--seed S] [--generated N] [--prefixes N] [--mutants N] [FILE...]

Both binaries take the same commands (blood/journal/drive.blood). For every entry of the default
programs, of N programs made by tools/runtime/gen-tasks.py and of FILE..., a seeded host (once if the
entry needs no effects):

- starts a run and settles its pending operations at random: answers typed by the operation's declared
  type, batches, dispatches, cancellations, stale, foreign, ill-typed and undurable answers, lost
  workers and failing appends. Every reply is compared: status, pending operations, withdrawals, error
  texts, and the bytes of every record.
- recovers, continues and verifies the journal at each of its prefixes (at most --prefixes of them): the
  journals are equal, so each side continues what the other wrote.
- recovers and verifies --mutants damaged histories: records dropped, swapped, repeated, taken from
  another run, moved behind the end, or edited. Verdict, record number and text must agree.

With --workers N it instead runs each entry N times over one journal file. A worker of either
implementation, chosen at random, does a few steps and is killed, sometimes in the middle of one; at
every handover both recover a copy of the file and must stand at the same place, and both verify the
file at the end.

A difference counts as known only if it is one of `EXCEPTIONS`, which names each and checks it.
"""
import argparse, collections, json, os, random, re, select, subprocess, sys, tempfile, time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
PROGRAMS = ["crates/telos-journal/examples", "conformance/extensions/pending", "conformance/extensions/cases", "examples"]
EXCEPTIONS = {
    # Fixed in Blood (blood/differences/journal-run.md).
    "dispatch attempt out of order": "history",
    "request arguments differ from their digest": "history",
    "a finished journal holds a record it cannot": "history",
    "several ungranted requests in one step": "live",
    "a run that ended lists pending operations": "live",
    "a function where history has a value": "history",
    # Not ported to the checker and the runtime in Blood.
    "fixed-width integers": "load",
    # The runtime copies the whole stack after each step then (blood/NOTES-runtime.md).
    "deep recursion while always collecting": "live",
    # Limits of blood/embed.
    "a request issued and withdrawn within one step": "live",
    "withdrawals of one step in another order": "live",
}


class Side:
    """One of the two binaries."""

    def __init__(self, path, *args):
        self.command, self.p = [path, *args], None

    def start(self):
        self.p = subprocess.Popen(self.command, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE, cwd=ROOT)
        self.buffer = b""

    def send(self, command):
        if self.p is None or self.p.poll() is not None:
            self.start()
        try:
            self.p.stdin.write(command.encode() + b"\n")
            self.p.stdin.flush()
        except BrokenPipeError:
            pass

    def receive(self, timeout=10):
        while not (self.buffer.endswith(b"\n.\n")):
            if not select.select([self.p.stdout], [], [], timeout)[0]:
                self.p.kill()
                self.p.wait()
                return ["timeout"]
            data = os.read(self.p.stdout.fileno(), 1 << 20)
            if not data:
                self.p.wait()
                return ["crash " + self.p.stderr.read().decode(errors="replace")[-300:]]
            self.buffer += data
        out, self.buffer = self.buffer[:-3].decode(), b""
        return out.split("\n")


def same_text(line, debug=False):
    """An outcome in a report is Rust's debug form, and Blood's own text. So is, with `debug`, the
    value of an answer no program could show."""
    line = re.sub(r"terminal outcome .*?(?=, re-execution produced|; nothing was dispatched)", "terminal outcome", line)
    return re.sub(r"(history has answer to \S+): .*(?=, re-execution produced)", r"\1", line) if debug else line


DEBUG = re.compile(r"history has answer to \S+: .*(Variant|Range) \{ |history has answer to \S+: (List|Tuple|Record|Opaque|Float|Int|String)\(")


UNBOUND = re.compile(r"error not-durable \w+ has no durable binding")


class Known(Exception):
    pass


class Endless(Exception):
    """Neither side answered in time: the program was asked to do too much."""


class Different(Exception):
    pass


class Pair:
    def __init__(self, blood, rust):
        self.blood, self.rust, self.log, self.commands = Side(blood), Side(rust), [], 0

    def both(self, command):
        self.log.append(command)
        self.commands += 1
        self.blood.send(command)
        self.rust.send(command)
        return self.blood.receive(), self.rust.receive()

    def ask(self, command, live=True):
        """The common reply; a difference raises `Known` or `Different`."""
        a, b = self.both(command)
        if a == b == ["timeout"]:
            raise Endless
        if a == ["timeout"] and "collect" in self.log:
            raise Known("deep recursion while always collecting")
        debug = bool(DEBUG.search(b[0]))
        if a == b or [same_text(x, debug) for x in a] == [same_text(x, debug) for x in b]:
            return Reply(b)
        if a[0] == "ok" and UNBOUND.fullmatch(b[0]) and self.ends_unhandled(Reply(a)):
            raise Known("several ungranted requests in one step")
        name = explain(a, b, live) or not live and explain(a, b, True)
        if name:
            raise Known(name)
        raise Different(self.log[:], a, b)


    def ends_unhandled(self, reply):
        """Whether Blood's run fails for want of a grant, once its open scopes are released."""
        for _ in range(50):
            if not reply.pending:
                break
            self.blood.send(f"answer {reply.pending[0].id} 55")
            reply = Reply(self.blood.receive())
            if reply.result.startswith("error refused"):
                self.blood.send(f"answer {reply.pending[0].id} {b'I1;'.hex()}")
                reply = Reply(self.blood.receive())
        return any(x.startswith("failed host host-call Unhandled operation ") for x in reply.lines)


class Reply:
    def __init__(self, lines):
        self.result = lines[0]
        self.lines = lines
        self.pending = [Op(x[8:]) for x in lines if x.startswith("pending ")]
        self.withdrawn = [Op(x[10:]) for x in lines if x.startswith("withdrawn ")]
        self.records = [x[2:] for x in lines if x.startswith("+ ")]


class Op:
    def __init__(self, text):
        head = text.split(" ")
        self.id, self.effect, self.op = head[:3]


def explain(blood, rust, live):
    """The name in `EXCEPTIONS` of a difference, or None."""
    records = lambda lines: [bytes.fromhex(x[2:]) for x in lines if x.startswith("+ ")]
    if live:
        ours, theirs = records(blood), records(rust)
        gone = {r[1:] for r in theirs if r[:1] == b"W"}
        brief = [r for r in theirs if r[:1] == b"R" and any(r[1:].startswith(g) for g in gone)]
        if brief and not any(r in ours for r in brief):
            return "a request issued and withdrawn within one step"
        if any(x.startswith(("done", "cancelled", "failed")) for x in rust) and blood == [x for x in rust if not x.startswith("pending ")]:
            return "a run that ended lists pending operations"
        withdrawals = lambda rs: sorted(r for r in rs if r[:1] == b"W")
        rest = lambda rs: [r for r in rs if r[:1] != b"W"]
        if len(withdrawals(ours)) > 1 and withdrawals(ours) == withdrawals(theirs) and rest(ours) == rest(theirs):
            return "withdrawals of one step in another order"
        return None
    a, b = blood[0], rust[0]
    if not a.startswith("error divergence "):
        return None
    if re.search(r"re-execution produced dispatch \d+ of ", a) and re.search(r"history has dispatch \d+ of ", a):
        return "dispatch attempt out of order"
    part = re.compile(r"(error divergence replay diverged at record \d+: history has .*, re-execution produced withdrawal of )\S+; nothing was dispatched")
    if (x := part.fullmatch(a)) and (y := part.fullmatch(b)) and x[1] == y[1]:
        return "withdrawals of one step in another order"
    if b.startswith("error not-durable ") and "history has terminal outcome " in a:
        return "a function where history has a value"
    if " with other arguments; nothing" in a and "history has request " in a:
        return "request arguments differ from their digest"
    if b == "ok" and re.search(r"re-execution produced (a record of run \S+|the end of the run); nothing", a):
        return "a finished journal holds a record it cannot"
    return None


# --- values -------------------------------------------------------------------------------------------------


def nat(n):
    return b"%d;" % n


def text(s):
    s = s.encode()
    return nat(len(s)) + s


def variant(family, tag, fields):
    return b"V" + family + text(tag) + nat(len(fields)) + b"".join(fields)


class Unwritable(Exception):
    pass


class Values:
    """Random values of the types in a host contract, in the journal's codec."""

    def __init__(self, contract):
        self.types, self.errors = contract["types"], contract["errors"]

    def error(self, r, name, depth):
        fields = self.errors.get(name, {}).get("fields", [])
        return variant(b"E", name, [self.of(r, f["type"], depth + 1) for f in fields])

    def of(self, r, t, depth=0):
        if depth > 12:
            raise Unwritable("a type without a small value")
        k, sub = t["kind"], lambda u: self.of(r, u, depth + 1)
        many = lambda: 0 if depth > 4 else r.randint(0, 3)
        if k == "unit":
            return b"U"
        if k == "bool":
            return r.choice([b"T", b"T", b"F"])
        if k in ("int", "fixed_int", "var"):
            return b"I%d;" % (10**25 if k != "fixed_int" and r.random() < 0.02 else r.choice([0, 1, 1, 2, 2, 3, 7, 30] + ([] if k == "fixed_int" else [-1])))
        if k == "float":
            return b"D" + r.choice([b"3ff8000000000000", b"8000000000000000", b"0000000000000000"]) + b";"
        if k == "string":
            return b"S" + text(r.choice(["", "a", "hi", "draft", "é😀\n", "x" * 30]))
        if k == "range":
            return b"G%d;%d;" % (1, r.randint(1, 4))
        if k == "list":
            items = [sub(t["item"]) for _ in range(many())]
            return b"L" + nat(len(items)) + b"".join(items)
        if k == "tuple":
            return b"P" + nat(len(t["items"])) + b"".join(sub(u) for u in t["items"]) if len(t["items"]) > 1 else b"U"
        if k == "option":
            return variant(b"O", "None", []) if depth > 6 or r.random() < 0.3 else variant(b"O", "Some", [sub(t["item"])])
        if k == "result":
            if t["errors"] and r.random() < 0.25:
                return variant(b"R", "Err", [self.error(r, r.choice(t["errors"]), depth)])
            return variant(b"R", "Ok", [sub(t["ok"])])
        if k == "record":
            fields = sorted(t["fields"], key=lambda f: f["name"].encode())
            return b"C" + nat(len(fields)) + b"".join(text(f["name"]) + sub(f["type"]) for f in fields)
        if k == "named":
            d = self.types.get(t["ref"])
            if d and d["kind"] == "alias":
                return sub(d["target"])
            if d and d["kind"] == "union" and d["alternatives"]:
                alternatives = d["alternatives"]
                if depth > 5:
                    alternatives = [min(alternatives, key=lambda a: len(a["fields"]))]
                a = r.choice(alternatives)
                return variant(b"N" + text(a["owner"]), a["name"], [sub(f["type"]) for f in a["fields"]])
            if t["ref"] in self.errors:
                return self.error(r, t["ref"], depth)
        raise Unwritable(k)


ODD = [b"U", b"I1;", b"S1;s", b"T", variant(b"R", "Ok", [b"U"]), variant(b"R", "Ok", [b"I2;"]), b"L1;I1;", b"D7ff8000000000000;",
       variant(b"E", "Nowhere", []), variant(b"R", "Err", [b"I1;"]), b"C1;1;xU", b"P2;I1;U", b"G1;3;"]


# --- a host ---------------------------------------------------------------------------------------------------


class Program:
    def __init__(self, path, contract):
        self.path, self.values = path, Values(contract)
        self.answers = {(e["name"], o["name"]): o["answer"] for e in contract["effects"].values() for o in e.get("operations", [])}
        self.entries = contract["entries"]
        self.written = any(re.match(r"\s*(pub\s+)?import\b", line) for line in open(path, encoding="utf-8"))


class Host:
    def __init__(self, pair, tally):
        self.pair, self.tally = pair, tally

    def answer(self, r, program, op):
        t = program.answers.get((op.effect, op.op))
        try:
            return program.values.of(r, t).hex() if t else r.choice(ODD).hex()
        except Unwritable:
            return r.choice(ODD).hex()

    def action(self, r, program, reply, old):
        """The next command of a live run."""
        op, p = r.choice(reply.pending), r.random()
        if p < 0.70:
            return f"answer {op.id} {self.answer(r, program, op)}"
        if p < 0.78:
            ops = r.sample(reply.pending, r.randint(1, len(reply.pending)))
            if r.random() < 0.1:
                ops.append(r.choice(ops))
            return "together " + " ".join(f"{o.id} {self.answer(r, program, o)}" for o in ops)
        if p < 0.86:
            return f"dispatch {op.id}"
        if p < 0.90:
            return f"cancel {op.id}"
        if p < 0.92 and old:
            return f"{r.choice(['answer', 'together'])} {r.choice(old)} 55"
        if p < 0.94:
            run, rest = op.id.split("/", 1)
            name, digest = rest.split("@")
            wrong = r.choice([f"other/{rest}", f"{run}/{name}7@{digest}", f"{run}/{name}@{'0' * 64}", f"{run}/0.99/0@{digest}", "nonsense"])
            return r.choice([f"cancel {wrong}", f"dispatch {wrong}", f"answer {wrong} 55"])
        if p < 0.97:
            return f"answer {op.id} {r.choice(ODD + [b'']).hex() or 'opaque'}"
        if p < 0.985:
            return "recover"
        return f"fail {r.randint(1, 4)} {r.choice(['lost', 'kept'])}"

    def settle(self, r, program, reply, records, steps, mild=False):
        """Drive the run behind `reply` until it ends; whether it did, and its records."""
        old, failing = [], False
        for _ in range(steps):
            if not reply.pending:
                if reply.result.startswith(("error poisoned", "error store", "error not-durable")) and not mild:
                    # The worker is lost: another one goes on.
                    reply = self.ask("recover", records)
                    self.tally["lost workers"] += 1
                    if not reply.pending:
                        break
                    continue
                break
            command = f"answer {(op := reply.pending[0]).id} {self.answer(r, program, op)}" if mild else self.action(r, program, reply, old)
            old += [o.id for o in reply.pending]
            self.tally[command.split(" ")[0]] += 1
            if command.startswith("fail"):
                self.ask(command, records)
                continue
            reply = self.ask(command, records)
            self.tally["refusals"] += reply.result.startswith("error")
        ended = any(x.startswith(("done", "cancelled", "failed")) for x in reply.lines)
        return ended, records

    def ask(self, command, records):
        try:
            reply = self.pair.ask(command)
        except Different as e:
            if e.args[1][0].startswith(("timeout", "crash")):
                raise
            # A failing append may have hidden a known difference: do the step again without it.
            log = self.pair.log[:]
            self.pair.ask("journal " + " ".join(records))
            self.pair.ask(self.binding)
            if records:
                self.pair.ask("recover")
            self.pair.ask(command)
            self.pair.log = log
            raise
        records += reply.records
        return reply

    def bind(self, r, entry):
        return "bind " + " ".join(f"{e} {e.lower()}-v{r.randint(1, 2)} {r.choice('ocw')}" for e in r.sample(entry["requires"], len(entry["requires"])))

    def live(self, r, program, entry, run):
        """A run from its start; its bindings and its journal."""
        bind = self.binding = self.bind(r, entry)
        args = [program.values.of(r, p["type"]).hex() for p in entry["params"]]
        self.pair.ask("journal")
        self.pair.ask(bind)
        records = []
        if r.random() < 0.05:
            self.pair.ask(f"fail {r.randint(1, 5)} {r.choice(['lost', 'kept'])}")
        reply = self.ask(f"start {run} {entry['name']} {' '.join(args)}", records)
        if not records:
            self.tally["refused starts"] += 1
            return bind, records
        ended, records = self.settle(r, program, reply, records, 80)
        self.tally["ended" if ended else "left waiting"] += 1
        self.tally["records"] += len(records)
        return bind, records

    def prefixes(self, r, program, bind, journal, most):
        self.pair.ask(bind)
        self.binding = bind
        cuts = list(range(len(journal) + 1))
        for cut in sorted(r.sample(cuts, min(most, len(cuts)))):
            for how in ("verify", "recover"):
                self.pair.ask("journal " + " ".join(journal[:cut]))
                reply = self.pair.ask(how)
                self.tally[f"{how} a prefix"] += 1
            if reply.pending:
                self.settle(r, program, reply, journal[:cut] + reply.records, 60, mild=r.random() < 0.7)

    def mutants(self, r, bind, journal, others, count):
        self.pair.ask("journal")
        self.pair.ask(bind)
        for _ in range(count):
            kind, damaged = mutant(r, journal, others)
            for how in ("recover", "verify"):
                self.pair.ask("journal " + " ".join(damaged))
                self.tally[f"mutants {kind}"] += 1
                try:
                    reply = self.pair.ask(how, live=False)
                    self.tally["mutant verdict " + " ".join(reply.result.split(" ")[:2])] += 1
                except Known as e:
                    self.tally[f"known: {e}"] += 1
                except Different as e:
                    self.reordered(e, bind, damaged)

    def reordered(self, e, bind, damaged):
        """Pass a different verdict on `damaged` if its undamaged start already has withdrawals in
        another order."""
        numbers = [re.match(r"error divergence replay diverged at record (\d+)", x[0]) for x in e.args[1:]]
        if None in numbers:
            raise e
        log = self.pair.log
        try:
            retrace(self.pair, damaged[: min(int(n[1]) for n in numbers)], bind)
        except Known as known:
            if str(known) == "withdrawals of one step in another order":
                self.tally[f"known: {known}"] += 1
                self.pair.ask("journal")
                self.pair.ask(bind)
                return
        self.pair.log = log
        raise e


def framed(content):
    """The records of a journal file, in hex."""
    out, at = [], 0
    while at < len(content):
        end = content.index(b"\n", at)
        size = int(content[at:end].split(b" ")[1], 16)
        out.append(content[end + 1 : end + 1 + size].hex())
        at = end + size + 2
    return out


def retrace(pair, journal, bind):
    """Raise the known difference at one of the steps of a journal the two disagree on."""
    for cut in range(1, len(journal) + 1):
        pair.ask("journal " + " ".join(journal[:cut]))
        pair.ask(bind)
        pair.ask("recover")


def workers(host, r, program, entry, directory):
    """One run by many workers on one file."""
    pair, tally = host.pair, host.tally
    path, copies = directory / "run.journal", [directory / "copy-blood", directory / "copy-rust"]
    for f in [path, *copies]:
        f.unlink(missing_ok=True)
    binaries = [pair.blood.command[0], pair.rust.command[0]]
    opening = [f"load {program.path}", host.bind(r, entry)]
    args = [program.values.of(r, p["type"]).hex() for p in entry["params"]]

    def worker(which, file, command):
        side = Side(binaries[which], str(file))
        for c in opening + [command]:
            side.send(c)
            reply = side.receive()
        return side, Reply(reply)

    def kill(side):
        side.p.kill()
        side.p.communicate()

    side, reply = worker(r.randrange(2), path, f"start r {entry['name']} {' '.join(args)}")
    if not reply.records:
        kill(side)
        return
    for _ in range(60):
        for _ in range(r.randint(0, 3)):
            if not reply.pending:
                break
            command = host.action(r, program, reply, [])
            if command.startswith("fail"):
                continue
            side.send(command)
            if r.random() < 0.2:
                time.sleep(r.random() * 0.0005)
                tally["killed in a step"] += 1
                break
            reply = Reply(side.receive())
        kill(side)
        tally["workers"] += 1
        content = path.read_bytes()
        seen = []
        for which, copy in enumerate(copies):
            copy.write_bytes(content)
            side, reply = worker(which, copy, "recover")
            kill(side)
            seen.append((reply.lines, copy.read_bytes()))
        if [same_text(x) for x in seen[0][0]] != [same_text(x) for x in seen[1][0]] or seen[0][1] != seen[1][1]:
            retrace(pair, framed(content), opening[1])
            raise Different([f"{path}: {content!r}"], seen[0][0], seen[1][0])
        side, reply = worker(r.randrange(2), path, "recover")
        if not reply.pending:
            break
    kill(side)
    ends = []
    for which in (0, 1):
        side, reply = worker(which, path, "verify")
        kill(side)
        ends.append(reply.lines)
    if ends[0] != ends[1] or ends[0][0] != "ok":
        retrace(pair, framed(path.read_bytes()), opening[1])
        raise Different([f"{path}: {path.read_bytes()!r}"], *ends)
    tally["files verified by both"] += 1


def mutant(r, journal, others):
    j, n = list(journal), len(journal)
    i, k = r.randrange(n), r.randrange(n)
    kind = r.choice(["dropped", "swapped", "repeated", "moved", "of another run", "after the end", "edited", "edited", "edited", "changed byte"])
    if kind == "dropped":
        del j[i]
    elif kind == "swapped":
        j[i], j[k] = j[k], j[i]
    elif kind == "repeated":
        j.insert(k, j[i])
    elif kind == "moved":
        j.insert(k, j.pop(i))
    elif kind == "of another run" and others:
        other = r.choice(others)
        j[i] = other[min(i, len(other) - 1)] if r.random() < 0.6 else r.choice(other)
    elif kind == "after the end":
        j.append(r.choice(r.choice(others) if others and r.random() < 0.5 else journal))
    elif kind == "changed byte":
        b = bytearray.fromhex(j[i])
        b[r.randrange(len(b))] = r.choice(b"0123456789;-.ABCDEFIKLNOPRSTUVWXZabcdf")
        j[i] = b.hex()
    else:
        b = bytes.fromhex(j[i])
        edits = {
            b"X": lambda: re.sub(rb"(\d+);$", lambda m: b"%d;" % r.choice([0, int(m[1]) + 1, int(m[1]) + 5, 2**64 - 1]), b),
            b"A": lambda: re.sub(rb"I(\d+);", lambda m: b"I%d;" % (int(m[1]) + 1), b) if r.random() < 0.7 else b + b"U",
            b"T": lambda: batch(r, b),
            b"R": lambda: re.sub(rb"(I|S1;)(\d|a|x)(;?)$", lambda m: m[1] + b"5" + m[3], b),
            b"Z": lambda: r.choice([b"Zc", b"ZdU", b"Zf6;defect4;hostU", b]),
            b"H": lambda: b.replace(b"telos-journal/2", b"telos-journal/1") if r.random() < 0.3 else b.replace(b"-v1", b"-v2"),
            b"K": lambda: b"W" + b[1:],
            b"W": lambda: b"K" + b[1:],
        }
        j[i] = edits[b[:1]]().hex()
    return kind, j


def batch(r, b):
    """A batch with its winners or its answers repeated, or fewer winners."""
    head = re.search(rb"(\d);((?:\d+;[\w.-]+?\d+;[\d.]+?\d+;)*)$", b)
    if not head:
        return b
    return b[: head.start()] + r.choice([b"0;", b"%d;%s" % (int(head[1]) * 2, head[2] * 2)])


# --- programs ---------------------------------------------------------------------------------------------------


def from_tests(directory):
    """The programs written in telos-journal's tests."""
    out = []
    for f in sorted((ROOT / "crates/telos-journal/tests").glob("*.rs")) + [ROOT / "crates/telos-journal/src/run.rs"]:
        source = f.read_text()
        texts = re.findall(r'r#"(.*?)"#', source, re.S) + [json.loads(m) for m in re.findall(r'(?<=[ (])"effect (?:[^"\\]|\\.)*"', source)]
        for i, t in enumerate(texts):
            if re.search(r"\bfn \w+\(", t):
                out.append(directory / f"{f.stem}-{i}.telos")
                out[-1].write_text(t)
    return out


def generated(directory, count, seed, telos):
    """`count` programs of tools/runtime/gen-tasks.py's generator that the checker accepts."""
    script = (ROOT / "blood/tools/runtime/gen-tasks.py").read_text().split("\nout, count, seed")[0]
    scope = {"__file__": str(ROOT / "blood/tools/runtime/gen-tasks.py")}
    exec(compile(script, "gen-tasks.py", "exec"), scope)
    out, tried = [], 0
    while len(out) < count and tried < count * 12:
        tried += 1
        g = scope["G"](random.Random(seed * 100000 + tried))
        body = g.e(g.r.randint(2, 4), False, False)
        if not re.search("Fork|actor|Wait", body):
            continue
        path = directory / f"g{seed}-{tried}.telos"
        path.write_text(scope["PRE"] + "fn main() {\n" + body + "\n}\n")
        if subprocess.run([telos, "check", path], capture_output=True).returncode == 0:
            out.append(path)
    return out


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("files", nargs="*", type=Path)
    p.add_argument("--blood", default=ROOT / "blood/out/journal-drive")
    p.add_argument("--rust", default=Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "blood/tools/reference/journal-ref/target")) / "release/drive")
    p.add_argument("--telos", default=ROOT / "target/release/telos")
    p.add_argument("--runs", type=int, default=10, help="runs of each entry")
    p.add_argument("--seed", type=int, default=1)
    p.add_argument("--generated", type=int, default=0)
    p.add_argument("--prefixes", type=int, default=1000)
    p.add_argument("--mutants", type=int, default=10)
    p.add_argument("--workers", type=int, default=0, metavar="N", help="kill workers instead: N runs of each entry")
    p.add_argument("--build", choices=["collect"], help="Blood and Rust collect after every transition")
    p.add_argument("--show", type=int, default=5)
    a = p.parse_args()
    pair, tally, failures = Pair(a.blood, a.rust), collections.Counter(), []
    host = Host(pair, tally)
    with tempfile.TemporaryDirectory() as t:
        t = Path(t)
        files = a.files or from_tests(t) + sorted(f for d in PROGRAMS for f in (ROOT / d).rglob("*.telos"))
        files += generated(t, a.generated, a.seed, a.telos)
        for path in files:
            pair.log = []
            try:
                loaded = pair.ask(f"load {path}")
            except Different as e:
                if e.args[1:] == (["refused"], ["ok"]) and re.search(r"\bU?Int(8|16|32|64)\b", path.read_text()):
                    tally["known: fixed-width integers"] += 1
                else:
                    failures.append((path, "load", e))
                continue
            r = subprocess.run([a.telos, "inspect", path], capture_output=True, text=True)
            if r.returncode:
                assert loaded.result == "refused", path
                tally["programs rejected"] += 1
                continue
            program = Program(path, json.loads(r.stdout))
            if loaded.result != "ok":
                assert program.written, path
                tally["programs with imports, refused"] += 1
                continue
            tally["programs"] += 1
            for entry in program.entries:
                runs = a.runs if entry["requires"] else 1
                tally["entries" if entry["requires"] else "entries without host effects"] += 1
                journals, reload = [], True
                if a.workers:
                    pair.ask(f"load {path}")
                for run in range(min(a.workers, runs)):
                    rng = random.Random(f"{path.name} {entry['name']} {a.seed} {run} workers")
                    try:
                        workers(host, rng, program, entry, t)
                    except Unwritable as e:
                        tally[f"entries without arguments ({e})"] += 1
                        break
                    except Known as e:
                        tally[f"known: {e}"] += 1
                    except Different as e:
                        failures.append((path, entry["name"], e))
                for run in range(0 if a.workers else runs):
                    rng = random.Random(f"{path.name} {entry['name']} {a.seed} {run}")
                    pair.log = []
                    try:
                        if reload:
                            pair.ask(f"load {path}")
                            if a.build:
                                pair.ask(a.build)
                            reload = False
                        else:
                            pair.log = [f"load {path}"] + [a.build] * bool(a.build)
                        tally["runs"] += 1
                        bind, journal = host.live(rng, program, entry, f"r{run}")
                        if not journal:
                            continue
                        host.prefixes(rng, program, bind, journal, a.prefixes)
                        host.mutants(rng, bind, journal, journals, a.mutants)
                        journals.append(journal)
                    except Unwritable as e:
                        tally[f"entries without arguments ({e})"] += 1
                        break
                    except Known as e:
                        tally[f"known: {e}"] += 1
                        reload = True
                    except Endless:
                        tally["endless runs left"] += 1
                        reload = True
                    except Different as e:
                        failures.append((path, entry["name"], e))
                        reload = True
    tally["commands"] = pair.commands
    for k, v in sorted(tally.items()):
        print(f"{v:9} {k}")
    print(f"{len(failures)} differ")
    for path, entry, e in failures[: a.show]:
        print(f"\n{path} {entry}")
        log, ours, theirs = e.args if len(e.args) == 3 else ([], [str(e)], [])
        last = max((i for i, c in enumerate(log) if c.startswith(("journal", "load"))), default=0)
        print("\n".join(c[:2000] for c in log[max(0, last - 1):]))
        for x, y in zip(ours + [""] * len(theirs), theirs + [""] * len(ours)):
            if same_text(x) != same_text(y):
                print("  blood", x[:900], "\n  rust ", y[:900])
    return 1 if failures else 0


sys.exit(main())
