#!/usr/bin/env -S python3 -I
"""Parity of the command `telos-conformance` between the Blood port and Rust: stdout, stderr and exit status.

Parts: `spec` and `extensions` run the shipped corpora with every flag and area, `arguments` runs sequences of
flags, `corpora` missing and damaged ones, `planted` copies with wrong expectations.

  blood build telos.conformance.main -o out/telos-conformance
  cargo build --release -p telos-conformance
  tools/parity_conformance_command.py [--mutants N] [--seed S] [PART ...]

A known difference (differences/conformance-command.md) is not skipped: the script works out from Rust's output what
Blood has to print, and compares that.
"""
import argparse
import copy
import itertools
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

sys.path.insert(0, str(Path(__file__).resolve().parent))
from parity_conformance_run import gap, plant, rendering  # noqa: E402

HERE = Path(__file__).resolve().parent.parent
CORPUS = HERE.parent / "conformance"
CORE, SPEC, EXTENSIONS = CORPUS / "cases", CORPUS / "spec", CORPUS / "extensions"
RUST_USAGE = """usage: telos-conformance [--strict] [--informative] [--quiet] [--cases DIR]
                         [--spec | --both] [--spec-dir DIR]
"""
BLOOD_USAGE = """usage: telos-conformance [--strict] [--informative] [--quiet] [--artifacts] [--cases DIR]
                         [--spec] [--spec-dir DIR]
"""
NO_BOTH = "--both is not supported: only spec mode exists here (--spec, the default)\n"
VALUED = ("--cases", "--spec-dir", "--feature")
EXTENDING = ("--extensions", "--feature", "--positive", "--negative", "--list-features")
SHAPE = re.compile(r"^(malformed corpus: .*?): .* at line \d+ column \d+$")


def flags(args):
    """The flags of `args` in order, without the words that are values of another."""
    out, words = [], iter(a for a in args if a != "--artifacts")
    for w in words:
        if w.startswith("-"):
            out.append(w)
        if w in VALUED:
            next(words, None)
    return out


def variant(root, changes):
    """The shipped corpora at `root`, unchanged parts linked. `changes`: path -> bytes, or None to leave it out."""
    root.parent.mkdir(parents=True, exist_ok=True)
    root.symlink_to(CORPUS)
    for path, text in changes.items():
        for below in reversed(Path(path).parents):
            folder = root / below
            origin = folder.resolve() if folder.is_symlink() else None
            if origin:
                folder.unlink()
            folder.mkdir(exist_ok=True)
            for p in origin.iterdir() if origin else ():
                (folder / p.name).symlink_to(p)
        (root / path).unlink(missing_ok=True)
        if text is not None:
            (root / path).write_bytes(text)


def index_of(root):
    try:
        return json.loads((root / "index.json").read_text())
    except (OSError, ValueError):
        return {"bullets": []}


class Report:
    """A text report of the extension corpus, taken apart."""

    def __init__(self, text):
        at = re.search(r"^\d+ cases$", text, re.M).start()
        self.blocks, self.divergences, self.tail = {}, "", text[at:].splitlines()
        head, _, legacy = text[:at].partition("\nlegacy divergences ")
        self.divergences = f"\nlegacy divergences {legacy}" if legacy else head[-1:]
        name = None
        for line in (head if legacy else head[:-1]).splitlines(keepends=True):
            if re.match(r"(ok  |FAIL|pend) \S", line):
                name = line[5:-1]
                self.blocks[name] = ""
            self.blocks[name] += line

    def scenarios(self):
        return {m[2]: m[1] for m in (re.match(r"  host (\w+) +(\S+): ", line) for line in self.tail) if m}

    def programs(self):
        """Each listed program, and whether it has host checks."""
        return {m[1]: "[host checks: " in line for line in self.tail if (m := re.match(r"  \S+ +pending/(\S+): ", line))}


