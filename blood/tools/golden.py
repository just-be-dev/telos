#!/usr/bin/env -S python3 -I
"""Check what the port says about a fixed set of programs against golden/, without any Rust.

    blood build telos.golden.main --dev -o out/golden
    python3 -I tools/golden.py [GROUP...]            exit status 1 and a diff where anything changed; a program that is
                                                     not recorded yet is only listed
    python3 -I tools/golden.py --record [GROUP...]   write what the binary says now; review it with `git diff`
    python3 -I tools/golden.py --old BINARY          the whole difference to another build: for a digest that changed,
                                                     the text behind it
    python3 -I tools/golden.py --record --against-rust    write only what the Rust implementation says too

Programs: every .telos file of the repository, and golden/programs/, which holds those of the Rust tests (captured from
the parser while the tests ran), of their fixtures and of the docs. golden/expected/ has one file for each group:

    === NAME                              a program
    parse [DIGEST] DIGEST                 the tree as telos.dump.main prints it (not for a module with imports); the tree with
                                          every span, imports and tokens. An error is under `check`
    check: STATUS                         `telos check --types`: diagnostics, without the file's name, and types, `  NAME: TYPE`
    signatures DIGEST                     every field of the report's signatures and interfaces (as telos.dump_report.main)
    format same | DIGEST                  `telos fmt`; `same` when it is formatted already, nothing when it does not parse
    artifact vFORMAT BYTES DIGEST         `telos compile`, or its refusal when that says more than `check`
    contract DIGEST                       `telos inspect`, without its line "compatibility"
    bindings DIGEST...                    the files of `telos bind` for each target, or `refused`
    > COMMAND                             of tools/RUN-PROTOCOL.md or golden/session.blood, to the program read back from
                                          its artifact
    < EVENT

The commands come from the recording: --record keeps them, and makes some up for a program that has none: every entry,
with arguments and host answers of the declared types. `mutants` holds one line for each damaged copy of a program
(tools/mutate.py), `integers` one for each function of tools/fuzz_integers.py --limits.
"""
import argparse, collections, difflib, functools, glob, hashlib, json, os, re, selectors, subprocess, sys, tempfile, threading, time
from concurrent.futures import ThreadPoolExecutor

HERE = os.path.dirname(os.path.abspath(__file__))
BLOOD = os.path.dirname(HERE)
ROOT = os.path.dirname(BLOOD)
GOLDEN = os.path.join(BLOOD, "golden")
# One line for each diagnostic, as Rust prints it; the help below it is what tools/check_messages.py tries out.
os.environ["TELOS_AS_RUST"] = "1"
sys.path.insert(0, HERE)
from mutate import mutate

RUST = os.path.join(ROOT, "target/release/telos")
DUMP = os.path.join(ROOT, "target/release/examples/dump")
REF = os.path.join(HERE, "reference/run-ref/target/release/telos-run-ref")
MORE = os.path.join(HERE, "reference/golden-ref/target/release/golden-ref")
REPORT = os.path.join(HERE, "reference/check-ref/target/release/check-ref")
LIMIT = 60  # seconds for one answer
SHOWN = 250  # characters of a line that is kept whole
digest = lambda data: hashlib.sha256(data if isinstance(data, bytes) else data.encode()).hexdigest()[:12]


# --- programs ---------------------------------------------------------------------------------------------------

def read(path):
    with open(path, encoding="utf-8", newline="") as f: return f.read()


def write(path, text):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "w", encoding="utf-8", newline="") as f: f.write(text)


def saved(path):
    """The programs of a file of golden/programs: {name: {module: text}}. A `===` line starts a program and a `---` line
    a further module of it. Texts with characters an editor would change are one JSON string."""
    out, module = {}, None
    for line in read(path).split("\n")[1:]:
        if line.startswith("=== "): name, module = line[4:], "main"; out[name] = {module: []}
        elif line.startswith("--- "): module = line[4:]; out[name][module] = []
        elif module: out[name][module].append(line)
    plain = lambda ls: json.loads(ls[0][6:]) if ls[0].startswith("%json ") else "\n".join(ls[:-1])
    return {n: {m: plain(ls) for m, ls in ms.items()} for n, ms in out.items()}


