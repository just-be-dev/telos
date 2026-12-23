#!/usr/bin/env -S python3 -I
"""Runs the Telos conformance corpora against a runtime binary (tools/RUN-PROTOCOL.md).

Each case is compiled by the Rust `telos compile`, so only the runtime under --bin is on
trial, not the checker (unless --source). Expectations and judging follow conformance/src/runner.rs in spec
mode (`mise run conformance`): cases/ with spec/overrides.json applied, the splits in
spec/cases/, and extensions/cases/. The 12 programs in extensions/pending/ need a journal
host and are out of reach of this protocol.

  conformance.py [--bin out/telos-run] [ID-PREFIX...]
  conformance.py --source ...      give the binary under --bin the source itself: its own parser and
                                   checker are on trial too. A program it refuses as
                                   `unported: ...` counts as pending, its load included
  conformance.py --against REF     also compare code, message, span and display event by event
  conformance.py --sweep --against REF   call every argument-free pure entry of every program
                                   under test/, std/, examples/ and bench/ in both

Exit status: 0 when no normative item failed (with --strict: nor is pending), else 1.
"""
import argparse
import json
import math
import re
import selectors
import subprocess
import sys
import tempfile
from collections import Counter, defaultdict
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
INT = re.compile(r"-?(0|[1-9][0-9]*)\Z")
FLOAT = re.compile(r"-?(0|[1-9][0-9]*)(\.[0-9]+)?([eE][+-]?[0-9]+)?\Z")


class Malformed(Exception):
    pass


def canonical(v):
    """`v` in one spelling (floats by value); raises Malformed when it is not a fixture value."""
    if v == "unit":
        return v
    if not isinstance(v, dict) or len(v) != 1:
        raise Malformed(f"not a value: {json.dumps(v)}")
    ((tag, x),) = v.items()
    many = lambda xs: [canonical(i) for i in xs]
    if tag == "int" and isinstance(x, str) and INT.match(x):
        return v
    if tag == "float" and isinstance(x, str) and FLOAT.match(x) and math.isfinite(float(x)):
        return {tag: repr(float(x))}
    if tag == "bool" and isinstance(x, bool) or tag in ("string", "opaque") and isinstance(x, str):
        return v
    if tag in ("tuple", "list") and isinstance(x, list):
        return {tag: many(x)}
    if tag in ("ok", "err"):
        return {tag: canonical(x)}
    keys = {"range": {"first", "last"}, "error": {"name", "fields"}, "variant": {"family", "tag", "fields"}}.get(tag)
    if keys and isinstance(x, dict) and set(x) == keys:
        if tag == "range" and all(isinstance(n, str) and INT.match(n) for n in x.values()):
            return v
        if tag != "range" and isinstance(x["fields"], list) and all(isinstance(x[k], str) for k in keys - {"fields"}):
            return {tag: {**x, "fields": many(x["fields"])}}
    raise Malformed(f"not a value: {json.dumps(v)}")


def request(r):
    if set(r) != {"effect", "op", "args"}:
        raise Malformed(f"not a request: {json.dumps(r)}")
    return {**r, "args": [canonical(a) for a in r["args"]]}