class Checks:
    def __init__(self, args):
        self.args, self.bad, self.same, self.known, self.statuses = args, 0, Counter(), Counter(), {}
        shipped = [EXTENSIONS / "cases" / f"{i}.json" for b in index_of(EXTENSIONS)["bullets"] for i in b["positive"] + b["negative"]]
        self.gaps = {str(p.relative_to(EXTENSIONS / "cases").with_suffix("")) for p in shipped if gap(p, json.loads(p.read_text()))}
        report = json.loads(self.run(args.bin, ["--extensions", "--json"])[1])
        # What the host side does not do yet: scenario -> what Blood says about it.
        self.waiting = {f"{c['program']}#{c['scenario']}": c["detail"] for c in report["host_checks"] if re.match("host lacks hook |no host adapter$", c["detail"])}

    def run(self, binary, args, cwd=CORPUS.parent):
        try:
            done = subprocess.run([binary, *map(str, args)], capture_output=True, cwd=cwd, timeout=self.args.timeout)
            return done.returncode, done.stdout.decode(errors="replace"), done.stderr.decode(errors="replace")
        except subprocess.TimeoutExpired:
            return "timeout", "", ""

    # --- what Blood has to print, from what Rust prints ---------------------------------------------

    def expected(self, args, rust, blood, cwd):
        """The result Blood owes for `args`, and the known differences that went into it."""
        seen, (status, out, err) = flags(args), rust
        known = []
        if "--both" in seen:
            # Refused where it stands, unless something before it is.
            before = self.run(self.args.rust, args[: args.index("--both")], cwd)
            if before[0] == 2 and not re.match("--(spec and|json applies)|malformed|unknown feature", before[2]):
                status, out, err = before
            else:
                status, out, err = 2, "", NO_BOTH + RUST_USAGE + err[len(err):] + "".join(self.usage_end())
            known.append("--both is refused")
        if status == 2 and RUST_USAGE in err:
            err = err.replace(RUST_USAGE, BLOOD_USAGE).replace("--spec and --both apply to", "--spec applies to")
            known.append("usage text")
        if status == 2 and err.startswith("malformed corpus: "):
            lines, ours = err.splitlines(), blood[2].splitlines()
            for i, (a, b) in enumerate(zip(lines, ours)):
                m = SHAPE.match(a)
                if m and a != b and b.startswith(f"{m[1]}: "):
                    lines[i] = b
                    known.append("a file's shape is described in other words")
            err = "".join(f"{line}\n" for line in lines)
        if "--spec" in seen and blood[0] == 2 and blood != (status, out, err):
            # Rules for overrides that Rust does not enforce: what is left without them has to be what Rust says.
            lines = blood[2].removeprefix("malformed corpus: ").splitlines()
            left = [line for line in lines if not self.unenforced(args, line)]
            if len(left) < len(lines) and (err == "malformed corpus: " + "".join(f"{line}\n" for line in left) if left else status in (0, 1)):
                status, out, err = blood
                known.append("an override that Rust lets pass is refused (conformance-index.md)")
        if status in (0, 1) and any(f in seen for f in EXTENDING) and "--list-features" not in seen:
            quiet = "--quiet" in seen and "--json" not in seen
            full = self.run(self.args.rust, [a for a in args if a != "--quiet"], cwd)[1] if quiet else out
            status, out = (self.as_json if "--json" in seen else self.as_text)(args, seen, out, full, blood[1], known)
        if status in (0, 1) and out != blood[1]:
            ours, theirs = blood[1].splitlines(), out.splitlines()
            if len(ours) == len(theirs) and all(a == b or rendering(a, b) for a, b in zip(ours, theirs)):
                out = blood[1]
                known.append("a value holding a function is shown differently (embed.md)")
        return (status, out, err), known

    def unenforced(self, args, line):
        """Whether the files show that this message is about an override that lacks what its basis is about."""
        case_id, _, rule = line.partition(": ")
        root, spec_dir = self.directory(args, "--cases", CORE), self.directory(args, "--spec-dir", SPEC)
        file = next((f for f in (root / f"{case_id}.json", spec_dir / f"cases/{case_id}.json") if f.is_file()), None)
        if not file:
            return False
        case = json.loads(file.read_text())
        if rule.startswith("its load equals the reference's"):
            ours = [o["load"] for o in json.loads((spec_dir / "overrides.json").read_text())["overrides"] if o["case"] == case_id and "load" in o]
            bare = [{k: v for k, v in x["failure"].items() if k != "message"} for x in (*ours, case["load"]) if x != "ok"]
            return ours[0] != case["load"] and len(bare) == 2 and bare[0] == bare[1]
        return (rule.startswith("completion turns") and case["load"] != "ok" or rule.startswith("static ownership") and "check" not in case
                or rule.startswith("discarded result") and not any(d["severity"] == "warning" for d in case["check"]["diagnostics"]))

    @staticmethod
    def directory(args, flag, default):
        words = [a for a in args if a != "--artifacts"]
        return Path(words[len(words) - 1 - words[::-1].index(flag) + 1]) if flag in words else default

    def usage_end(self):
        usage = self.run(self.args.rust, ["--help"])[2]
        assert usage.startswith(RUST_USAGE)
        return usage[len(RUST_USAGE):]

    def features(self, args):
        return {i: b["id"] for b in index_of(self.directory(args, "--cases", EXTENSIONS))["bullets"] for i in b["positive"] + b["negative"]}

    def passes(self, strict, failed, pending, cases, scenarios, programs):
        """The verdict line, from the counts, the state of each scenario and the programs with host checks."""
        if failed:
            return "FAIL (normative mismatches)"
        if "fail" in scenarios.values():
            return "FAIL (host checks)"
        whole = all(checked and self.program(p, scenarios) == "pass" for p, checked in programs.items())
        if strict and (pending or not (cases or scenarios) or not whole):
            return "FAIL (strict: normative items or pending programs remain, or no case was selected)"
        return "PASS"

    @staticmethod
    def program(name, scenarios):
        states = [s for k, s in scenarios.items() if k.split("#")[0] == name]
        return "fail" if "fail" in states else "pass" if states and "pending" not in states else "pending"

    def as_text(self, args, seen, text, full, blood, known):
        rust, whole, ours = Report(text), Report(full), Report(blood)
        features = self.features(args)
        moved, runs = Counter(), 0
        for case in self.gaps:
            theirs, block = rust.blocks.pop(case, ""), ours.blocks.get(case, "")
            if block:
                rust.blocks[case] = block
            if block != theirs:
                a, b = (re.findall(r"^     (\S.*):$", x, re.M) for x in (theirs, block))
                moved[features[case]] += len(b) - len(a)
                runs += sum(s.startswith("run ") for s in b) - sum(s.startswith("run ") for s in a)
                known.append("a case needs the sized integers")
        scenarios = whole.scenarios()
        waiting = {k for k in scenarios if k in self.waiting}
        for k in waiting:
            scenarios[k] = "pending"
        if waiting:
            known.append("host scenarios are pending")
        counts, tail = Counter(scenarios.values()), []

        def move(line, n):
            return re.sub(r"(\d+) pass, (\d+) fail", lambda m: f"{int(m[1]) - n} pass, {int(m[2]) + n} fail", line, count=1)

        for line in rust.tail[:-1]:
            if line.startswith("runs: "):
                line = move(line, runs)
            elif line.startswith("all items: "):
                line = move(line, sum(moved.values()))
                failed, pending = map(int, re.match(r"all items: normative \d+ pass, (\d+) fail, (\d+) pending", line).groups())
            elif m := re.match(r"  (\S+) +\d+ cases: ", line):
                line = move(line, moved[m[1]])
            elif line.startswith("host checks "):
                line = f"host checks (scenarios of pending programs): {counts['pass']} pass, {counts['fail']} fail, {counts['pending']} pending"
            elif m := re.match(r"  host (\w+) +(\S+): ", line):
                if m[2] in waiting:
                    if "--quiet" in seen:
                        continue
                    line = f"  host pending {m[2]}: {self.waiting[m[2]]}"
            elif m := re.match(r"(  \S+ +pending/(\S+): .* \[host checks: )\w+\]$", line):
                line = f"{m[1]}{self.program(m[2], scenarios)}]"
            tail.append(line)
        cases = int(rust.tail[0].split()[0])
        tail.append(self.passes("--strict" in seen, failed, pending, cases, scenarios, whole.programs()))
        out = "".join(rust.blocks[c] for c in sorted(rust.blocks)) + rust.divergences + "".join(f"{line}\n" for line in tail)
        return 0 if tail[-1] == "PASS" else 1, out

    def as_json(self, args, seen, text, full, blood, known):
        def encode(v):
            return json.dumps(v, indent=2, ensure_ascii=False) + "\n"

        v, ours = json.loads(text), json.loads(blood)
        assert encode(v) == text, "serde_json's layout is not understood"
        states = {c["id"]: c["state"] for c in ours["cases"]}
        for c in v["cases"]:
            if c["id"] in self.gaps and states.get(c["id"], c["state"]) != c["state"]:
                c["state"] = states[c["id"]]
                known.append("a case needs the sized integers")
        scenarios = {}
        for c in v["host_checks"]:
            key = f"{c['program']}#{c['scenario']}"
            if key in self.waiting:
                c.update(state="pending", detail=self.waiting[key])
                known.append("host scenarios are pending")
            scenarios[key] = c["state"]
        for p in v["pending_programs"]:
            p["state"] = self.program(p["id"], scenarios)
        found = [c["state"] for c in v["cases"]]
        passes = self.passes("--strict" in seen, "fail" in found, "pending" in found, len(found), scenarios, {p["id"]: p["host_checked"] for p in v["pending_programs"]}) == "PASS"
        v["verdict"] = "pass" if passes else "fail"
        return 0 if passes else 1, encode(v)

    # --- comparing ---------------------------------------------------------------------------------

    def compare(self, part, args, cwd=CORPUS.parent, theirs=None):
        """Run both on `args`; Rust on `theirs` when it needs other arguments for the same. Returns Blood's result."""
        args = [str(a) for a in args]
        theirs = [str(a) for a in theirs or args]
        rust, blood = self.run(self.args.rust, theirs, cwd), self.run(self.args.bin, args, cwd)
        try:
            want, known = self.expected(theirs, rust, blood, cwd)
        except (AttributeError, KeyError, ValueError, AssertionError) as e:
            want, known = (f"not understood: {e!r}", "", ""), []
        if want == blood and blood[0] != "timeout":
            self.same[part] += 1
            self.known.update(set(known))
            self.statuses.setdefault(part, Counter())[blood[0]] += 1
            return blood
        self.bad += 1
        if self.bad <= self.args.show:
            print(f"DIFFERS {part}: {' '.join(args)}")
            for what, a, b in zip(("status", "stdout", "stderr"), want, blood):
                if a != b:
                    lines = zip(*(f"{x}".splitlines() + ["(end)"] for x in (a, b)))
                    x, y = next((p for p in lines if p[0] != p[1]), ("...", "..."))
                    print(f"    {what}: expected {x[:300]!r}, Blood {y[:300]!r}")
        return blood

    def all(self, part, jobs):
        """Two at a time: each job runs one process at once."""
        with ThreadPoolExecutor(2) as pool:
            return list(pool.map(lambda job: self.compare(part, *job), jobs))