def save(path, title, programs):
    """The inverse of `saved`."""
    odd = re.compile(r"^(=== |--- |%json )|[\x00-\x08\x0b-\x1f\x7f-\x9f\u2028\u2029\ufeff\ud800-\udfff]", re.M)
    out = title + "\n"
    for name, modules in programs.items():
        for m, text in modules.items():
            out += (f"=== {name}\n" if m == "main" else f"--- {m}\n") + ("%json " + json.dumps(text) if odd.search(text) else text + "\n") + "\n"
    # The text's last line break is not part of it.
    write(path, out.removesuffix("\n"))


def group_of(path):
    """The group of a program of the repository."""
    top = path.split("/")[0]
    if path.startswith("blood/check/corners/"): return "corners"
    if path.startswith("blood/differences/"): return "differences"
    return top if top in ("conformance", "examples", "std", "test") else "other"


def corpus(tmp):
    """{group: (directory, {name: path in it})}. Saved programs are written out under `tmp`."""
    groups = collections.defaultdict(lambda: (ROOT, {}))
    skip = {"target", "node_modules", "out", ".blood", "crates"}  # what the crates hold is saved
    for d, dirs, files in os.walk(ROOT):
        dirs[:] = sorted(x for x in dirs if x not in skip and x != ".git")
        for f in sorted(files):
            if f.endswith(".telos"):
                path = os.path.relpath(os.path.join(d, f), ROOT)
                groups[group_of(path)][1][path] = path
    for f in sorted(glob.glob(GOLDEN + "/programs/*.txt")):
        group = os.path.basename(f)[:-4]
        names = {}
        for name, modules in saved(f).items():
            whole = list(modules) == ["main"]
            for m, text in modules.items(): write(os.path.join(tmp, group, name + ("" if whole else "/" + m) + ".telos"), text)
            names[name] = os.path.join(group, name + ("" if whole else "/main") + ".telos")
        groups[group] = (tmp, names)
    return dict(groups)


class Dice:
    """What mutate.py needs of random.Random, the same in every version of Python."""
    def __init__(self, seed): self.state = int.from_bytes(hashlib.sha256(seed.encode()).digest()[:8], "big")
    def random(self):
        self.state = (self.state * 6364136223846793005 + 1442695040888963407) % 2**64
        return (self.state >> 32) / 2**32
    def choice(self, xs): return xs[int(self.random() * len(xs))]
    def randint(self, a, b): return a + int(self.random() * (b - a + 1))


# --- what a side says -------------------------------------------------------------------------------------------

class Blood:
    """One process of telos.golden.main, started again when it ends."""

    def __init__(self, binary, cwd): self.binary, self.cwd, self.process, self.buffer, self.limit = os.path.abspath(binary), cwd, None, b"", LIMIT

    def send(self, line):
        if not self.process:
            self.process, self.buffer = subprocess.Popen(["sh", "-c", 'ulimit -v 4000000; exec "$0"', self.binary], cwd=self.cwd, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL), b""
        try:
            self.process.stdin.write(line.encode() + b"\n")
            self.process.stdin.flush()
        except OSError: pass  # `section` says how it ended

    def stop(self):
        if self.process:
            self.process.kill()
            self.process.communicate()
            self.process = None

    def more(self):
        with selectors.DefaultSelector() as s:
            s.register(self.process.stdout, selectors.EVENT_READ)
            chunk = self.process.stdout.read1(1 << 20) if s.select(self.limit) else None
        if chunk: self.buffer += chunk
        else:
            if chunk == b"": self.process.wait()
            code = self.process.poll()
            self.stop()
            raise Lost("no answer in time" if code is None else f"crash: exit status {code}")

    def section(self):
        while b"\n" not in self.buffer: self.more()
        head, _, rest = self.buffer.partition(b"\n")
        name, size = head.split()
        while len(self.buffer) < len(head) + 1 + int(size): self.more()
        self.buffer, body = self.buffer[len(head) + 1 + int(size):], self.buffer[len(head) + 1:len(head) + 1 + int(size)]
        return name.decode(), body

    def program(self, path):
        self.send("= " + path)
        out = {}
        while True:
            try: name, body = self.section()
            except Lost as e: return out | {"lost": str(e)}
            if name == "end": return out
            out[name] = body if name in ("artifact", "tree") else body.decode()

    def batch(self, path, commands):
        """The events of many commands on one program, for commands and events that would not fit a pipe."""
        data = subprocess.run([self.binary], cwd=self.cwd, input="".join(l + "\n" for l in ["= " + path, *commands]).encode(), capture_output=True).stdout
        out, at = [], 0
        while at < len(data):
            end = data.index(b"\n", at)
            name, size = data[at:end].split()
            at = end + 1 + int(size)
            if name == b"event": out.append(event(data[end + 1:at].decode()))
        return out

    def ask(self, command):
        self.send(command)
        try: return self.section()[1].decode()
        except Lost as e: return str(e)


