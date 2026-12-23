#!/usr/bin/env -S python3 -I
"""Compare two servers of the JSON host protocol (crates/telos-wasm/README.md), byte for byte.

    (cd tools/reference/session-ref && cargo build --release --offline)
    REF=tools/reference/session-ref/target/release/telos-session-ref
    python3 -I tools/fuzz_session.py --bin out/telos-session --against $REF
                                     [--seeds N] [--first-seed S] [--jobs J] [--only MODE,...]
                                     [--files FILES...] [--repo DIR] [--keep DIR] [--show N]
    python3 -I tools/fuzz_session.py --bin BIN --against $REF --replay /tmp/fuzz-session/NAME.log

A server reads lines `<op>\\t<request JSON>` and answers each with one line, the response JSON. For
load_artifact the request is `@<path>`. A line `reset` answers `reset` and starts a fresh session.
BIN may be a command with arguments. Each seed is a round of every mode; the requests depend only on
the seed, the repository and the reference's answers.

  transcript  the recorded crates/telos-wasm/tests/fixtures/{protocol,artifact}.jsonl, also checked
              against their recorded responses. The only mode that goes on after a difference.
  runs        programs of tools/runtime/gen-tasks.py and of examples/, test/, bench/ and
              conformance/, from source, module graph or artifact: interleaved executions, answers
              well and ill typed (from the reference's `contract`), batches, bad tokens, limits.
  values      generated types; arguments and answers right, slightly wrong and malformed.
  compile     load, check, outline, signature and contract of every source and of mutated ones;
              module graphs answered in any order, refused, and answered wrongly.

A step with a budget is engine-dependent, so the log's `step*` line means: step each side on its own
until it is not paused (the budget grows fourfold every 100 pauses), then compare the last answer and
the requests withdrawn on the way. An execution with limits, or without some capability, takes no such
steps: how it fails depends on the pauses. With --split-budgets the reference takes that step unbounded.

A side that crashes, or is silent for --timeout seconds, differs and is restarted. Where both sides
crash or hang alike, or one times out on a request that takes the reference more than a quarter of
the timeout, the session is listed apart: that is the reference's trouble. Each difference is
reduced and kept as NAME.log (the requests; a server reads it as it is, but for `step*`) and NAME.txt
(both answers). Exit status 1 if there are differences.
"""
import argparse, collections, hashlib, json, multiprocessing, os, random, re, resource, select, shlex, signal, string
import subprocess, sys, tempfile, time, types

TOOLS = os.path.dirname(os.path.abspath(__file__))
sys.dont_write_bytecode = True
sys.path.insert(0, TOOLS)
import messages, mutate  # noqa: E402

sys.setrecursionlimit(20000)
MODES = ("transcript", "runs", "values", "compile")
IMPORT = re.compile(r"^\s*(?:pub\s+)?import\s+([\w/]+)", re.M)
U64 = 2**64
AFTER = " after withdrawing "


# --- the two sides ----------------------------------------------------------------------------------