# --- the parts ---------------------------------------------------------------------------------------


def subsets(words):
    return [list(c) for n in range(len(words) + 1) for c in itertools.combinations(words, n)]


def areas(root):
    return sorted(f"{p.name}/" for p in root.iterdir() if p.is_dir())


def spec(checks, rng):
    prefixes = [[]] + [[a] for a in areas(CORE)] + [["calls/pipes"], ["checker/", "effects/handlers/"], ["nowhere/"], [""]]
    jobs = [(["--spec", *o, *p],) for o in subsets(["--strict", "--informative", "--quiet", "--artifacts"]) for p in prefixes]
    # Spec mode without being asked for, and another corpus as it is written.
    jobs += [([*o, *p], CORPUS.parent, ["--spec", *o, *p]) for o in ([], ["--strict", "--quiet"]) for p in prefixes]
    jobs += [(["--spec-dir", SPEC, "--cases", CORE], CORPUS.parent, ["--spec", "--spec-dir", SPEC, "--cases", CORE])]
    jobs += [([*o, "--cases", d, *p],) for o in subsets(["--strict", "--informative", "--quiet"]) for p in ([], ["machines/"], ["nowhere/"]) for d in (CORE, SPEC / "cases", EXTENSIONS / "cases/modules")]
    checks.all("spec", jobs)