class Lost(Exception): pass


class Rust:
    """The same answers from the Rust binaries."""

    def __init__(self, cwd): self.cwd, self.sessions = cwd, {}

    def run(self, command, data=b""):
        # Some of the bugs of differences/checker.md take all the memory there is.
        command = ["sh", "-c", 'ulimit -v 2000000; ulimit -c 0; exec "$@"', "sh", *command]
        try: r = subprocess.run(command, cwd=self.cwd, input=data, capture_output=True, timeout=LIMIT)
        except subprocess.TimeoutExpired: return b"", "no answer in time", -1
        return r.stdout, r.stderr.decode(errors="replace"), r.returncode

    def program(self, path):
        self.stop()
        with open(os.path.join(self.cwd, path), "rb") as f: text = f.read()
        out = {"parse": self.run([DUMP], text + b"\0")[0].decode().removesuffix("\n"), "tree": self.run([MORE, "tree", path])[0].split(b"\n", 1)[1]}
        if out["parse"] in ("", "ok 0"): out["parse"] = "ok 0\n"
        shown, wrong, status = self.run([RUST, "fmt", path])
        out["format"] = shown.decode() if status == 0 else wrong
        shown, wrong, status = self.run([RUST, "check", "--types", path])
        if status not in (0, 1, 2): return out | {"lost": f"crash: exit status {status}"}
        out["check"] = shown.decode()
        signatures = self.run([REPORT, "dump", path])[0].decode()
        if signatures != "rejected before checking\n": out["signatures"] = signatures
        shown, wrong, status = self.run([RUST, "inspect", path])
        if out["check"].endswith(": verified\n"): out["contract"] = shown.decode() if status == 0 else "".join(l + "\n" for l in wrong.splitlines() if ": warning[" not in l)
        if out.get("contract", "").startswith("{"): out |= self.bindings(path, out["contract"])
        artifact, wrong, status = self.run([RUST, "compile", "--out", "-", path])
        if status: return out | {"refused": wrong}
        self.file = tempfile.NamedTemporaryFile(suffix=".telosc")
        self.file.write(artifact)
        self.file.flush()
        return out | {"artifact": artifact}

    def bindings(self, path, contract):
        if max(len(l) - len(l.lstrip(" ")) for l in contract.splitlines()) >= 40: return {}  # as `depth` in main.blood
        keep = ["--entry=" + e["name"] for e in json.loads(contract)["entries"] if not e["unsupported"]]
        out = {}
        for t in TARGETS if keep else []:
            with tempfile.TemporaryDirectory() as d:
                status = self.run([RUST, "bind", "--target", t, "--out", d, *keep, path])[2]
                files = sorted(os.path.relpath(os.path.join(at, f), d) for at, _, fs in os.walk(d) for f in fs if f != "telos-bind.json")
                out["bindings-" + t] = "\n".join(f"{f}\n{read(os.path.join(d, f))}" for f in files) if status == 0 else "internal" if status == 70 else "refused"
        return out

    def batch(self, path, commands):
        self.program(path)
        out = subprocess.run([REF, self.file.name], input="".join(l + "\n" for l in commands).encode(), capture_output=True).stdout
        return [event(l) for l in out.decode().splitlines()]

    def stop(self):
        for s in self.sessions.values(): s.stop()
        self.sessions = {}

    def ask(self, command):
        whole = command.startswith(HOSTED)
        if whole not in self.sessions: self.sessions[whole] = Lines([MORE, "run", self.file.name] if whole else [REF, self.file.name])
        return self.sessions[whole].ask(command)


HOSTED = ('{"begin"', '{"answer', '{"stop"')  # the commands of golden/session.blood