class Runner:
    """One telos-run process for one artifact, restarted when it dies."""

    def __init__(self, binary, artifact, timeout):
        self.command, self.timeout = [str(binary), str(artifact)], timeout
        self.process = None

    def start(self):
        self.process = subprocess.Popen(self.command, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        self.buffer = b""

    def stop(self):
        if self.process:
            self.process.kill()
            self.process.communicate()
            self.process = None

    def ask(self, command):
        """The event for `command`, or {"crash": why} / {"timeout": seconds}."""
        if self.process is None:
            self.start()
        p = self.process
        try:
            p.stdin.write(json.dumps(command).encode() + b"\n")
            p.stdin.flush()
        except (BrokenPipeError, OSError):
            pass  # what it said before it died is still in stdout
        with selectors.DefaultSelector() as sel:
            sel.register(p.stdout, selectors.EVENT_READ)
            while b"\n" not in self.buffer:
                if not sel.select(self.timeout):
                    self.stop()
                    return {"timeout": self.timeout}
                chunk = p.stdout.read1(1 << 16)
                if not chunk:
                    _, err = p.communicate()
                    self.process = None
                    return {"crash": f"exit {p.returncode}: {err.decode(errors='replace').strip()[-300:]}"}
                self.buffer += chunk
        line, self.buffer = self.buffer.split(b"\n", 1)
        try:
            event = json.loads(line)
        except ValueError:
            self.stop()
            return {"crash": f"not a JSON event: {line[:200]!r}"}
        if "refused" in event:
            self.stop()
        return event


class Pending(Exception):
    pass


class Judge:
    def __init__(self, source, informative):
        self.source, self.informative = source, informative

    def loc(self, span):
        """The 1-based line and scalar column of a span's start; null for another module's."""
        if span is None or span[0] > len(self.source):
            return None
        at = span[0]
        while at > 0 and at < len(self.source) and self.source[at] & 0xC0 == 0x80:
            at -= 1
        line_start = self.source.rfind(b"\n", 0, at) + 1
        return {"line": self.source.count(b"\n", 0, at) + 1, "col": len(self.source[line_start:at].decode()) + 1}

    def outcome(self, event):
        """An event as the case format's outcome, informative fields included."""
        if "unsupported" in event:
            raise Pending(event["unsupported"])
        if "done" in event:
            return {"value": canonical(event["done"]), "display": event.get("display")}
        if "failed" in event:
            f = event["failed"]
            return {"failure": {"kind": f.get("kind", "runtime"), "loc": self.loc(f.get("span")), "message": f.get("message")}}
        if "suspended" in event:
            return {"pending": request(event["suspended"])}
        return event  # cancelled, crash, timeout, refused or noise: compared as it is

    def strip(self, outcome, reference):
        """Without informative fields, or (--informative) without those `reference` lacks."""
        out = json.loads(json.dumps(outcome))
        for holder, ref, key in ((out, reference, "display"), (out.get("failure"), reference.get("failure", {}), "message")):
            if isinstance(holder, dict) and not (self.informative and isinstance(ref, dict) and ref.get(key) is not None):
                holder.pop(key, None)
        return out

    def expected(self, e):
        return {**e, "value": canonical(e["value"])} if "value" in e else {"pending": request(e["pending"])} if "pending" in e else e

    def differ(self, what, expected, observed):
        expected = self.expected(expected)
        e, o = self.strip(expected, expected), self.strip(observed, expected)
        return [] if e == o else [f"{what}: expected {json.dumps(e, ensure_ascii=False)}, observed {json.dumps(o, ensure_ascii=False)}"]

    def run(self, ask, run):
        """The mismatches of one run (Judge::try_run)."""
        command = {"call": run["entry"], "args": run["args"]}
        if run["mode"] == "start":
            command["grant"] = run.get("capabilities") or []
        now = self.outcome(ask(command))
        out = []
        for j, step in enumerate(run.get("script") or []):
            if "reuse" in step:
                command = {"reuse": step["reuse"]}
                if step["reuse"] == "resume":
                    command["resume"] = step.get("answer", "unit")
                got = self.outcome(ask(command))
                out += self.differ(f"script[{j}].expect", {"failure": step["expect"]}, got)
                continue
            if "pending" not in now:
                return out + [f"script[{j}].request: expected {json.dumps(step['request'])}, the execution ended with {json.dumps(now, ensure_ascii=False)}"]
            if now["pending"] != request(step["request"]):
                out.append(f"script[{j}].request: expected {json.dumps(request(step['request']))}, observed {json.dumps(now['pending'])}")
            if "resume" in step:
                now = self.outcome(ask({"resume": step["resume"]}))
            else:
                now = self.outcome(ask({"cancel": True}))
                if "pending" in now:
                    now = {"failure": {"kind": "host", "loc": None, "message": "cleanup after the cancel waits on the host"}}
                elif "value" in now:
                    now = {"failure": {"kind": "host", "loc": None, "message": "the execution returned after being cancelled"}}
        return out + self.differ("expect", run["expect"], now)


def load_cases(root):
    """Every case of the three corpora in spec mode, and how many runs the overrides displace."""
    conformance = root / "conformance"
    cases, displaced = [], 0
    overrides = defaultdict(list)
    for o in json.loads((conformance / "spec/overrides.json").read_text())["overrides"]:
        overrides[o["case"]].append(o)
    for corpus, directory in (("core", "cases"), ("core", "spec/cases"), ("extensions", "extensions/cases")):
        for path in sorted((conformance / directory).rglob("*.json")):
            case = json.loads(path.read_text())
            case["id"] = path.relative_to(conformance / directory).with_suffix("").as_posix()
            case["corpus"], case["dir"] = corpus, path.parent
            for o in overrides.pop(case["id"], []) if corpus == "core" else []:
                if "load" in o:  # the spec's expectation is normative whatever the case's tier
                    case["load"], case["load_tier"] = o["load"], "normative"
                if "runs" in o:
                    displaced += len(case["runs"])
                    case["runs"], case["signatures"] = [], None
            cases.append(case)
    assert not overrides, f"overrides of unknown cases: {list(overrides)}"
    return cases, displaced


def probe(binary, source):
    """What `binary` says of a source without running anything: (it loads, the refusal)."""
    run = subprocess.run([binary, source], input=b"", capture_output=True, timeout=60)
    if run.returncode == 0 and not run.stdout:
        return True, ""
    try:
        return False, json.loads(run.stdout.splitlines()[0])["refused"]
    except (IndexError, ValueError, KeyError):
        return False, f"crash: exit {run.returncode}: {run.stderr.decode(errors='replace').strip()[-300:]}"


def compile_case(telos, case, tmp):
    """The case's source, and its artifact or None when the Rust compiler `telos` refuses it or is not asked."""
    source = case["dir"] / case["source"]
    out = tmp / case["corpus"] / (case["id"].replace("/", "__") + ".telosc")
    out.parent.mkdir(exist_ok=True)
    if "modules" in case:
        # The CLI resolves an import by path, so lay the graph out by logical path.
        graph = out.with_suffix(".d")
        for logical, file in {"main": case["source"], **case["modules"]}.items():
            target = graph / (logical + ".telos")
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_bytes((case["dir"] / file).read_bytes())
        source = graph / "main.telos"
    if telos is None:
        return source, None, ""
    run = subprocess.run([telos, "compile", "--out", out, source], capture_output=True, text=True, timeout=60)
    return source, (out if run.returncode == 0 else None), run.stderr


class Recorder:
    """Asks a runner, keeping what was said for a second binary."""

    def __init__(self, runner):
        self.runner, self.log = runner, []

    def __call__(self, command):
        event = self.runner.ask(command)
        self.log.append((command, event))
        return event


def same(event, theirs):
    """Whether two events agree in every field; floats by value, `display` only if given."""
    def norm(e):
        e = {k: v for k, v in e.items() if k != "display" or "display" in event}
        return {**e, "done": canonical(e["done"])} if "done" in e else e
    try:
        return norm(event) == norm(theirs)
    except Malformed:
        return False


def replay(log, reference):
    """The events of `log` the reference answers differently, all fields compared."""
    out = []
    for command, event in log:
        theirs = reference.ask(command)
        if "unsupported" in event and "unsupported" in theirs:
            continue
        if not same(event, theirs):
            out.append((command, event, theirs))
    return out


def run_case(args, case, tmp):
    # From source and with nothing to compare, no Rust is needed.
    path, artifact, error = compile_case(args.telos_bin if args.against or not args.source else None, case, tmp)
    loaded, unported = artifact, None
    if args.source:
        good, error = probe(args.bin, path)
        loaded = path if good else None
        unported = error if error.startswith("unported: ") else None
    items = [("load", "", case.get("load_tier", case["tier"]), [] if (case["load"] == "ok") == (loaded is not None) else [f"expected {case['load']}, compile said {error.strip()[-300:] or 'ok'}"], unported)]
    source = (case["dir"] / case["source"]).read_bytes()
    judge, diffs = Judge(source, args.informative), []
    runner = Runner(args.bin, loaded, args.timeout)
    reference = Runner(args.against, artifact, args.timeout) if args.against else None
    todo = [("signature", name, case["tier"], sig) for name, sig in (case.get("signatures") or {}).items()]
    todo += [("run", run["name"], run.get("tier", case["tier"]), run) for run in case["runs"]]
    for kind, name, tier, expected in todo:
        if loaded is None:
            items.append((kind, name, tier, ["the program did not compile"], unported))
            continue
        ask, mismatches, pending = Recorder(runner), [], None
        try:
            if kind == "run":
                mismatches = judge.run(ask, expected)
            else:
                event = ask({"signature": name})
                if "unsupported" in event:
                    raise Pending(event["unsupported"])
                if event.get("signature") != expected:
                    mismatches = [f"expected {json.dumps(expected)}, observed {json.dumps(event)}"]
        except Pending as p:
            pending = str(p)
        except (Malformed, KeyError, TypeError, AttributeError) as e:
            mismatches = [f"malformed event: {type(e).__name__} {e}"]
        items.append((kind, name, tier, mismatches, pending))
        if reference:
            diffs += [(f"{case['id']} {name}", *d) for d in replay(ask.log, reference)]
    runner.stop()
    if reference:
        reference.stop()
    return case, items, diffs


def sweep_file(args, path, tmp):
    """Calls every entry of `path` that takes no argument and needs no effect in both binaries."""
    out = tmp / (path.relative_to(args.telos).as_posix().replace("/", "__") + "c")
    if subprocess.run([args.telos_bin, "compile", "--out", out, path], capture_output=True, timeout=60).returncode:
        return None
    contract = subprocess.run([args.telos_bin, "inspect", path], capture_output=True, text=True, timeout=60)
    if contract.returncode:
        return None
    if args.source and probe(args.bin, path)[1].startswith("unported: "):
        return "unported"
    ours, theirs, rows = Runner(args.bin, path if args.source else out, args.timeout), Runner(args.against, out, args.timeout), []
    for entry in json.loads(contract.stdout)["entries"]:
        if entry["params"] or entry.get("requirements") or entry.get("effects") or entry.get("requires"):
            continue
        command = {"call": entry["name"], "args": []}
        event, wanted = ours.ask(command), theirs.ask(command)
        rows.append((f"{path.relative_to(args.telos)} {entry['name']}", command, event, wanted))
    ours.stop()
    theirs.stop()
    return rows


def show(event):
    text = json.dumps(event, ensure_ascii=False)
    return text if len(text) < 400 else text[:400] + "..."


def summarize_differences(diffs, limit):
    for where, command, event, theirs in diffs[:limit]:
        print(f"  DIFFERS {where}\n    {show(command)}\n    ours: {show(event)}\n    ref:  {show(theirs)}")
    if len(diffs) > limit:
        print(f"  ... and {len(diffs) - limit} more")


def sweep(args, tmp):
    paths = [p for d in ("test", "std", "examples", "bench") for p in sorted((args.telos / d).rglob("*.telos")) if "node_modules" not in p.parts]
    paths = [p for p in paths if not args.ids or any(p.relative_to(args.telos).as_posix().startswith(i) for i in args.ids)]
    with ThreadPoolExecutor(args.jobs) as pool:
        files = [r for r in pool.map(lambda p: sweep_file(args, p, tmp), paths) if r is not None]
    unported = files.count("unported")
    files = [r for r in files if r != "unported"]
    rows = [row for r in files for row in r]
    if args.source:
        print(f"sweep: {unported} more programs are unported")
    agree = [r for r in rows if same(r[2], r[3])]
    other = [r for r in rows if not same(r[2], r[3])]
    unsupported = Counter(r[2]["unsupported"] for r in other if "unsupported" in r[2])
    diffs = [r for r in other if "unsupported" not in r[2]]
    print(f"sweep: {len(files)} programs, {len(rows)} entries; same event as the reference: {len(agree)}; different: {len(diffs)}; unsupported: {sum(unsupported.values())}")
    print("  reference events:", dict(Counter(k for r in rows for k in r[3] if k != "display")))
    summarize_differences(diffs, args.limit)
    for why, n in unsupported.most_common(20):
        print(f"  {n:5} unsupported: {why}")
    return 1 if diffs or unsupported else 0


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("ids", nargs="*", help="only cases whose id starts with one of these (--sweep: paths)")
    ap.add_argument("--bin", type=Path, default=Path("out/telos-run"), help="default: out/telos-run in the current directory")
    ap.add_argument("--telos", type=Path, default=REPO, help="the Telos checkout with a release build")
    ap.add_argument("--against", type=Path, help="a second binary whose events must be identical")
    ap.add_argument("--source", action="store_true", help="the binary reads the source, not a Rust-made artifact")
    ap.add_argument("--sweep", action="store_true")
    ap.add_argument("--informative", action="store_true", help="also compare message and display")
    ap.add_argument("--strict", action="store_true", help="pending normative items fail too")
    ap.add_argument("--timeout", type=float, default=20, help="seconds for one command")
    ap.add_argument("--jobs", type=int, default=2)
    ap.add_argument("--limit", type=int, default=40, help="how many failures to print")
    ap.add_argument("--json", type=Path, help="write every item here")
    args = ap.parse_args()
    args.telos_bin = args.telos / "target/release/telos"
    if not args.bin.exists():
        sys.exit(f"no runtime binary at {args.bin}")
    if args.sweep and not args.against:
        ap.error("--sweep needs --against")
    with tempfile.TemporaryDirectory() as tmp:
        if args.sweep:
            return sweep(args, Path(tmp))
        cases, displaced = load_cases(args.telos)
        cases = [c for c in cases if not args.ids or any(c["id"].startswith(i) for i in args.ids)]
        with ThreadPoolExecutor(args.jobs) as pool:
            reports = list(pool.map(lambda c: run_case(args, c, Path(tmp)), cases))
    tally, why, failures, rows = Counter(), Counter(), [], []
    for case, items, _ in reports:
        for kind, name, tier, mismatches, pending in items:
            verdict = "pending" if pending is not None else "fail" if mismatches else "pass"
            tally[case["corpus"], kind, tier, verdict] += 1
            rows.append({"corpus": case["corpus"], "case": case["id"], "kind": kind, "name": name, "tier": tier, "verdict": verdict, "detail": mismatches or pending})
            if pending is not None:
                why[pending] += 1
            elif mismatches:
                failures.append((case["id"], kind, name, tier, mismatches))
    for case_id, kind, name, tier, mismatches in failures[: args.limit]:
        print(f"FAIL {case_id}: {kind} {name}{' (legacy)' if tier == 'legacy' else ''}")
        for m in mismatches:
            print(f"  {m[:700]}")
    if len(failures) > args.limit:
        print(f"... and {len(failures) - args.limit} more failures")
    for reason, n in why.most_common(30):
        print(f"{n:5} pending: {reason}")
    print(f"cases: {len(cases)}; reference runs the spec overrides move to a split or drop: {displaced if not args.ids else 'n/a'}")
    print(f"{'':12}{'item':12}{'tier':12}{'pass':>6}{'fail':>6}{'pending':>9}")
    for corpus in ("core", "extensions"):
        for kind in ("load", "signature", "run"):
            for tier in ("normative", "legacy"):
                counts = [tally[corpus, kind, tier, v] for v in ("pass", "fail", "pending")]
                if any(counts):
                    print(f"{corpus:12}{kind:12}{tier:12}{counts[0]:6}{counts[1]:6}{counts[2]:9}")
    if args.against:
        diffs = [d for _, _, ds in reports for d in ds]
        print(f"events that differ from {args.against.name} (all fields): {len(diffs)}")
        summarize_differences(diffs, args.limit)
    if args.json:
        args.json.write_text(json.dumps(rows, indent=1, ensure_ascii=False))
    normative = lambda v: sum(n for (_, _, tier, verdict), n in tally.items() if tier == "normative" and verdict == v)
    return 1 if normative("fail") or (args.strict and (normative("pending") or not cases)) else 0


sys.exit(main())