def extensions(checks, rng):
    features = [b["id"] for b in index_of(EXTENSIONS)["bullets"]]
    shows = [[], ["--quiet"], ["--json"]]
    polarities = [[], ["--positive"], ["--negative"]]
    jobs = [(["--feature", f, *p, *s, *(["--strict"] if (n + m) % 2 else [])],) for f in features for n, p in enumerate(polarities) for m, s in enumerate(shows)]
    jobs += [(["--extensions", *o, *s, *p],) for o in subsets(["--strict", "--informative", "--artifacts"]) for s in shows for p in ([], ["interpolation/", "integers/"])]
    prefixes = [[a] for a in areas(EXTENSIONS / "cases")] + [["durability/"], ["durability/replay#D2"], ["durability/replay#", "data/range"], ["durability/#D2"], ["ownership/state"], ["nowhere/"], [""], ["#"]]
    jobs += [(["--extensions", *s, "--strict", *p],) for p in prefixes for s in shows]
    jobs += [(["--feature", "ranges", "--feature", "numerics", "--feature", "ranges", *s],) for s in shows] + [(["--feature", "numerics", *s, "numerics/integer", "data/"],) for s in shows]
    jobs += [(["--list-features", *o],) for o in ([], ["--strict", "--quiet"], ["--json"], ["--feature", "no-such"], ["data/"], ["--negative"])]
    checks.all("extensions", jobs)