class Lines:
    """A process that answers a line with a line: telos-run-ref."""

    def __init__(self, command): self.command, self.process = command, None

    def stop(self):
        if self.process:
            self.process.kill()
            self.process.communicate()
        self.process = None

    def ask(self, line):
        if not self.process: self.process, self.buffer = subprocess.Popen(self.command, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL), b""
        self.process.stdin.write(line.encode() + b"\n")
        self.process.stdin.flush()
        with selectors.DefaultSelector() as s:
            s.register(self.process.stdout, selectors.EVENT_READ)
            while b"\n" not in self.buffer:
                chunk = self.process.stdout.read1(1 << 20) if s.select(LIMIT) else None
                if not chunk:
                    self.stop()
                    return "no answer in time" if chunk is None else "crash"
                self.buffer += chunk
        line, _, self.buffer = self.buffer.partition(b"\n")
        return line.decode()


# --- recordings -------------------------------------------------------------------------------------------------

def event(text):
    """An event in one spelling: keys in order, floats by value; a value the program returned, then what else the event
    says, then the value as Telos shows it."""
    def plain(v):
        if isinstance(v, dict): return {k: repr(float(x)) if k == "float" and isinstance(x, str) else plain(x) for k, x in sorted(v.items())}
        return [plain(x) for x in v] if isinstance(v, list) else v
    try: e = plain(json.loads(text))
    except ValueError: return text
    shown = lambda v: json.dumps(v, ensure_ascii=False, separators=(",", ":"))
    if "done" not in e: return shown(e)
    more = {k: v for k, v in e.items() if k not in ("done", "display")}
    return " ".join([shown(e["done"]), *([shown(more)] if more else []), json.dumps(e["display"], ensure_ascii=False)[1:-1]])


def short(line):
    return line if len(line) <= SHOWN else f"{line[:SHOWN * 3 // 4]}... {len(line)} characters {digest(line)}"


def few(lines, n, indent):
    """At most `n` of `lines`, and the digest of the others."""
    return lines if len(lines) <= n + 1 else [*lines[:n], f"{indent}and {len(lines) - n} more {digest(chr(10).join(lines[n:]))}"]


TARGETS = ("effect-ts", "outline", "typescript")
COMPATIBILITY = re.compile(r'^  "compatibility": .*\n', re.M)


def described(said, path, text):
    """The recording's lines for the sections `said`, before any command."""
    out = []
    own = lambda t: "".join(re.sub(r"^" + re.escape(path) + r"(?=:)", "", l) for l in t.splitlines(True))
    refused = "error[syntax]" in said.get("check", "") or "error[nesting-too-deep]" in said.get("check", "")
    parse, check, fmt = said.get("parse"), said.get("check"), said.get("format")
    if said.get("tree"): out.append(f"parse {digest(parse)} {digest(said['tree'])}" if parse.startswith("ok ") else f"parse {digest(said['tree'])}")
    elif parse and not refused: out.append(f"parse {parse}")
    if check is not None:
        *lines, status = own(check).splitlines() or [""]
        # What an imported module declares is recorded with that module.
        far = [l for l in lines if re.match(r"  [\w/]+\.", l)] if len(lines) > 20 else []
        near = [l for l in lines if l not in far]
        out += [f"check{status}"] + few([l for l in near if not l.startswith("  ")], 30, "") + few([l for l in near if l.startswith("  ")], 50, "  ")
        if far: out.append(f"  and {len(far)} imported {digest(chr(10).join(far))}")
    if "signatures" in said: out.append(f"signatures {digest(said['signatures'])}")
    if fmt == text: out.append("format same")
    elif fmt is not None and not (fmt.count("\n") == 1 and check is not None and fmt in check): out.append(f"format {own(fmt).rstrip()}" if f"{path}:" in fmt[:len(path) + 1] else f"format {digest(fmt)}")
    if "artifact" in said:
        a = said["artifact"]
        out.append(f"artifact v{int.from_bytes(a[8:12], 'little')} {len(a)} {digest(a)}")
    elif "refused" in said:
        # Rust and the port print what `check` does, without the types.
        same = "".join(l for l in (check or "").splitlines(True) if not l.startswith("  "))
        if said["refused"] != same: out += ["refused", *own(said["refused"]).splitlines()]
    if "contract" in said:
        c = said["contract"]
        out.append(f"contract {digest(COMPATIBILITY.sub('', c))}" if c.startswith("{") else f"contract {own(c).rstrip()}")
    made = [said["bindings-" + t] for t in TARGETS if "bindings-" + t in said]
    if made: out.append("bindings " + " ".join(m if m in ("refused", "internal") else digest(m) for m in made))
    for k in ("unloadable", "lost"):
        if k in said: out.append(f"{k} {said[k]}")
    return out