class Side:
    """One server process. An answer that starts with `!` is a failure of the process."""

    def __init__(self, command, timeout, memory):
        self.command = [command] if os.path.exists(command) else shlex.split(command)
        self.timeout, self.memory, self.process = timeout, memory, None

    def start(self):
        self.errors = tempfile.TemporaryFile()
        limit = lambda: resource.setrlimit(resource.RLIMIT_AS, (self.memory << 30, self.memory << 30))
        self.process = subprocess.Popen(self.command, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                        stderr=self.errors, bufsize=0, preexec_fn=limit if self.memory else None)
        os.set_blocking(self.process.stdin.fileno(), False)
        self.buffer = b""

    def stop(self):
        if self.process:
            self.process.kill()
            self.process.wait()
            self.process.stdin.close()
            self.process.stdout.close()
            self.errors.close()
            self.process = None

    def fail(self, what):
        if what == "crash":
            try:
                status = self.process.wait(1)
            except subprocess.TimeoutExpired:
                status = "none, but it closed its output"
            self.errors.seek(0)
            what = f"crash: status {status}: {self.errors.read().decode(errors='replace').strip()[-400:]}"
        self.stop()
        return "!" + what

    def send(self, line):
        """Write a request; None, or how the side failed."""
        if not self.process:
            self.start()
        if self.buffer:
            return self.fail(f"extra output {self.buffer[:80]!r}")
        self.deadline = time.monotonic() + self.timeout
        data, fd = memoryview(line.encode() + b"\n"), self.process.stdin.fileno()
        while data:
            _, ready, _ = select.select([], [fd], [], max(0, self.deadline - time.monotonic()))
            if not ready:
                return self.fail("timeout")
            try:
                data = data[os.write(fd, data):]
            except BrokenPipeError:
                return self.fail("crash")
        return None

    def receive(self):
        fd = self.process.stdout.fileno()
        while (end := self.buffer.find(b"\n")) < 0:
            ready, _, _ = select.select([fd], [], [], max(0, self.deadline - time.monotonic()))
            if not ready:
                return self.fail("timeout")
            got = os.read(fd, 1 << 20)
            if not got:
                return self.fail("crash")
            self.buffer += got
        line, self.buffer = self.buffer[:end], self.buffer[end + 1:]
        return line.decode(errors="backslashreplace")

    def ask(self, line):
        return self.send(line) or self.receive()

    def until(self, request, unbounded=False):
        """`step*`: the final answer, with every request withdrawn on the way. A step that fails reports
        none (and those of its own are lost), so which are known then depends on the pauses."""
        fields, withdrawn, turn = json.loads(request), [], 0
        base = int(fields.pop("budget"))
        while True:
            budget = {} if unbounded else {"budget": min(base * 4 ** (turn // 100), U64 - 1)}
            answer = self.ask("step\t" + dump({**fields, **budget}))
            ok = parse(answer).get("ok", {})
            now = ok.pop("withdrawn", [])
            if ok.get("status") != "paused":
                if not ok or not withdrawn + now: return answer
                return dump({"ok": ok}) + AFTER + dump(withdrawn + now)
            withdrawn += now
            turn += 1


def dump(value, ascii=False):
    return json.dumps(value, ensure_ascii=ascii, separators=(",", ":"))


def parse(answer):
    try:
        value = json.loads(answer)
    except (ValueError, RecursionError):
        return {}
    return value if isinstance(value, dict) else {}


def outcome(op, answer):
    """A response in a few words, for the histogram and to group differences."""
    if answer[:1] == "!":
        return answer[1:].split(":")[0]
    value = parse(answer.split(AFTER)[0])
    if "error" in value and isinstance(value["error"], dict):
        return "error " + str(value["error"].get("code"))
    ok = value.get("ok")
    if not isinstance(ok, dict):
        return "ok" if '"ok"' in answer[:6] else "not a response"
    words = [str(ok[k]) for k in ("status", "cancel") if k in ok] or ["ok"]
    return " ".join(words + ["withdrawn"] * ("withdrawn" in ok or AFTER in answer))


OPERATIONS = set("""load load_artifact check outline std contract signature call start step pending outstanding complete
complete_together cancel abandon drop_program drop_execution stats graph_begin graph_answer graph_link graph_drop""".split())


class Over(Exception):
    """The session cannot go on: a difference, or a side that failed."""


class Duel:
    """A session on both sides: sends, compares, and keeps the log."""

    def __init__(self, ours, theirs, split=False):
        self.ours, self.theirs, self.split = ours, theirs, split
        self.ops, self.outcomes = collections.Counter(), collections.Counter()

    def reset(self):
        self.log, self.difference = [], None
        for side in (self.ours, self.theirs):
            if (answer := side.ask("reset")) != "reset":
                side.stop()
                if (answer := side.ask("reset")) != "reset":
                    raise SystemExit(f"{side.command}: `reset` answers {answer[:300]}")

    def exchange(self, op, request):
        """Both answers to one line of a log."""
        if op == "step*":
            self.slow = False
            return self.ours.until(request), self.theirs.until(request, self.split)
        line = f"{op}\t{request}"
        failed = self.ours.send(line), self.theirs.send(line)
        began = time.monotonic()
        b = failed[1] or self.theirs.receive()
        self.slow = b == "!timeout" or time.monotonic() - began > self.theirs.timeout / 4
        if not failed[0]: self.ours.deadline = max(self.ours.deadline, time.monotonic() + 1)
        a = failed[0] or self.ours.receive()
        # A module has no export for an operation that is not the protocol's (tools/run-wasm.mjs).
        if a.startswith("no operation ") and op not in OPERATIONS: return b, b
        return b if messages.same_text(a, b) else a, b

    def send(self, op, request, expected=None, go_on=False):
        """Ask both; the reference's answer, parsed."""
        request = request if isinstance(request, str) else dump(request)
        self.log.append((op, request))
        a, b = self.exchange(op, request)
        self.ops[op] += 1
        self.outcomes[f"{op}: {outcome(op, b)}"] += 1
        if a != b or b[:1] == "!" or expected is not None and a != expected:
            self.difference = (a, b if a != b or expected is None else "(recorded) " + expected)
            if not go_on or a[:1] == "!" or b[:1] == "!":
                raise Over
        return parse(b.split(AFTER)[0])

    def replay(self, log):
        """Send `log` again; the log up to the first difference and the two answers, or None."""
        self.reset()
        for i, (op, request) in enumerate(log):
            a, b = self.exchange(op, request)
            if a != b or b[:1] == "!":
                return log[: i + 1], a, b
        return None

    def reduce(self, log, a, b):
        """Drop requests the difference does not need."""
        kind = lambda op, a, b: (op, outcome(op, a), outcome(op, b))
        want, end = kind(log[-1][0], a, b), time.monotonic() + 5
        if "!timeout" in (a, b):
            return log, a, b
        size = max(1, (len(log) - 1) // 2)
        while True:
            at = 0
            while at < len(log) - 1 and time.monotonic() < end:
                got = self.replay(log[:at] + log[min(at + size, len(log) - 1):])
                if got and kind(got[0][-1][0], *got[1:]) == want:
                    log, a, b = got
                else:
                    at += size
            if size == 1 or time.monotonic() >= end:
                return log, a, b
            size //= 2


# --- requests ---------------------------------------------------------------------------------------

STRINGS = ["", "a", "x y", "s", "0", "é", "日本", "\U0001f600!", 'q"\\', "tab\tnl\ncr\r", "\x00\x01\x1f\x7f", "\b\f",
           "\u2028\u200b", "e\u0301", "\ufeff", "a" * 300, "{t}", "None"]
INTS = [2**31, -(2**31) - 1, 2**53 + 1, 2**63 - 1, 2**63, -(2**63), -(2**63) - 1, 2**64, -(10**30), 10**18, 10**19, 7**350]
FLOATS = ["0", "-0", "-0.0", "1", "1.5", "0.1", "1e21", "1e+21", "1e-7", "123456789012345680000", "5e-324", "2.2250738585072014e-308",
          "1.7976931348623157e308", "0.30000000000000004", "100000000000000000000", "1E5", "3."]
BAD_INTS = ["", "-", "+1", "01", "-0", "1_0", " 1", "1 ", "0x1", "1.0", "1e3", "١", "é", "\x00", "e\u0301", "'\"\\"]
BAD_FLOATS = ["", "NaN", "Infinity", "-Infinity", "inf", ".5", "+1", "1e", "1e999", "-1e999", "1.5.2", "--1", "0x1p3", "1,5", "é"]
FIXED = [f"{sign}Int{bits}" for sign in ("", "U") for bits in (8, 16, 32, 64)]
KINDS = ["unit", "bool", "int", "float", "string", "range", "list", "tuple", "record", "variant", "opaque", "nope", "Int", ""]
SHAPES = {"unit": (), "bool": "v", "int": "v", "float": "v", "string": "v", "range": ("first", "last"), "list": ("items",),
          "tuple": ("items",), "record": ("fields",), "variant": ("family", "tag", "fields")}
JUNK = [",", "}", "]", '"', "\\", "\t", "\x01", "\x00", "\u00a0", "\ufeff", "é", "{", "[", ":", "null", "tru", "1", "-", ".", " ", "\r",
        '"\\ud800"', "\\ud800", "\\udc00\\ud800", "\\u00", "\\x", "\\ud83d\\ude00", "\\/", "\\u0000", "//", "'"]
NUMBERS = ["0", "-1", "-0", "1.0", "1e0", "01", "1.", ".5", "+1", "4294967295", "4294967296", "1e400", "0.0", "1E+2", "-", "99999999999999999999",
           '"1"', "null", "true", "[]", "{}", "[1]"]
TOKENS = ["", "nope", "1", "1:", ":0", "1:0:0", "1: 0", " 1:0", "1:-1", "1:x", "01:0", "+1:+0", "1:18446744073709551615", "1:18446744073709551616",
          "4294967296:0", "é:\t", "'\"\\:0", "e\u0301\u200b:0"]


class Values:
    """Values of the types in a host contract (docs/host-contract.md), as request JSON."""

    def __init__(self, rng, contract, wide=True):
        # `wide`: any number at all, which a program that counts up to it would not survive.
        self.wide = wide
        self.rng, self.contract = rng, contract

    def int(self):
        r = self.rng
        return str(r.choice([0, 1, 1, 2, 2, 3, 3, 4, -1, 10]) if r.random() < (0.9 if self.wide else 0.99) else r.choice(INTS) * r.choice([1, -1]))

    def range(self):
        first = self.int() if self.wide else str(self.rng.randint(-3, 5))
        return {"t": "range", "first": first, "last": self.int() if self.wide else str(int(first) + self.rng.randint(-2, 4))}

    def string(self):
        r = self.rng
        return r.choice(STRINGS) if r.random() < 0.6 else "".join(r.choice(string.ascii_letters + " é\"") for _ in range(r.randint(1, 8)))

    def float(self):
        r = self.rng
        if r.random() < 0.6:
            return r.choice(FLOATS)
        x = r.choice([r.uniform(-100, 100), r.random() * 10.0 ** r.randint(-320, 308), round(r.uniform(-9, 9), 2), float(r.randint(-(2**60), 2**60))])
        return repr(x)

    def variant(self, family, tag, fields=(), named=False):
        return {"t": "variant", "named" if named else "family": family, "tag": tag, "fields": list(fields)}

    def any(self, depth=0):
        r = self.rng
        kind = r.choice(["unit", "bool", "int", "float", "string", "range"] + (["list", "tuple", "record", "option", "result"] if depth < 3 else []))
        some = lambda n: [self.any(depth + 1) for _ in range(n)]
        if kind == "bool": return {"t": "bool", "v": r.random() < 0.5}
        if kind == "range": return self.range()
        if kind == "list": return {"t": "list", "items": some(1) * r.randint(0, 3)}
        if kind == "tuple": return {"t": "tuple", "items": some(r.randint(2, 3))}
        if kind == "record": return {"t": "record", "fields": dict(zip(r.sample(["a", "b", "name", "age"], 2), some(2)))}
        if kind == "option": return r.choice([self.variant("Option", "None"), self.variant("Option", "Some", some(1))])
        if kind == "result": return self.variant("Result", "Ok", some(1))
        return {"t": "unit"} if kind == "unit" else {"t": kind, "v": getattr(self, kind)()}

    def error(self, names, depth, env):
        name = self.rng.choice(names)
        fields = self.contract["errors"].get(name, {}).get("fields", [])
        return self.variant("error", name, [self.of(f["type"], depth + 1, env) for f in fields])

    def of(self, t, depth=0, env=None):
        """A value of the contract type `t`, its variables bound by `env`."""
        r, kind, env = self.rng, t.get("kind"), env or {}
        sub = lambda t: self.of(t, depth + 1, env)
        if kind in ("int", "float", "string", "bool", "unit", "range"):
            if kind == "bool": return {"t": "bool", "v": r.random() < 0.5}
            if kind == "range": return self.range()
            return {"t": "unit"} if kind == "unit" else {"t": kind, "v": getattr(self, kind)()}
        if kind == "fixed_int":
            bits, signed = int(t["name"].lstrip("UInt")), t["name"][0] == "I"
            low, high = (-(2 ** (bits - 1)), 2 ** (bits - 1) - 1) if signed else (0, 2 ** bits - 1)
            if r.random() < 0.06: return {"t": "int", "v": str(r.choice([low - 1, high + 1, -high, 7**350]))}
            return {"t": "int", "v": str(r.choice([low, high, 0, 1, r.randint(low, high)]))}
        if kind == "tuple": return {"t": "tuple", "items": [sub(i) for i in t["items"]]}
        if kind == "list": return {"t": "list", "items": [sub(t["item"]) for _ in range(r.randint(0, 3 if depth < 3 else 0))]}
        if kind == "option":
            return self.variant("Option", "None") if depth > 5 or r.random() < 0.3 else self.variant("Option", "Some", [sub(t["item"])])
        if kind == "result":
            if t["errors"] and r.random() < 0.4:
                return self.variant("Result", "Err", [self.error(t["errors"], depth, env)])
            return self.variant("Result", "Ok", [sub(t["ok"])])
        if kind == "error" and t["errors"]: return self.error(t["errors"], depth, env)
        if kind == "record":
            fields = [(f["name"], sub(f["type"])) for f in t["fields"]]
            if t["rest"] and r.random() < 0.5: fields.append((r.choice(["extra", "z", "é"]), self.any(2)))
            r.shuffle(fields)
            return {"t": "record", "fields": dict(fields)}
        if kind == "named":
            decl = self.contract["types"].get(t["ref"], {})
            alternatives = decl.get("alternatives")
            if alternatives:
                if depth > 3: alternatives = sorted(alternatives, key=lambda a: len(a["fields"]))[:1]
                a = r.choice(alternatives)
                inner = dict(zip(decl["type_params"], (self.bind(x, env) for x in t["args"])))
                return self.variant(a["owner"], a["name"], [self.of(f["type"], depth + 1, inner) for f in a["fields"]], named=True)
        if kind == "var" and t["name"] in env: return self.of(env[t["name"]], depth + 1)
        return self.any(depth)

    def bind(self, t, env):
        """The type `t` with its variables replaced."""
        if isinstance(t, list): return [self.bind(x, env) for x in t]
        if not isinstance(t, dict): return t
        if t.get("kind") == "var": return env.get(t["name"], t)
        return {k: self.bind(v, env) for k, v in t.items()}

    def answer(self, effect, op):
        for o in self.contract["effects"].get(effect, {}).get("operations", []):
            if o["name"] == op: return self.of(o["answer"])
        return self.any()

    def wrong(self, value):
        """`value` with one node changed."""
        r, value = self.rng, json.loads(dump(value))
        nodes, todo = [], [value]
        while todo:
            node = todo.pop()
            if isinstance(node, list): todo += node
            if not isinstance(node, dict): continue
            # A node may be the wrong one of an earlier call.
            if isinstance(node.get("t"), str) and len(node) == len(SHAPES.get(node["t"], ())) + 1: nodes.append(node)
            todo += node.values()
        if not nodes: return value
        node, op = r.choice(nodes), r.random()
        tag = node["t"]
        if op < 0.25:
            other = self.any(1)
            node.clear()
            node.update(other)
        elif op < 0.32: node["t"] = r.choice(KINDS)
        elif op < 0.4: del node[r.choice(list(node))]
        elif op < 0.48: node[r.choice(list(node))] = r.choice([None, 1, 1.5, True, "s", [], {}, [1], [{"t": "unit"}], [{"t": "unit"}, {"t": "unit"}]])
        elif op < 0.51: node.update(t="opaque", text="<fn f>")
        elif op < 0.54: node[r.choice(["named", "family", "extra", "t2"])] = r.choice(["Option", "Shape", 1])
        elif tag in ("int", "range"): node[r.choice([k for k in node if k != "t"])] = r.choice(BAD_INTS)
        elif tag == "float": node["v"] = r.choice(BAD_FLOATS)
        elif tag == "variant" and op < 0.7:
            unions = ["Result", "Option", "error", "result", "Nope", ""] + sorted(self.contract["types"])
            node["named" if r.random() < 0.6 else "family"] = r.choice(unions)
            if r.random() < 0.7 and "named" in node: node.pop("family", None)
        elif tag == "variant" and op < 0.85:
            tags = ["Ok", "Err", "Some", "None", "Nope", ""] + sorted(self.contract["errors"])
            tags += [a["name"] for t in self.contract["types"].values() for a in t.get("alternatives") or []]
            node["tag"] = r.choice(tags)
        elif tag in ("variant", "list", "tuple"):
            items = node.get("fields" if tag == "variant" else "items")
            if not isinstance(items, list): node["items"] = []
            else: items.pop() if items and r.random() < 0.5 else items.append(self.any(2))
        elif tag == "record":
            fields = node.get("fields")
            if not isinstance(fields, dict): node["fields"] = {}
            elif fields and r.random() < 0.5: del fields[r.choice(list(fields))]
            else: fields[r.choice(["extra", "Name", "a", ""])] = self.any(2)
        else: node["v"] = r.choice([1, "true", None, [], {}])
        return value

    def some(self, value):
        """Mostly `value`, else one like it."""
        return value if self.rng.random() < 0.8 else self.wrong(value)


def nest(rng, leaf, around=1000):
    """`leaf` below about `around` JSON levels."""
    open, close = rng.choice([("[", "]"), ('{"a":', "}"), ('[{"a":', "}]")])
    n = (around + rng.randint(-5, 4)) // (len(close))
    return open * n + leaf + close * (n if rng.random() < 0.9 else n - 1)


def deep_value(rng, wrap=None):
    """A value about as deep as a request may be: a level of a value is two of JSON."""
    head, tail = wrap or ('{"t":"list","items":[', "]}")
    n = (995 + rng.randint(-8, 8)) // 2
    return head * n + tail * n


def garble(rng, request, keep=()):
    """A request that is malformed, or at least odd. The fields `keep` hold their values."""
    text, op = dump(request, ascii=rng.random() < 0.5), rng.random()
    at = rng.randrange(len(text) + 1)
    if keep: op = rng.choice([0.7, 0.8, 0.86, 0.95])
    if op < 0.12: text = text[:at]
    elif op < 0.35: text = text[:at] + rng.choice(JUNK) + text[at:]
    elif op < 0.45: text = text[:at] + text[at + 1:]
    elif op < 0.55:
        numbers = list(re.finditer(r"-?\d+", text))
        if numbers:
            m = rng.choice(numbers)
            text = text[: m.start()] + rng.choice(NUMBERS) + text[m.end():]
    elif op < 0.75:
        fields = [f"{dump(k)}:{dump(v)}" for k, v in request.items()]
        if fields: fields.insert(rng.randrange(len(fields) + 1), rng.choice(fields))
        text = "{" + rng.choice([",", " , ", ",\t"]).join(fields) + "}"
    elif op < 0.85: text = "{" + f'"x":{nest(rng, rng.choice(["1", "", "x"]), 999)}' + "," * (len(text) > 2) + text[1:]
    elif op < 0.9: text += rng.choice([" ", "\t ", " x", "{}", ",", "\u00a0", "\x00"])
    else:
        fields = dict(request)
        loose = [k for k in fields if k not in keep]
        if loose:
            key = rng.choice(loose)
            value = fields.pop(key)
            if rng.random() < 0.7: fields[key] = rng.choice([None, True, 1, -1, 1.5, "x", [], {}, [value], {"a": value}])
        else: fields["extra"] = None
        text = dump(fields)
    return text + " " if text.endswith("\r") else text


# --- programs ---------------------------------------------------------------------------------------


class Program:
    """Sources by module id; `main` is the entry's."""

    def __init__(self, label, files, main="main"):
        self.label, self.files, self.main = label, files, main

    @property
    def text(self):
        return self.files[self.main]

    @property
    def graph(self):
        return bool(IMPORT.search(self.text))


def read(path):
    return open(path, encoding="utf-8", newline="").read()


def program_of(path, repo):
    """A source file with the modules beside it that it imports; a conformance case's are in a
    directory of its name."""
    name = os.path.basename(path).removesuffix(".telos")
    beside = path.removesuffix(".telos")
    root = beside if "/conformance/" in path and os.path.isdir(beside) else os.path.dirname(path)
    files, todo = {name: read(path)}, [name]
    while todo:
        for module in IMPORT.findall(files[todo.pop()]):
            beside = os.path.join(root, module + ".telos")
            if module not in files and not module.startswith("std/") and os.path.isfile(beside):
                files[module] = read(beside)
                todo.append(module)
    return Program(os.path.relpath(path, repo), files, name)


def sources(repo, under=("",)):
    found = []
    for top in under:
        for where, dirs, names in os.walk(os.path.join(repo, top)):
            dirs[:] = sorted(d for d in dirs if d not in ("node_modules", "target", "out", ".git"))
            found += [os.path.join(where, n) for n in sorted(names) if n.endswith(".telos")]
    return found


def task_generator():
    """The class of tools/runtime/gen-tasks.py, without its command line."""
    path = os.path.join(TOOLS, "runtime/gen-tasks.py")
    module = types.ModuleType("gen_tasks")
    module.__file__ = path
    text, found, _ = read(path).partition("\nout, count, seed = ")
    assert found, f"{path}: its command line has moved"
    exec(compile(text, path, "exec"), module.__dict__)
    return module


def task_program(label, rng, gen):
    body = gen.G(rng).e(rng.randint(2, 4), False, False)
    return Program(label, {"main": f"{gen.PRE}fn main() {{\n{body}\n}}\n"})


def typed_program(label, rng):
    """Declarations of every sort of type, a function `fI` returning its argument for each, and one
    asking the host for each."""
    r = rng

    def ty(depth, vars=(), unions=True):
        simple = ["Int", "Float", "Bool", "String", "Unit", "Range", "()", r.choice(FIXED), r.choice(FIXED)] + list(vars) * 3
        if depth <= 0 or r.random() < 0.25: return r.choice(simple)
        sub = lambda: ty(depth - 1, vars, unions)
        kind = r.choice(["tuple", "list", "record", "option", "question", "result"] + (["union", "generic", "alias", "tree"] if unions else []))
        if kind == "tuple": return "(" + ", ".join(sub() for _ in range(r.randint(2, 3))) + ")"
        if kind == "list": return f"List<{sub()}>"
        if kind == "record": return "{ " + ", ".join(f"{n}: {sub()}" for n in r.sample(["name", "age", "at", "b"], r.randint(1, 3))) + " }"
        if kind == "option": return f"Option<{sub()}>"
        if kind == "question": return f"({sub()})?" if r.random() < 0.3 else r.choice(simple) + "?"
        if kind == "result": return f"Result<{sub()}, {r.choice(['Boom', 'NotFound', 'Bad', 'Boom | NotFound', 'Fs', 'Never', 'Fs | Bad'])}>"
        if kind == "union": return r.choice(["Shape", "More", "User"])
        if kind == "generic": return f"Either<{sub()}, {sub()}>"
        if kind == "alias": return r.choice([f"Pair<{sub()}>", f"Boxed<{sub()}>"])
        return f"Tree<{sub()}>"

    out = [f"error Boom\nerror NotFound(id: {ty(1, unions=False)})\nerror Bad(n: Int, x: {ty(0)})\nerror Fs = NotFound | Boom",
           f"type Shape =\n    | Circle({ty(1, unions=False)})\n    | Square(w: Int, h: Float)\n    | Dot",
           "type More =\n    | ..Shape\n    | Far(Shape)" + r.choice(["", "\n    | Self(List<More>)"]),
           f"type User = {{ name: String, age: {ty(1, unions=False)} }}",
           f"type Either<A, B> =\n    | Left(A)\n    | Right({ty(1, ['B'], unions=False)})",
           "type Tree<T> =\n    | Leaf\n    | Node(T, List<Tree<T>>)",
           f"type Pair<A> = (A, {r.choice(['A', 'A?', 'List<A>'])})", "type Boxed<A> = { it: A, at: Range }"]
    asked = [ty(r.randint(0, 3)) for _ in range(4)]
    out.append("effect Ask =\n" + "\n".join(f"    | Get{i}{r.choice(['', '(q: String)'])} -> {t}" for i, t in enumerate(asked)))
    for i, t in enumerate(asked):
        out.append(f"fn ask{i}() {{ Ask.Get{i}" + ('("?")' if f"Get{i}(" in out[8] else "") + " }")
    for i in range(6):
        t = ty(r.randint(0, 3))
        if r.random() < 0.15: t = f"{{ name: {ty(1)}, ..R }}"
        out.append(f"fn f{i}(x: {t}) {{ x }}")
    out += [f"fn two(x: {ty(1)}, y: {ty(2)}) {{ (y, x) }}", "fn free(x) { x }", "fn same<T>(x: T, y: T) -> T { y }", "fn tree(x: Tree<Int>) { x }"]
    return Program(label, {"main": "\n".join(out) + "\n"})


# --- sessions ---------------------------------------------------------------------------------------


class Worker:
    """What one process drives: the duel, and a reference of its own to look things up in."""

    def __init__(self, options):
        self.options = options
        side = lambda command: Side(command, options.timeout, options.memory)
        self.duel = Duel(side(options.bin), side(options.against), options.split_budgets)
        self.oracle = side(options.against)
        self.gen = task_generator()

    # What the oracle knows is not in the log.

    def contract(self, program):
        """The program's host contract, or None if it does not load."""
        ask = lambda op, request: parse(self.oracle.ask(op + "\t" + dump(request))).get("ok")
        self.oracle.ask("reset")
        if not program.graph:
            loaded = ask("load", {"source": program.text})
        else:
            graph = ask("graph_begin", {"entry": program.main})
            while graph and graph["pending"]:
                answers = [self.module_answer(program, p) for p in graph["pending"]]
                if not (answered := ask("graph_answer", {"graph": 1, "answers": answers})): return None
                graph = answered
            loaded = ask("graph_link", {"graph": 1})
        contract = loaded and ask("contract", {"program": loaded["program"]})
        return contract and contract["contract"]

    @staticmethod
    def module_answer(program, p):
        module = p["specifier"] if p["kind"] == "resolve" else p["module"]
        if module not in program.files: return {"ticket": p["ticket"], "failed": "no such module"}
        if p["kind"] == "resolve": return {"ticket": p["ticket"], "module": module}
        return {"ticket": p["ticket"], "origin": module + ".telos", "text": program.files[module]}

    # Loading.

    def load(self, rng, program, artifact=False):
        """Load it on both sides; the `ok` of the answer."""
        send = self.duel.send
        if artifact:
            path = self.compiled(program)
            if path: return send("load_artifact", "@" + path).get("ok")
        if program.graph: return self.graph(rng, program)
        name = rng.choice([{}, {"name": program.label}, {"name": rng.choice(STRINGS)}])
        return send("load", {"source": program.text, **name}).get("ok")

    def compiled(self, program):
        """The path of the program's artifact, among what is kept: a log names it."""
        telos = os.path.join(self.options.repo, "target/release/telos")
        if not os.path.exists(telos): return None
        with tempfile.TemporaryDirectory() as where:
            for module, text in program.files.items():
                path = os.path.join(where, module + ".telos")
                os.makedirs(os.path.dirname(path), exist_ok=True)
                open(path, "w", encoding="utf-8", newline="").write(text)
            out = os.path.join(where, "out.telosc")
            done = subprocess.run([telos, "compile", "--out", out, program.main + ".telos"], cwd=where, capture_output=True, timeout=60)
            return keep_artifact(self.options.keep, open(out, "rb").read()) if done.returncode == 0 else None

    def graph(self, rng, program, chaos=0.0):
        """Load a module graph, `chaos` of the answers refused or wrong; the `ok` of the link."""
        send, limit = self.duel.send, {}
        if rng.random() < chaos: limit = {"maxModules": rng.choice([0, 1, 2, 3, 4096])}
        begun = send("graph_begin", {"entry": rng.choice(STRINGS) if rng.random() < chaos / 4 else program.main, **limit})
        if "ok" not in begun: return None
        graph, pending = begun["ok"]["graph"], begun["ok"]["pending"]
        # A host may give a module any id.
        alias = {m: rng.choice([m, "x/" + m, rng.choice(sorted(program.files)), "std/list", "@" + m]) for m in program.files} if rng.random() < chaos / 2 else {}
        home = {}
        for _ in range(60):
            if not pending: break
            answers = []
            for p in rng.sample(pending, rng.randint(1, len(pending))):
                q = {**p, "module": home.get(p.get("module"), p.get("module"))}
                a = self.module_answer(program, q)
                if a.get("module") in alias:
                    home.setdefault(alias[a["module"]], a["module"])
                    a["module"] = alias[a["module"]]
                if "origin" in a and rng.random() < 0.2: a["origin"] = rng.choice(["https://x.test/a b.telos", *STRINGS])
                if rng.random() < chaos / 3: a = {"ticket": p["ticket"], rng.choice(["failed", "denied"]): rng.choice(["HTTP 404", *STRINGS])}
                answers.append(a)
            if rng.random() < chaos and answers:
                bad = rng.choice(answers)
                wrong = rng.choice([
                    {**bad, "ticket": rng.choice([0, 1, 99, -1, 2**32, "1"])}, {"ticket": bad["ticket"]}, {**bad, "failed": "both"}, bad,
                    {"ticket": bad["ticket"], "module": ""}, {"ticket": bad["ticket"], "module": "other"},
                    {"ticket": bad["ticket"], "origin": "o", "text": "fn main() { 1 }"}, {"ticket": bad["ticket"], "text": "x"}])
                send("graph_answer", {"graph": graph, "answers": rng.sample([*answers, wrong], len(answers) + 1)})
            if rng.random() < chaos / 6: send("graph_answer", garble(rng, {"graph": graph, "answers": answers}))
            if rng.random() < chaos / 12: break
            answered = send("graph_answer", {"graph": graph, "answers": answers})
            if "ok" not in answered:
                break
            pending = answered["ok"]["pending"]
        if rng.random() < chaos / 10: send("graph_drop", {"graph": graph})
        linked = send("graph_link", {"graph": graph}).get("ok")
        if rng.random() < chaos / 4: send(rng.choice(["graph_link", "graph_drop", "graph_answer"]), {"graph": graph, "answers": []})
        return linked

    # The modes.

    def transcript(self, rng, path):
        """A generator: one difference after another."""
        duel = self.duel
        for line in open(path, encoding="utf-8"):
            exchange = json.loads(line)
            op, request, expected = exchange["op"], exchange["request"], exchange["response"]
            if op == "load_artifact": request = "@" + keep_artifact(self.options.keep, bytes.fromhex(request))
            # The artifact transcript is the runtime-only build's, which has no `contract`.
            if op == "contract" and "artifact" in path: expected = None
            duel.difference = None
            duel.send(op, request, expected, go_on=True)
            if duel.difference: yield

    def runs(self, rng, program):
        duel, send = self.duel, self.duel.send
        contract = self.contract(program)
        loaded = self.load(rng, program, artifact=contract is not None and rng.random() < 0.2)
        if not loaded or not contract: return
        values, handle = Values(rng, contract, wide=False), loaded["program"]
        entries = [e for e in contract["entries"] if not e["params"]] or contract["entries"]
        if rng.random() < 0.3: entries = [e for e in contract["entries"] if not e["unsupported"]] or entries
        if not entries: return
        calm, live, ended, limited, spent, dropped = rng.random() < 0.6, {}, set(), set(), collections.defaultdict(list), False

        def start():
            e = rng.choice(entries)
            if rng.random() < 0.05: send("signature", {"program": handle, "entry": e["name"]})
            args = [values.some(values.of(p["type"])) for p in e["params"]]
            if rng.random() < 0.02: args.append({"t": "unit"})
            request = {"program": handle, "entry": e["name"], **({"args": args} if args or rng.random() < 0.2 else {})}
            if not e["requires"] and rng.random() < 0.3 or rng.random() < 0.02: return send("call", request)
            granted = [c for c in loaded["effects"] if rng.random() < 0.93]
            if rng.random() < 0.9: granted += [c for c in e["requires"] if c not in granted]
            if rng.random() < 0.02: granted.append(rng.choice(["Nope", "Iterate", "", granted[0] if granted else "é"]))
            rng.shuffle(granted)
            if rng.random() < 0.95: request["capabilities"] = granted
            if rng.random() < 0.1:
                names = {"maxFrames": [0, 1, 3, 10, 50, 1000], "maxScopes": [0, 1, 2, 5], "maxListItems": [0, 1, 3, 100]}
                limits = {k: rng.choice(names[k]) for k in rng.sample(sorted(names), rng.randint(1, 2))}
                if not self.options.no_limits: request["limits"] = limits
            if rng.random() < 0.02: request = garble(rng, request, keep=("limits",))
            begun = send("start", request)
            if "ok" in begun:
                live[begun["ok"]["execution"]] = None
                # Which operation is refused, in which words, or which limit is hit, depends on the
                # pauses of a budget: such executions get none, unless that is what is looked for.
                uneven = "limits" in request or set(granted) < set(loaded["effects"]) and not self.options.split_budgets
                if uneven or "capabilities" not in request: limited.add(begun["ok"]["execution"])

        def waiting(x):
            """The requests outstanding in execution `x`, asked of the reference alone."""
            if live[x] is None:
                live[x] = parse(duel.theirs.ask(f'outstanding\t{{"execution":{x}}}')).get("ok", {}).get("requests", [])
            return live[x]

        def token(x):
            """A token that is spent, foreign, unissued or malformed."""
            others = [t for y in spent for t in spent[y] if y != x] + [o["token"] for y in live if y != x for o in waiting(y)]
            kind = rng.random()
            if kind < 0.4 and spent[x]: return rng.choice(spent[x])
            if kind < 0.6 and others: return rng.choice(others)
            if kind < 0.8: return f"{x}:{len(spent[x]) + len(waiting(x)) + rng.randint(0, 9)}"
            return rng.choice(TOKENS)

        def answer(o):
            return values.answer(o["request"]["effect"], o["request"]["op"])

        def step(x):
            if rng.random() < 0.3 and x not in limited:
                budget = rng.choice([1, 1, 2, 3, 7, 20, 100, 1000])
                stepped = send("step*", {"execution": x, "budget": rng.choice([budget, str(budget)])})
                if "error" in stepped:
                    # What it withdrew in its last step, a later answer would report.
                    send("drop_execution", {"execution": x})
                    live.pop(x)
                    return
            else:
                odd = {"budget": rng.choice([0, "0", U64 - 1, str(U64 - 1), U64, "-1", "x", "", True, None, 1.5, "+18446744073709551615"])}
                stepped = send("step", {"execution": x, **(odd if rng.random() < 0.04 else {})})
            code = stepped.get("error", {}).get("code", "malformed-request")
            if code != "malformed-request" or stepped.get("ok", {}).get("status") in ("done", "cancelled"): ended.add(x)
            live[x] = None

        def complete(x, right=False):
            o = rng.choice(waiting(x))
            value = answer(o) if right else values.some(answer(o))
            request = {"execution": x, "token": o["token"], "answer": value}
            if "ok" in send("complete", garble(rng, request) if not right and rng.random() < 0.02 else request): spent[x].append(o["token"])
            live[x] = None

        def together(x):
            outs = waiting(x)
            batch = [{"token": o["token"], "answer": values.some(answer(o)) if rng.random() < 0.3 else answer(o)}
                     for o in rng.sample(outs, rng.randint(0 if rng.random() < 0.1 else min(1, len(outs)), len(outs)))]
            if rng.random() < 0.06: batch.insert(rng.randint(0, len(batch)), {"token": token(x), "answer": values.any()})
            if rng.random() < 0.03 and batch: batch.append(rng.choice(batch))
            if rng.random() < 0.02: batch.append(rng.choice([1, {}, {"token": "1:0"}, {"token": 1, "answer": {"t": "unit"}}, None]))
            if "ok" in send("complete_together", {"execution": x, "answers": batch}): spent[x] += [b["token"] for b in batch if isinstance(b, dict)]
            live[x] = None

        start()
        for _ in range(rng.randint(8, 50)):
            if not live and not dropped or not dropped and len(live) < 3 and rng.random() < 0.08: start()
            if not live: continue
            x, act = rng.choice(sorted(live)), rng.random()
            if x in ended and rng.random() < 0.6:
                send("drop_execution", {"execution": x})
                del live[x]
                continue
            if act < (0.75 if calm else 0.5):
                if not waiting(x) or rng.random() < 0.15: step(x)
                elif len(waiting(x)) > 1 and rng.random() < 0.3: together(x)
                else: complete(x)
                if rng.random() < 0.6 and x in live: step(x)
            elif act < 0.88: send(rng.choice(["pending", "outstanding", "outstanding"]), {"execution": x})
            elif act < 0.93:
                bad, op = token(x), rng.choice(["complete", "cancel"])
                send(op, {"execution": x, "token": bad, **({"answer": values.any()} if op == "complete" else {})})
                live[x] = None
            elif act < 0.96 and waiting(x):
                o = rng.choice(waiting(x))
                if "ok" in send("cancel", {"execution": x, "token": o["token"]}): spent[x].append(o["token"])
                live[x] = None
                if rng.random() < 0.8: step(x)
            elif act < 0.965: together(x)
            elif act < 0.975:
                send("abandon", {"execution": x})
                live[x] = None
            elif act < 0.985:
                send("drop_execution", {"execution": x})
                del live[x]
                if rng.random() < 0.3: send(rng.choice(["step", "outstanding", "drop_execution", "abandon"]), {"execution": x})
            elif act < 0.99: send("stats", {})
            elif act < 0.993 and len(live) > 1:
                dropped = "ok" in send("drop_program", {"program": handle})
            elif act < 0.997: send(rng.choice(["pending", "outstanding"]), garble(rng, {"execution": x}))
        for x in sorted(set(live) - ended):
            for _ in range(25 if rng.random() < 0.7 else 0):
                if waiting(x): complete(x, right=True)
                step(x)
                if x in ended or x not in live: break
        send("stats", {})

    def values(self, rng, label):
        send = self.duel.send
        for turn in range(12):
            program = typed_program(label, random.Random(f"{label} {turn}"))
            if contract := self.contract(program): break
        else: return
        loaded = self.load(rng, program, artifact=rng.random() < 0.15)
        if not loaded: return
        values, handle = Values(rng, contract), loaded["program"]
        pure = [e for e in contract["entries"] if not e["requires"]]
        asking = [e for e in contract["entries"] if e["requires"]]

        def value(make):
            kind = rng.random()
            return make() if kind < 0.5 else values.wrong(make()) if kind < 0.9 else values.wrong(values.wrong(make()))

        for _ in range(30):
            e = rng.choice(pure)
            request = {"program": handle, "entry": e["name"], "args": [value(lambda: values.of(p["type"])) for p in e["params"]]}
            kind = rng.random()
            if kind < 0.75: request = dump(request, ascii=rng.random() < 0.3)
            elif kind < 0.95: request = garble(rng, request)
            else:
                wrap = rng.choice([None, ('{"t":"variant","family":"Option","tag":"Some","fields":[', "]}"), ('{"t":"variant","family":"Result","tag":"Ok","fields":[', "]}"),
                                   ('{"t":"variant","named":"Tree","tag":"Node","fields":[{"t":"int","v":"1"},{"t":"list","items":[', "]}]}")])
                if wrap and "Tree" in wrap[0]:
                    n = (997 + rng.randint(-8, 8)) // 4
                    deep = wrap[0] * n + '{"t":"variant","named":"Tree","tag":"Leaf","fields":[]}' + wrap[1] * n
                    entry = "tree"
                else: deep, entry = deep_value(rng, wrap), rng.choice(["free", "f0"])
                request = f'{{"program":{handle},"entry":"{entry}","args":[{deep}]}}'
            send("call", request)
        if rng.random() < 0.3: send(rng.choice(["start", "signature", "contract", "drop_program", "drop_execution", "step", "frobnicate", "Load", "é'\"\x7f"]),
                                    garble(rng, rng.choice([{"program": handle, "entry": "f0", "entries": ["f0"]}, {"execution": 1}])))
        for e in rng.sample(asking, min(2, len(asking))):
            begun = send("start", {"program": handle, "entry": e["name"], "capabilities": ["Ask"]})
            if "ok" not in begun: continue
            x = begun["ok"]["execution"]
            stepped = send("step", {"execution": x}).get("ok", {})
            for turn in range(8):
                if "token" not in stepped: break
                make = lambda: values.answer("Ask", stepped["request"]["op"])
                request = {"execution": x, "token": stepped["token"], "answer": value(make) if turn < 7 else make()}
                if "ok" in send("complete", garble(rng, request) if rng.random() < 0.1 else request):
                    stepped = {}
            send("step", {"execution": x})

    def compile(self, rng, program, mutated):
        send = self.duel.send
        if mutated:
            files = dict(program.files)
            module = rng.choice(sorted(files))
            edit = rng.random()
            if edit < 0.2: text = mutate.completion_edit(rng, files[module])
            elif edit < 0.25: text = files[module][: rng.randrange(len(files[module]) + 1)]
            else: text = mutate.mutate(rng, files[module], words=rng.random() < 0.6)
            files[module] = text or ""
            program = Program(program.label, files, program.main)
        name = rng.choice([{}, {"name": program.label}, {"name": rng.choice(STRINGS)}])
        request = {"source": program.text, **name}
        ops = ["load", "check", "outline"]
        if rng.random() < 0.01: send(rng.choice(ops), garble(rng, request))
        if rng.random() < 0.02: send(*rng.choice([("std", {}), ("stats", {}), ("std", {"x": 1}), ("stats", "[]")]))
        for op in ops[:2]: loaded = send(op, request).get("ok") if op == "load" else (send(op, request), loaded)[1]
        if not mutated or rng.random() < 0.3: send("outline", request)
        if program.graph:
            loaded = self.graph(rng, program, chaos=0.5 * mutated if mutated or rng.random() < 0.6 else 0.5) or loaded
        if not loaded: return
        handle, functions = loaded["program"], loaded["functions"]
        send("contract", {"program": handle})
        if functions:
            some = rng.sample(functions, rng.randint(1, min(3, len(functions))))
            if rng.random() < 0.3: some.insert(rng.randint(0, len(some)), rng.choice(["nope", some[0], "", "Int"]))
            send("contract", {"program": handle, "entries": rng.choice([some, some, some, [], None, "main", [1]])})
            for f in rng.sample(functions, min(3, len(functions))): send("signature", {"program": handle, "entry": f})
        send("signature", {"program": handle, "entry": rng.choice(["nope", "", "é", "Wait"])})
        send("drop_program", {"program": handle})

    # One session.

    def session(self, item):
        """Run one item; its differences, its requests, and whether both sides failed alike."""
        mode, seed, what, *more = item
        rng, duel = random.Random(f"{mode} {seed} {what} {more}"), self.duel
        found, both = [], None
        duel.reset()
        try:
            if mode == "transcript":
                for _ in self.transcript(rng, what):
                    found.append(([*duel.log], *duel.difference))
            elif mode == "values": self.values(rng, f"values {seed} {what}")
            else:
                program = task_program(f"tasks {seed} {what}", rng, self.gen) if isinstance(what, int) else program_of(what, self.options.repo)
                getattr(self, mode)(rng, program, *more)
        except Over:
            a, b = duel.difference
            crashed = a[:1] == b[:1] == "!" and outcome("", a) == outcome("", b)
            if crashed or duel.slow and "!timeout" in (a, b): both = ([*duel.log], a, b)
            else: found.append(([*duel.log], a, b))
        return found, both


def keep_artifact(keep, data):
    path = os.path.join(keep, "artifacts", hashlib.sha256(data).hexdigest()[:16] + ".telosc")
    os.makedirs(os.path.dirname(path), exist_ok=True)
    if not os.path.exists(path):
        part = f"{path}.{os.getpid()}"
        open(part, "wb").write(data)
        os.replace(part, path)
    return path


# --- the run ----------------------------------------------------------------------------------------

worker = None


def set_up(options):
    global worker
    signal.signal(signal.SIGINT, signal.SIG_IGN)
    worker = Worker(options)


def work(numbered):
    number, item = numbered
    duel = worker.duel
    duel.ops.clear(), duel.outcomes.clear()
    label = item[2] if isinstance(item[2], int) else os.path.relpath(item[2], worker.options.repo)
    try:
        found, both = worker.session(item)
        # Reducing a transcript's differences beyond the first few would take long.
        ops, outcomes = dict(duel.ops), dict(duel.outcomes)
        found = [duel.reduce(*f) if i < 5 and not f[2].startswith("(recorded)") else f for i, f in enumerate(found)]
    except Exception as error:
        raise RuntimeError(f"in session {item}: {error!r}, after {duel.log[-1:]}") from error
    return number, f"{item[0]} seed {item[1]} {label}", found, both, ops, outcomes


def items(options):
    """Every session of the run."""
    files = [os.path.abspath(f) for f in options.files]
    runnable = files or sources(options.repo, ("examples", "test", "bench", "conformance"))
    everything = files or sources(options.repo)
    fixtures = os.path.join(options.repo, "crates/telos-wasm/tests/fixtures")
    for seed in range(options.first_seed, options.first_seed + options.seeds):
        if "transcript" in options.only and seed == options.first_seed:
            yield from (("transcript", seed, os.path.join(fixtures, f)) for f in ("protocol.jsonl", "artifact.jsonl"))
        if "runs" in options.only:
            yield from (("runs", seed, f) for f in runnable)
            yield from (("runs", seed, i) for i in range(0 if files else 2500))
        if "values" in options.only: yield from (("values", seed, i) for i in range(1000))
        if "compile" in options.only:
            if seed == options.first_seed: yield from (("compile", seed, f, False) for f in everything)
            yield from (("compile", seed, f, i) for i in range(1, 3) for f in everything)


def shown(a, b, width=300):
    """Where two answers part."""
    at = next((i for i, (x, y) in enumerate(zip(a, b)) if x != y), min(len(a), len(b)))
    cut = max(0, at - 80)
    part = lambda s: ("..." if cut else "") + s[cut: cut + width] + ("..." if len(s) > cut + width else "")
    return f"  differ at character {at}\n  ours      {part(a)}\n  reference {part(b)}"


def log_lines(log):
    return "".join(f"{op}\t{request}\n" for op, request in log)


def report(title, group, options):
    label, (log, a, b), path = group[0]
    print(f"\n=== {title}: {len(group)} time(s), first in {label}\n  {len(log)} request(s), {path}.log")
    for op, request in log[-6:]:
        print(f"    {op} {request[:160]}" + ("..." if len(request) > 160 else ""))
    print(shown(a, b))


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--bin", required=True)
    p.add_argument("--against", required=True)
    p.add_argument("--seeds", type=int, default=1)
    p.add_argument("--first-seed", type=int, default=1)
    p.add_argument("--jobs", type=int, default=os.cpu_count())
    p.add_argument("--only", default="")
    p.add_argument("--files", nargs="+", default=[], help="only these sources (modes runs and compile)")
    p.add_argument("--repo", default=os.path.dirname(os.path.dirname(TOOLS)))
    p.add_argument("--keep", default="/tmp/fuzz-session")
    p.add_argument("--show", type=int, default=12, help="groups of differences to print")
    p.add_argument("--timeout", type=float, default=10)
    p.add_argument("--memory", type=int, default=8, help="GB of address space a side may take, 0 for any")
    p.add_argument("--split-budgets", action="store_true")
    p.add_argument("--no-limits", action="store_true", help="set none: engines count frames and scopes differently")
    p.add_argument("--replay", metavar="LOG")
    options = p.parse_args()
    options.repo, options.keep = os.path.abspath(options.repo), os.path.abspath(options.keep)
    options.only = options.only.split(",") if options.only else ["runs", "compile"] if options.files else list(MODES)
    if unknown := set(options.only) - set(MODES): p.error(f"no mode {', '.join(sorted(unknown))}; the modes are {', '.join(MODES)}")
    os.makedirs(options.keep, exist_ok=True)
    if options.replay:
        log = [tuple(line.split("\t", 1)) for line in read(options.replay).split("\n") if line]
        found = Worker(options).duel.replay(log)
        if not found: print(f"{len(log)} requests, no difference")
        else: print(f"request {len(found[0])} of {len(log)}: {found[0][-1][0]} {found[0][-1][1][:300]}\n{shown(*found[1:], 3000)}")
        sys.exit(1 if found else 0)
    for name in os.listdir(options.keep):
        if name.endswith((".log", ".txt")): os.unlink(os.path.join(options.keep, name))
    began, todo = time.monotonic(), list(enumerate(items(options)))
    ops, outcomes, modes, groups, alike = (collections.Counter(), collections.Counter(), collections.Counter(),
                                           collections.defaultdict(list), collections.defaultdict(list))
    with multiprocessing.get_context("fork").Pool(options.jobs, set_up, (options,)) as pool:
        # A slow session must not hold back those after it, so small chunks; reported in order.
        for number, label, found, both, o, c in sorted(pool.imap_unordered(work, todo, 4), key=lambda r: r[0]):
            modes[label.split()[0]] += 1
            ops.update(o)
            outcomes.update(c)
            for i, one in enumerate(found + [both] * bool(both)):
                log, a, b = one
                op = log[-1][0]
                path = os.path.join(options.keep, f"{number}-{i}")
                open(path + ".log", "w", encoding="utf-8", newline="").write(log_lines(log))
                open(path + ".txt", "w", encoding="utf-8", newline="").write(f"{label}\n--- ours\n{a}\n--- reference\n{b}\n")
                where = alike if one is both else groups
                where[f"{op}: ours {outcome(op, a)}, reference {outcome(op, b.removeprefix('(recorded) '))}"].append((label, one, path))
    total = sum(len(g) for g in groups.values())
    print(f"sessions {sum(modes.values())} {dict(modes)}, requests {sum(ops.values())}, {time.monotonic() - began:.0f} s")
    print("ops:", ", ".join(f"{k} {n}" for k, n in ops.most_common()))
    print("the reference's answers:")
    for op, _ in ops.most_common():
        kinds = [(k[len(op) + 2:], n) for k, n in outcomes.most_common() if k.startswith(op + ": ")]
        print(f"  {op}: " + ", ".join(f"{k} {n}" for k, n in kinds))
    for title, group in sorted(groups.items(), key=lambda g: -len(g[1]))[: options.show]: report(title, group, options)
    for title, group in alike.items(): report("not compared, the reference fails or is slow too: " + title, group, options)
    print(f"\ndifferences {total} in {len(groups)} group(s), not compared {sum(map(len, alike.values()))}")
    sys.exit(1 if total else 0)


if __name__ == "__main__":
    main()