def arguments(checks, rng):
    """Every one and two of these after a prefix that selects nothing, and random longer sequences."""
    words = ["--strict", "--quiet", "--json", "--extensions", "--feature", "--positive", "--negative", "--list-features", "--cases", "--spec", "--both", "--spec-dir", "--artifacts",
             "--help", "-h", "--frobnicate", "-", "--", "--Spec", "--cases=x", "nowhere/", "ranges", ""]
    lines = [[], *([w] for w in words), *(list(p) for p in itertools.product(words, repeat=2))]
    lines += [[rng.choice(words) for _ in range(rng.randint(3, 7))] for _ in range(500)]
    jobs = []
    for line in lines:
        args = ["nowhere/", *line]
        seen = flags(args)
        # Without --spec the core corpus runs in spec mode, unless --cases alone names one.
        plain = not any(f in seen for f in (*EXTENDING, "--spec", "--both")) and ("--spec-dir" in seen or "--cases" not in seen)
        jobs.append((args, CORPUS.parent, ["--spec", *args] if plain else args))
    checks.all("arguments", jobs)


def corpora(checks, rng, tmp):
    """Corpora that are missing, damaged or named in unusual ways."""
    case = json.loads((CORE / "calls/pipes.json").read_text())
    encoded = json.dumps(case).encode()
    damage = {
        "no-source": json.dumps({**case, "source": "nowhere.telos"}).encode(), "source-is-dir": json.dumps({**case, "source": "."}).encode(), "not-json": b"{", "empty": b"", "not-utf8": b'"\xff"', "deleted": None,
        "format": encoded.replace(b"conformance/1", b"conformance/2"), "no-title": json.dumps({k: v for k, v in case.items() if k != "title"}).encode(), "unknown-key": json.dumps({**case, "x": 1}).encode(),
        "no-entry": json.dumps({**case, "runs": [{**case["runs"][0], "entry": 1}]}).encode(), "call-with-script": json.dumps({**case, "runs": [{**case["runs"][0], "mode": "call", "script": []}]}).encode(),
    }
    index = index_of(EXTENSIONS)
    changes = {f"case-{name}": {"cases/calls/pipes.json": text, "extensions/cases/data/range-loops.json": text} for name, text in damage.items()}
    changes["two-cases"] = {"cases/calls/pipes.json": damage["not-json"], "cases/checker/arity.json": damage["no-source"], "extensions/cases/data/range-loops.json": damage["format"], "extensions/cases/modules/wildcard.json": damage["no-title"]}
    changes["a-source"] = {"cases/calls/pipes.telos": b"\xff", "extensions/cases/data/range-loops.telos": None}
    changes["new-files"] = {"cases/calls/.json": b"{", "cases/calls/notes.txt": b"", "extensions/cases/data/.json": b"", "extensions/pending/.telos": b"\xff"}
    changes["unlisted"] = {"extensions/pending/new/x.telos": b"", "extensions/cases/new/x.json": (EXTENSIONS / "cases/data/range-loops.json").read_bytes(), "extensions/cases/new/range-loops.telos": (EXTENSIONS / "cases/data/range-loops.telos").read_bytes()}
    for name, text in {"not-json": b"[", "deleted": None, "not-utf8": b"\xff", "empty-object": b"{}"}.items():
        changes[f"tables-{name}"] = {"spec/overrides.json": text, "extensions/index.json": text}
    overrides = json.loads((SPEC / "overrides.json").read_text())
    for i in (0, 7, 20):
        overrides["overrides"][i].update(cite=[], reason="")
    twice = copy.deepcopy(index)
    twice["bullets"][0]["positive"] += twice["bullets"][0]["negative"][:2] + ["no/such"]
    twice["bullets"][-1]["pending"] = [{"id": "no/program", "needs": "spec-decision", "gap": ""}]
    changes["tables-broken"] = {"spec/overrides.json": json.dumps(overrides).encode(), "extensions/index.json": json.dumps(twice).encode()}
    jobs = []
    for name, change in changes.items():
        root = tmp / name
        variant(root, change)
        jobs += [(["--spec", "--cases", root / "cases", "--spec-dir", root / "spec"],), (["--cases", root / "cases", "--quiet"],), (["--cases", root / "cases", "aliases/", "--quiet"],)]
        jobs += [(["--extensions", "--cases", root / "extensions", *o],) for o in (["--quiet"], ["--list-features"], ["--json", "data/"], ["--feature", "no-such"])]
    links = tmp / "links"
    links.mkdir()
    (links / "whole").symlink_to(CORPUS)
    (links / "x.json").mkdir()
    (links / "x.json/dangling.json").symlink_to("nowhere")
    (links / "file").write_text("")
    for d in ("nowhere", "", ".", "file", "file/", "x.json", "whole/cases", "whole/cases/", "./whole//cases", "whole/../whole/cases", links / "whole/cases", "whole/spec"):
        jobs += [([*o, "--cases", d, "calls/"], links) for o in ([], ["--spec", "--spec-dir", SPEC], ["--extensions"])] + [(["--spec", "--cases", CORE, "--spec-dir", d, "calls/"], links)]
    for d in ("whole/extensions", "whole/extensions/", "whole/extensions/.", "whole/planned"):
        jobs += [(["--cases", d, *o, "data/range"], links) for o in (["--extensions"], ["--json", "--strict", "--extensions"], ["--list-features"])]
    checks.all("corpora", jobs)