COMPACT = ("mutants", "integers")  # one line for each name


def compact(group, lines):
    """What is kept of the lines of a program."""
    return [digest("\n".join(lines))] if group == "mutants" else [l if l.startswith("> ") else short(l) for l in lines]


def alike(ours, theirs):
    """Whether two lines differ only in how they print a function (differences/embed.md: Rust in its debug form, and
    with it the whole value), or by Rust's inability to read some of its own contracts (differences/bind.md)."""
    if theirs == "bindings internal internal internal": return ours.startswith("bindings ")
    if not (ours.startswith("< ") and theirs.startswith("< ") and ("Opaque(" in theirs or "Closure" in theirs or 'opaque":"<' in theirs)): return False
    blank = lambda l: json.dumps(json.JSONDecoder(object_hook=lambda o: {"opaque": "?"} if "opaque" in o else o).raw_decode(l[2:])[0])
    try: return blank(ours) == blank(theirs)
    except ValueError: return False


def recording(path):
    """{name: lines} of a file of golden/expected."""
    out, lines = {}, None
    if not os.path.exists(path): return out
    if os.path.basename(path)[:-4] in COMPACT: return {n: [rest] for n, _, rest in (l.partition(" ") for l in read(path).splitlines()[1:])}
    for l in read(path).split("\n"):
        if l.startswith("=== "): lines = out[l[4:]] = []
        elif lines is not None: lines.append(l)
    for ls in out.values():
        while ls and not ls[-1]: ls.pop()
    return out


def value(term, families, k, depth=0):
    """The protocol's value number `k` of a type in a host contract, or None."""
    many = lambda ts: [value(t, families, k + i, depth + 1) for i, t in enumerate(ts)]
    kind = term["kind"]
    if depth > 4: return None
    if kind == "unit": return "unit"
    if kind in ("int", "fixed_int"): return {"int": str((3, 0, 1, 12)[k % 4])}
    if kind == "float": return {"float": ("1.5", "0.0", "-2.25")[k % 3]}
    if kind == "bool": return {"bool": k % 2 == 0}
    if kind == "string": return {"string": ("ab", "", "a \u00e9\n")[k % 3]}
    if kind == "range": return {"range": {"first": "1", "last": str(3 - k % 4)}}
    if kind in ("tuple", "list"):
        items = many(term["items"] if kind == "tuple" else [term["item"]] * (0 if k % 3 == 2 else 2))
        return None if None in items else {kind: items}
    if kind == "option":
        item = value(term["item"], families, k, depth + 1)
        return {"variant": {"family": "Option", "tag": "None", "fields": []}} if k % 3 == 1 else item and {"variant": {"family": "Option", "tag": "Some", "fields": [item]}}
    if kind == "result":
        if k % 3 == 1 and term["errors"]: return value({"kind": "error", "errors": term["errors"]}, families, k, depth + 1) and {"err": value({"kind": "error", "errors": term["errors"]}, families, k, depth + 1)}
        ok = value(term["ok"], families, k, depth + 1)
        return ok and {"ok": ok}
    name = term["errors"][k % len(term["errors"])] if kind == "error" and term["errors"] else term.get("ref")
    if kind == "error" and name in families["errors"]:
        fields = many([f["type"] for f in families["errors"][name]["fields"]])
        return None if None in fields else {"error": {"name": name, "fields": fields}}
    of = families["types"].get(name, {}) if kind == "named" and not term["args"] else {}
    if of.get("kind") == "alias": return value(of["target"], families, k, depth + 1)
    if of.get("kind") == "union":
        cases = of["alternatives"]
        case = cases[k % len(cases)]
        fields = many([f["type"] for f in case["fields"]])
        return None if None in fields else {"variant": {"family": name, "tag": case["name"], "fields": fields}}
    return None


def line_of(command): return json.dumps(command, ensure_ascii=False, separators=(",", ":"))


def loads(text):
    try: return json.loads(text)
    except ValueError: return {}  # no answer in time, or a crash


def scripts(side, path, contract):
    """Commands that call every entry a host can, chosen by what `side` answers. One that takes long is left out."""
    c = json.loads(contract)
    families = {k: c[k] for k in ("types", "errors", "effects")}
    out = []
    for e in c["entries"]:
        if e["unsupported"] and e["params"]: continue
        for k in range(3 if e["params"] else 1):
            args = [value(p["type"], families, k + i) for i, p in enumerate(e["params"])]
            if None in args: continue
            for way in range(1 if k else 2):
                command = {"call": e["name"], "args": args} | ({"grant": e["requires"]} if e["requires"] else {})
                script, steps = [line_of(command)], 0
                began = time.monotonic()
                said = loads(side.ask(script[0]))
                while "suspended" in said and steps < 5:
                    r, steps = said["suspended"], steps + 1
                    if way: script.append(line_of({"cancel": True}))
                    else:
                        answers = [o["answer"] for o in families["effects"].get(r["effect"], {}).get("operations", []) if o["name"] == r["op"]]
                        guess = [value(t, families, steps + k) for t in answers] + ["unit", {"int": str(steps)}, {"string": "s"}, {"bool": True}, {"ok": "unit"}, {"ok": {"int": "2"}}, {"list": []}]
                        for g in guess:
                            if g is None: continue
                            line = line_of({"resume": g})
                            said = loads(side.ask(line))
                            script.append(line)
                            if said.get("failed", {}).get("kind") != "host": break
                            script.pop()
                        else: break
                        continue
                    said = loads(side.ask(script[-1]))
                if not side.process: side.program(path)
                if time.monotonic() - began > 0.5: break
                out += script
                if steps == 0: break
    return out


def answer(side, commands):
    out = []
    for c in commands:
        e = side.ask(c)
        if e == "no answer in time": side.stop()
        out += ["> " + c, "< " + event(e)]
    return out


def examine(side, path, commands, make=False):
    """The recording's lines for one program."""
    text = read(os.path.join(side.cwd, path))
    said = side.program(path)
    lines = described(said, path, text)
    if "artifact" not in said or "unloadable" in said: return lines
    if not commands and make and said.get("contract", "").startswith("{"):
        side.limit = 1
        commands = scripts(side, path, said["contract"])
        side.limit = LIMIT
    return lines + answer(side, commands)


# --- groups -----------------------------------------------------------------------------------------------------

HEAD = "Recorded by tools/golden.py, which explains the format. Do not edit: --record writes it.\n"


def listed():
    """The programs on which the port differs from Rust on purpose: those of differences/checker/, those checker.md names,
    and the saved ones of golden/differs.txt, each with the entry of differences/ that explains it. A damaged copy of
    one may differ too."""
    text = read(BLOOD + "/differences/checker.md").split("## Programs of the corpus", 1)[1].split("\n## ", 1)[0]
    out = {os.path.relpath(f, ROOT) for f in glob.glob(BLOOD + "/differences/checker/*.telos")} | set(re.findall(r"^- `([^`]+)`", text, re.M))
    return out | {l.split(" ")[0] for l in read(GOLDEN + "/differs.txt").splitlines()}


class Run:
    """The answers of one implementation for whole groups."""

    def __init__(self, side, jobs): self.side, self.jobs, self.local = side, jobs, threading.local()

    def here(self, cwd):
        sides = self.local.__dict__.setdefault("sides", {})
        if cwd not in sides: sides[cwd] = self.side(cwd)
        return sides[cwd]

    def each(self, f, items):
        with ThreadPoolExecutor(self.jobs) as pool: return list(pool.map(f, items, chunksize=1))

    def programs(self, cwd, names, known, make):
        lines = self.each(lambda n: examine(self.here(cwd), names[n], [l[2:] for l in known.get(n, []) if l.startswith("> ")], make), names)
        return dict(zip(names, lines))

    def mutants(self, tmp, groups):
        """`NAME DIGEST` for damaged copies of the saved programs, which only change with a new recording."""
        jobs = [(os.path.join(tmp, p), n, k) for d, names in groups.values() if d == tmp for n, p in names.items() if n in p.split("/")[1] and p.count("/") == 1 for k in range(2)]
        folder = os.path.join(tmp, "mutants")
        os.makedirs(folder, exist_ok=True)

        def one(job):
            path, name, k = job
            text = mutate(Dice(f"{name} {k}"), read(path), words=k == 1)
            if text is None or "\0" in text: return None
            file = f"mutants/{name}-{k}.telos"
            write(os.path.join(tmp, file), text)
            side = self.here(tmp)
            said = side.program(file)
            return f"{name}-{k}", [l for l in described(said, file, text) if not l.startswith("contract")]
        return {n: ls for n, ls in filter(None, self.each(one, jobs)) if not (ls and ls[-1].startswith("lost "))}

    def integers(self, tmp):
        """One line for each function: its calls and the digest of their events."""
        import fuzz_integers
        text, calls = fuzz_integers.limit_calls()
        write(os.path.join(tmp, "limits.telos"), text)
        by = {}
        for c in calls: by.setdefault(c["call"], []).append(json.dumps(c))
        names, parts = list(by), self.jobs

        def one(k):
            mine = names[k::parts]
            events = iter(self.side(tmp).batch("limits.telos", [c for n in mine for c in by[n]]))
            return {n: [f"{len(by[n])} calls {digest(chr(10).join(next(events, 'no event') for _ in by[n]))}"] for n in mine}
        out = {}
        for part in self.each(one, range(parts)): out |= part
        return {n: out[n] for n in names}