def wrong(rng, corpus, wanted):
    """`wanted` copies of cases below `corpus` with mistakes: (folder, name, case)."""
    cases = [(p, json.loads(p.read_text())) for p in sorted(corpus.rglob("*.json"))]
    cases = [(p, c) for p, c in cases if not gap(p, c)]
    n = 0
    while n < wanted:
        path, case = rng.choice(cases)
        case, done = copy.deepcopy(case), 0
        for _ in range(9):
            try:
                made = plant(rng, case, (path.parent / case["source"]).read_text())
            except (IndexError, ValueError):
                continue
            # Text means another source: tools/parity_conformance_run.py does those.
            done += made is not None and made[1] is None
            if done and rng.random() < 0.7:
                break
        if done:
            yield path.parent.relative_to(corpus), f"{path.stem}.m{n}", case
            n += 1


def usable(checks, root, planted):
    """Compare how a corpus with malformed cases is refused, then take those out."""
    refused = checks.compare("planted", ["--cases", root, "--quiet"])
    for case in {line.split(": ")[1] for line in refused[2].splitlines() if line.startswith("malformed corpus: ")}:
        (root / f"{case}.json").unlink()
        planted.pop(case, None)
    return len(planted)


def planted(checks, rng, tmp):
    """Copies with a mistake beside the shipped cases, which both have to judge; then mistakes in the shipped cases
    themselves, which the overrides may refuse."""
    shows = [["--strict"], ["--informative"], ["--quiet"], ["--informative", "--artifacts"]]
    total, failing = Counter(), Counter()
    half = checks.args.mutants // 2

    root = tmp / "planted/cases"
    shutil.copytree(CORE, root)
    made = {}
    for folder, name, case in wrong(rng, CORE, half):
        made[f"{folder}/{name}"] = case
        (root / folder / f"{name}.json").write_text(json.dumps(case, ensure_ascii=False))
    total["core"] = usable(checks, root, made)
    results = checks.all("planted", [([*o, *suite, "--cases", root, *p],) for suite in (["--spec"], []) for o in shows for p in ([], *([a] for a in areas(CORE)))])
    failing["core"] = len(set(re.findall(r"^FAIL (\S+\.m\d+)$", "".join(r[1] for r in results), re.M)))

    root = tmp / "planted/extensions"
    shutil.copytree(EXTENSIONS, root)
    index, made = index_of(EXTENSIONS), {}
    listed = {i: b for b in index["bullets"] for i in b["positive"] + b["negative"]}
    for folder, name, case in wrong(rng, EXTENSIONS / "cases", half):
        rejected = case["load"] != "ok"
        if rejected:
            case["load"] = {"failure": {"kind": case["load"]["failure"]["kind"], "loc": None}}
            case["runs"] = []
        elif not case["runs"]:
            continue
        (root / "cases" / folder / f"{name}.json").write_text(json.dumps(case, ensure_ascii=False))
        made[f"{folder}/{name}"] = "negative" if rejected else "positive"
    total["extensions"] = usable(checks, root / "cases", made)
    for case, polarity in made.items():
        listed[case.rsplit(".m", 1)[0]][polarity].append(case)
    (root / "index.json").write_text(json.dumps(index, ensure_ascii=False))
    options = [[], *([f] for f in ("--positive", "--negative"))]
    results = checks.all("planted", [(["--extensions", *o, *s, *p, "--cases", root],) for s in (*shows, ["--json"], ["--json", "--informative"]) for o in options for p in ([], ["modules/", "data/"])])
    failing["extensions"] = len(set(re.findall(r"^FAIL (\S+\.m\d+)$", "".join(r[1] for r in results), re.M)))

    jobs = []
    sources = {"cases": CORE, "spec/cases": SPEC / "cases"}
    for n in range(checks.args.mutants // 4):
        changes = {}
        for _ in range(rng.randint(1, 3)):
            below = rng.choice(list(sources))
            folder, name, case = next(wrong(rng, sources[below], 1))
            changes[f"{below}/{folder}/{name.rsplit('.m', 1)[0]}.json"] = json.dumps(case, ensure_ascii=False).encode()
        variant(tmp / f"place{n}", changes)
        jobs.append((["--spec", rng.choice(["--quiet", "--strict", "--informative"]), "--cases", tmp / f"place{n}/cases", "--spec-dir", tmp / f"place{n}/spec"],))
    ends = Counter(r[0] for r in checks.all("planted", jobs))
    print(f"planted beside the shipped cases: {dict(total)}, of which failing: {dict(failing)}")
    print(f"planted in the shipped cases: {len(jobs)} corpora, exit statuses {dict(ends)}")


PARTS = {"spec": spec, "extensions": extensions, "arguments": arguments, "corpora": corpora, "planted": planted}


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("parts", nargs="*", metavar="PART", help=f"which of {', '.join(PARTS)} (all by default)")
    ap.add_argument("--bin", default=HERE / "out/telos-conformance")
    ap.add_argument("--rust", default=Path(os.environ.get("CARGO_TARGET_DIR", HERE.parent / "target")) / "release/telos-conformance")
    ap.add_argument("--mutants", type=int, default=800, help="how many wrong expectations to plant")
    ap.add_argument("--seed", type=int, default=20261223)
    ap.add_argument("--timeout", type=float, default=60, help="seconds for one run")
    ap.add_argument("--show", type=int, default=10, help="how many differences to print")
    args = ap.parse_args()
    if unknown := set(args.parts) - set(PARTS):
        ap.error(f"no part {', '.join(unknown)}")
    args.bin, args.rust = Path(args.bin).resolve(), Path(args.rust).resolve()
    checks = Checks(args)
    print(f"cases that may differ for the sized integers: {len(checks.gaps)}; host scenarios Blood does not run: {len(checks.waiting)}")
    with tempfile.TemporaryDirectory() as tmp:
        for name in args.parts or PARTS:
            before = checks.bad
            PARTS[name](checks, random.Random(f"{args.seed} {name}"), *([Path(tmp)] if name in ("corpora", "planted") else []))
            print(f"{name}: {checks.same[name]} runs the same (exit statuses {dict(checks.statuses.get(name, {}))}), {checks.bad - before} different")
    for what, n in sorted(checks.known.items()):
        print(f"known, as worked out from Rust's output: {what}: {n} runs")
    print(f"{checks.bad} differences")
    sys.exit(1 if checks.bad else 0)


if __name__ == "__main__":
    main()