def show(name, want, got, limit=60):
    lines = list(difflib.unified_diff(want, got, "recorded", "now", lineterm="", n=2))
    print(f"=== {name}\n" + "\n".join(lines[2:limit]) + ("\n..." if len(lines) > limit else ""))


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--record", action="store_true")
    p.add_argument("--against-rust", action="store_true")
    p.add_argument("--old", metavar="BINARY")
    p.add_argument("--binary", default=os.path.join(BLOOD, "out/golden"))
    p.add_argument("--jobs", type=int, default=os.cpu_count())
    p.add_argument("--limit", type=int, default=20, help="how many programs to show")
    p.add_argument("groups", nargs="*")
    a = p.parse_args()
    if not os.path.exists(a.binary): p.error(f"no {a.binary}: build it first, as above")
    began = time.monotonic()
    bad = collections.Counter()
    shown = 0

    def differ(name, want, got, what):
        nonlocal shown
        bad[what] += 1
        shown += 1
        if shown <= a.limit: show(f"{name} ({what})", want, got)
        elif shown == a.limit + 1: print("... more follow; --limit shows them")

    with tempfile.TemporaryDirectory() as tmp:
        groups = corpus(tmp)
        every = [*groups, "mutants", "integers"]
        for g in a.groups:
            if g not in every: p.error(f"no group {g}: {', '.join(every)}")
        ours = Run(functools.partial(Blood, a.binary), a.jobs)
        other = Run(functools.partial(Blood, a.old), a.jobs) if a.old else Run(Rust, a.jobs) if a.against_rust else None
        reasons, count = listed(), 0
        for g in a.groups or every:
            path = f"{GOLDEN}/expected/{g}.txt"
            known = recording(path)
            ask = lambda run, known, make=False: run.mutants(tmp, groups) if g == "mutants" else run.integers(tmp) if g == "integers" else run.programs(*groups[g], known, make)
            now = ask(ours, known, a.record)
            count += len(now)
            if other:
                then = ask(other, now)
                for n in list(now):
                    if len(then[n]) == len(now[n]) and all(x == y or a.against_rust and alike(x, y) for x, y in zip(now[n], then[n])):
                        if n in reasons and a.against_rust and g != "mutants": differ(n, [], [], "listed in differs.txt, and Rust says the same")
                    elif a.old: differ(n, then[n], now[n], "another build")
                    elif n not in reasons and not (g == "mutants" and n.rsplit("-", 1)[0] in reasons):
                        differ(n, then[n], now[n], "Rust")
                        if a.record: del now[n]  # what neither Rust nor differences/ vouches for is not recorded
            if a.old: continue
            kept = {n: compact(g, ls) for n, ls in now.items()}
            if a.record: write(path, HEAD + "".join(f"{n} {ls[0]}\n" if g in COMPACT else "\n".join([f"=== {n}", *ls, ""]) for n, ls in kept.items()))
            else:
                for n in {**known, **kept}:
                    if known.get(n) != kept.get(n): differ(n, known.get(n, []), now.get(n, []), "not recorded yet" if n not in known else "gone" if n not in now else "changed")
    print(f"{count} programs in {time.monotonic() - began:.0f} s" + "".join(f"; {n} {what}" for what, n in bad.items()))
    if bad and not a.record: print("If the change is right, run this with --record and review `git diff golden/`.")
    # A program that is only new breaks nothing: whoever adds one need not record it.
    sys.exit(1 if set(bad) - {"not recorded yet"} else 0)


if __name__ == "__main__": main()
