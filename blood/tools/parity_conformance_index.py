#!/usr/bin/env -S python3 -I
"""Parity of spec mode's overrides, the extension index and the host checks with the Rust reference.

Both sides read the shipped files and thousands of mutated copies of overrides.json, index.json
and the cases and sources they name. They must agree on every message of the validations, on the
corpus spec mode makes of an accepted set, its ledger and the tier of every item, on every
selection, on the reports of a made-up host and on the catalogue.

  blood build telos.conformance_index.main -o out/conformance_index
  (cd tools/reference/conformance-ref && CARGO_TARGET_DIR=... cargo build --release)
  tools/parity_conformance_index.py [--reference .../release/index] [--mutants N] [--seed S] [--rules]
"""
import argparse
import copy
import json
import os
import random
import re
import subprocess
import sys
import tempfile
from collections import Counter
from pathlib import Path

HERE = Path(__file__).resolve().parent.parent
CORPUS = Path(__file__).resolve().parents[2] / "conformance"
BASES = "load-time-typing completion discarded-result ambiguity installation-failure generic-completion static-ownership".split()
MARKERS = ["Cannot tell which effect's operation", "it propagates to the function that installs it", "x has a generic type here", "other"]
JUNK = [None, True, 0, "", "ok", "x", [], {}, ["a"], {"split": []}, {"failure": {"kind": "host", "loc": None}}]


def mirror(src, dst, changes):
    """`src` at `dst`, unchanged parts linked. `changes`: path below it -> bytes, or None to leave it out."""
    if not changes:
        dst.parent.mkdir(parents=True, exist_ok=True)
        dst.symlink_to(src)
        return
    dst.mkdir(parents=True, exist_ok=True)
    for name in {p.name for p in src.iterdir()} | {c.split("/")[0] for c in changes}:
        if name in changes:
            if changes[name] is not None:
                (dst / name).write_bytes(changes[name])
            continue
        below = {c[len(name) + 1:]: x for c, x in changes.items() if c.startswith(f"{name}/")}
        if below and not (src / name).exists():
            for c, x in below.items():
                (dst / name / c).parent.mkdir(parents=True, exist_ok=True)
                (dst / name / c).write_bytes(x or b"")
        else:
            mirror(src / name, dst / name, below)


def encode(v):
    return json.dumps(v, ensure_ascii=False, indent=1).encode()


def failure(rng, locs):
    out = {"kind": rng.choice(["runtime"] * 8 + ["syntax", "host"]), "loc": rng.choice(locs + [None])}
    if rng.random() < 0.2:
        out["message"] = "m"
    return {"failure": out}


def edit_reports(rng, check, locs):
    """One change to a checker report."""
    ds = check["diagnostics"]
    kind = rng.choice(["status", "drop", "add", "code", "severity", "loc", "message", "types", "swap"])
    if kind == "status":
        check["status"] = rng.choice(["verified", "incomplete", "rejected"])
    elif kind == "types":
        check["types"] = {"f": "Int"} if rng.random() < 0.6 else {}
    elif kind == "add" or not ds:
        ds.insert(rng.randint(0, len(ds)), {"code": rng.choice(["capture", "affine", "ambiguous", "arity"]), "severity": rng.choice(["error", "warning", "incomplete"]),
                                            "loc": rng.choice(locs + [None]), "message": rng.choice(MARKERS)})
    elif kind == "drop":
        ds.pop(rng.randrange(len(ds)))
    elif kind == "swap":
        rng.shuffle(ds)
    else:
        d = rng.choice(ds)
        value = {"code": ["capture", "affine", "ambiguous", "arity"], "severity": ["error", "warning", "incomplete"], "loc": locs + [None], "message": MARKERS}[kind]
        d[kind] = rng.choice(value)


def places(v, at=()):
    if isinstance(v, (dict, list)):
        for k, x in v.items() if isinstance(v, dict) else enumerate(v):
            yield v, k, at + (k,)
            yield from places(x, at + (k,))


def junk(rng, v):
    """A change that often breaks the shape."""
    holder, k, _ = rng.choice(list(places(v)))
    if isinstance(holder, dict) and rng.random() < 0.5:
        x = holder.pop(k)
        if rng.random() < 0.5:
            holder[k + "x"] = x
    else:
        holder[k] = copy.deepcopy(rng.choice(JUNK))


class Spec:
    """A mutated core corpus, split fixtures and overrides."""

    def __init__(self, shipped):
        self.shipped = shipped
        self.core, self.spec, self.overrides = {}, {}, copy.deepcopy(shipped["overrides"])

    def case(self, id):
        """The changes, the directory prefix and the parsed case of `id`, core or split."""
        changes, top = (self.spec, "cases/") if id in self.shipped["splits"] else (self.core, "")
        key = f"{top}{id}.json"
        text = changes.get(key) or (self.shipped["splits"].get(id) or self.shipped["core"][id])
        return changes, top, json.loads(text)

    def put(self, id, case):
        changes, top, _ = self.case(id)
        changes[f"{top}{id}.json"] = encode(case)

    def locs(self, id):
        out = [{"line": 1, "col": 1}, {"line": 3, "col": 10}]
        try:
            _, _, c = self.case(id)
        except KeyError:
            return out
        found = [c.get("load"), *(d for d in c.get("check", {}).get("diagnostics", [])), *(r["expect"] for r in c["runs"])]
        for o in self.overrides["overrides"]:
            if isinstance(o, dict) and str(o.get("case", "")).startswith(id):
                found.append(o.get("load"))
        for x in found:
            x = x.get("failure", x) if isinstance(x, dict) else {}
            if x.get("loc"):
                out.append(x["loc"])
        return out + [{"line": l["line"], "col": l["col"] + 1} for l in out[-1:]]

    def edit_override(self, rng):
        every = self.overrides["overrides"]
        ids = [*self.shipped["core"], *self.shipped["splits"]]
        i = rng.randrange(len(every))
        # The rare bases and the splits as often as the many load-time rejections.
        rare = [k for k, x in enumerate(every) if x.get("basis") != "load-time-typing" or isinstance(x.get("runs"), dict)]
        if rare and rng.random() < 0.6:
            i = rng.choice(rare)
        o = every[i]
        locs = self.locs(o["case"])
        kind = rng.choice("drop again rename basis cite reason load load load check check runs runs copy null".split())
        if kind == "drop":
            every.pop(i)
        elif kind == "again":
            extra = copy.deepcopy(o)
            if rng.random() < 0.7:
                extra["basis"] = rng.choice(BASES)
                extra.pop(rng.choice(["load", "check", "runs", "note"]), None)
            every.insert(rng.randint(0, len(every)), extra)
        elif kind == "rename":
            o["case"] = rng.choice([rng.choice(ids), o["case"] + "/typed", o["case"] + "x", ""])
        elif kind == "basis":
            o["basis"] = rng.choice(BASES)
        elif kind == "cite":
            o["cite"] = rng.choice([[], ["§1"], ["§1", "2"], ["§2", "§10", "§1"], [""], ["$§1"]])
        elif kind == "reason":
            o["reason"] = rng.choice(["", " \t\r\n", "\u00a0\u3000\u2028", "\u200b", "why", "\x1f"])
        elif kind == "load":
            o["load"] = rng.choice([failure(rng, locs)] * 5 + ["ok"])
            if rng.random() < 0.15:
                del o["load"]
        elif kind == "check":
            if rng.random() < 0.15:
                o.pop("check", None)
            else:
                recorded = self.case(o["case"])[2].get("check") if o["case"] in ids else None
                check = o.get("check") if rng.random() < 0.7 else recorded
                o["check"] = copy.deepcopy(check or {"status": "rejected", "diagnostics": []})
                if rng.random() < 0.8:
                    edit_reports(rng, o["check"], locs)
        elif kind == "runs":
            ids_of = o.get("runs")
            if isinstance(ids_of, dict) and ids_of["split"] and rng.random() < 0.7:
                xs = ids_of["split"]
                rng.choice([lambda: xs.pop(rng.randrange(len(xs))), lambda: xs.append(rng.choice(ids)), lambda: xs.append(xs[0]), lambda: xs.append(o["case"] + "/no"), lambda: rng.shuffle(xs)])()
            else:
                new = rng.choice(["rejected-at-load", {"split": []}, {"split": [rng.choice(ids)]}, None])
                o["runs"] = new
        elif kind == "copy":
            other = rng.choice(every)
            for k in rng.sample(["load", "check", "runs", "basis"], 2):
                if k in other:
                    o[k] = copy.deepcopy(other[k])
        else:
            o[rng.choice(["load", "check", "runs"])] = None

    def edit_case(self, rng):
        named = [o["case"] for o in self.overrides["overrides"] if isinstance(o, dict) and (o.get("case") in self.shipped["core"] or o.get("case") in self.shipped["splits"])]
        id = rng.choice(list(self.shipped["splits"]) * 2 + named)
        changes, top, c = self.case(id)
        kind = rng.choice("load check check check runs runs runs signature source source source gone both".split())
        locs = self.locs(id)
        if kind == "load":
            c["load"] = rng.choice(["ok", failure(rng, locs)])
            if c["load"] != "ok":
                c["runs"] = []
                c.pop("signatures", None)
        elif kind == "check":
            if "check" in c and rng.random() < 0.85:
                edit_reports(rng, c["check"], locs)
            elif "check" in c:
                del c["check"]
            else:
                c["check"] = {"status": "rejected", "diagnostics": [{"code": "arity", "severity": "error", "loc": rng.choice(locs + [None])}]}
        elif kind == "runs" and c["runs"]:
            i = rng.randrange(len(c["runs"]))
            r = c["runs"][i]
            what = rng.choice(["pop", "tier", "case tier", "name", "expect", "loc", "again", "clear"])
            if what == "pop":
                c["runs"].pop(i)
            elif what == "tier":
                r["tier"] = rng.choice(["legacy", "normative"])
            elif what == "case tier":
                c["tier"] = rng.choice(["legacy", "normative"])
            elif what == "name":
                r["name"] += "!"
            elif what == "expect" and r["mode"] == "call":
                r["expect"] = rng.choice([{"value": "unit"}, failure(rng, locs)])
            elif what == "loc" and "failure" in r["expect"]:
                r["expect"]["failure"]["loc"] = rng.choice(locs + [None])
            elif what == "again":
                c["runs"].insert(rng.randrange(len(c["runs"])), copy.deepcopy(r))
            elif what == "clear":
                c["runs"] = []
        elif kind == "signature":
            s = c.get("signatures")
            if s and rng.random() < 0.5:
                s.pop(rng.choice(list(s)))
            elif s:
                rng.choice(list(s.values()))["params"].append("z")
            elif c["load"] == "ok":
                c["signatures"] = {}
        elif kind == "source":
            folder = f"{top}{id}".rpartition("/")[0]
            path = f"{folder}/{c['source']}"
            text = (changes.get(path) or ((CORPUS / "spec" if top else CORPUS / "cases") / path).read_bytes()).decode()
            lines = text.split("\n")
            i = rng.randrange(len(lines))
            what = rng.choice(["blank", "space", "nbsp", "change", "gone", "extra", "cr", "crs", "end"])
            if what in ("blank", "space", "nbsp"):
                lines[i] = {"blank": "", "space": " \t", "nbsp": "\u00a0\u2003"}[what]
            elif what == "change":
                lines[i] += " x"
            elif what == "gone":
                del lines[i]
            elif what == "extra":
                lines += ["", rng.choice(["", "// more"]), ""]
            text = "\n".join(lines)
            if what == "crs":
                text = text.replace("\n", "\r\n")
            elif what in ("cr", "end"):
                text = text.rstrip("\n") + ("\r" if what == "cr" else "")
            changes[path] = text.encode()
        elif kind == "gone":
            changes[f"{top}{id}.json"] = None
            return
        elif kind == "both" and top:
            self.core[f"{id}.json"] = encode(c)
            self.core[f"{id}".rpartition("/")[0] + "/" + c["source"]] = (CORPUS / "spec/cases" / f"{id}.telos").read_bytes()
            return
        self.put(id, c)

    def write(self, at):
        mirror(CORPUS / "cases", at / "core", self.core)
        mirror(CORPUS / "spec", at / "spec", {**self.spec, "overrides.json": encode(self.overrides)})


def crafted(shipped):
    """What Rust accepts and should not: see differences/conformance-index.md."""
    def entry(s, id):
        return next(o for o in s.overrides["overrides"] if o["case"] == id)

    out = []
    s = Spec(shipped)
    s.overrides["overrides"].append({**entry(s, "checker/arity"), "case": "aliases/pattern-aliases", "basis": "static-ownership", "runs": "rejected-at-load"})
    out.append(s)
    s = Spec(shipped)
    del entry(s, "effects/handlers/resume-twice")["check"]
    out.append(s)
    s = Spec(shipped)
    entry(s, "checker/missing-ok").update(basis="discarded-result", check={"status": "rejected", "diagnostics": []})
    out.append(s)
    s = Spec(shipped)
    o = entry(s, "checker/incomplete-ambiguous-operation")
    del o["load"]
    o["check"]["diagnostics"][0]["loc"] = None
    c = s.case(o["case"])[2]
    c["check"]["diagnostics"][0]["loc"] = None
    s.put(o["case"], c)
    out.append(s)
    s = Spec(shipped)
    c = s.case("checker/missing-ok")[2]
    c["load"] = {"failure": {"kind": "runtime", "loc": None}}
    c["runs"] = []
    c.pop("signatures", None)
    s.put("checker/missing-ok", c)
    out.append(s)
    # The reference's load without its message, where the check has its first error too.
    s = Spec(shipped)
    o = entry(s, "patterns/mixed-pattern-kinds")
    c = s.case(o["case"])[2]
    c["load"] = {"failure": {**o["load"]["failure"], "message": "m"}}
    s.put(o["case"], c)
    out.append(s)
    return out


def known(s, line):
    """Whether `line` is one of the rules Rust does not enforce, and why it applies to `s`."""
    id, _, rule = line.partition(": ")
    c = s.case(id)[2]
    recorded = c.get("check")
    for o in s.overrides["overrides"]:
        if o["case"] != id:
            continue
        load = o.get("load")
        fails = isinstance(load, dict)
        if rule.startswith("its load equals the reference's") and fails and c["load"] != "ok":
            ours, theirs = load["failure"], c["load"]["failure"]
            if (ours["kind"], ours["loc"]) == (theirs["kind"], theirs["loc"]) and ours.get("message") != theirs.get("message"):
                return "a load that changes only the message"
        elif o["basis"] == "static-ownership" and rule.startswith("static ownership"):
            split = id in s.shipped["splits"]
            if not recorded or not o.get("check") or split and not (fails and load["failure"]["loc"]):
                return "static ownership without a load, a check or a recorded check"
        elif o["basis"] == "discarded-result" and rule.startswith("discarded result"):
            if not fails or not any(d["severity"] == "warning" for d in recorded["diagnostics"]):
                return "a discarded result without a warning or a failing load"
        elif o["basis"] == "ambiguity" and rule.startswith("ambiguity") and not fails:
            return "an ambiguity without a failing load"
        elif o["basis"] == "completion" and rule.startswith("completion") and c["load"] != "ok":
            return "completion of a case that does not load"
    return None


def template(line):
    """A message without the names and numbers in it."""
    if line.startswith("index: feature"):
        return re.sub(r"feature \S*( y)? ", "feature F ", line)
    if re.match("index: (no case|missing) ", line):
        return " ".join(line.split(" ")[:2])
    if line.startswith("index: "):
        return re.sub(r"index: .*? ?(listed under|is )", r"index: ID \1", re.sub(r"under .* and .*", "under F and F", line))
    line = re.sub(r"^(?!index|host)[^ ]*: ", "ID: ", line)
    line = re.sub(r"\S*/\S+", "ID", line)
    return re.sub(r"\(.*\) is in|\d+:\d+|nowhere|\d+|(?<=signature )\S+", "N", line)


class Extensions:
    def __init__(self, shipped):
        self.index, self.changes, self.shipped = copy.deepcopy(shipped["index"]), {}, shipped

    def edit(self, rng):
        bullets = self.index["bullets"]
        b = rng.choice(bullets)
        other = rng.choice(bullets)
        lists = ["positive", "negative"]
        kind = rng.choice("move move drop again rename pending pending bullet format provisional added case case case file file empty".split())
        listed = rng.choice(lists)
        if kind in ("move", "drop", "again", "rename") and b[listed]:
            i = rng.randrange(len(b[listed]))
            id = b[listed][i]
            if kind in ("move", "drop"):
                b[listed].pop(i)
            if kind in ("move", "again"):
                target = other[rng.choice(lists)]
                target.insert(rng.randint(0, len(target)), id)
            elif kind == "rename":
                b[listed][i] = rng.choice([id + "x", "", "cleanup/file-open", id.upper()])
        elif kind == "pending":
            waiting = [x for x in bullets if x["pending"]]
            if not waiting:
                return
            w = rng.choice(waiting)
            i = rng.randrange(len(w["pending"]))
            what = rng.choice(["needs", "drop", "again", "rename", "swap", "gap", "needs"])
            p = w["pending"][i]
            if what == "needs":
                p["needs"] = rng.choice(["spec-decision", "host-protocol"])
            elif what == "drop":
                w["pending"].pop(i)
            elif what == "again":
                other["pending"].append(copy.deepcopy(p))
            elif what == "rename":
                p["id"] = rng.choice([p["id"] + "x", "cleanup/none", rng.choice(self.shipped["cases"])])
            elif what == "swap":
                other["negative"].append(w["pending"].pop(i)["id"])
            else:
                p["gap"] = "\u2028 \"g\"\n"
        elif kind == "bullet":
            what = rng.choice(["drop", "again", "id", "shuffle", "new"])
            if what == "drop" and len(bullets) > 1:
                bullets.remove(b)
            elif what == "again":
                bullets.append(copy.deepcopy(b))
            elif what == "id":
                b["id"] = rng.choice([other["id"], "", "x y"])
            elif what == "shuffle":
                rng.shuffle(bullets)
            else:
                bullets.append({"id": "new", "readme": "r", "spec": [], "positive": [], "negative": [], "pending": []})
        elif kind == "format":
            self.index["format"] = rng.choice(["telos-conformance-index/2", ""])
        elif kind == "provisional":
            self.index["provisional"][rng.choice(["P10", "a", "é"])] = "p"
        elif kind == "added":
            b["added"] = rng.choice([None, "abc", ""])
        elif kind == "empty":
            b[listed] = []
        elif kind == "case":
            id = rng.choice(self.shipped["cases"])
            key = f"cases/{id}.json"
            if self.changes.get(key, b"") is None:
                return
            if rng.random() < 0.25:
                self.changes[key] = None
                return
            c = json.loads(self.changes.get(key) or (CORPUS / "extensions" / key).read_bytes())
            if c["load"] == "ok" and rng.random() < 0.5:
                c["runs"] = []
            elif c["load"] == "ok" or rng.random() < 0.6:
                c["load"] = failure(rng, [{"line": 1, "col": 2}])
                c["runs"] = []
                c.pop("signatures", None)
            else:
                c["load"] = "ok"
            self.changes[key] = encode(c)
        elif kind == "file":
            id = rng.choice([*self.shipped["pending"], "new/one", "new/one.two"])
            self.changes[f"pending/{id}.telos"] = None if id in self.shipped["pending"] and rng.random() < 0.8 else b"fn f() { 1 }"

    def write(self, at):
        mirror(CORPUS / "extensions", at, {**self.changes, "index.json": encode(self.index)})


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--bin", default=HERE / "out/conformance_index")
    ap.add_argument("--reference", default=Path(os.environ.get("CARGO_TARGET_DIR", Path(__file__).resolve().parent / "reference/conformance-ref/target")) / "release/index")
    ap.add_argument("--mutants", type=int, default=4000, help="of the overrides, and as many of the index")
    ap.add_argument("--seed", type=int, default=20261223)
    ap.add_argument("--show", type=int, default=10, help="how many differences to print")
    ap.add_argument("--rules", action="store_true", help="count every message seen")
    args = ap.parse_args()
    bad = 0

    def differs(what, ours, theirs):
        nonlocal bad
        bad += 1
        if bad <= args.show:
            for k, (a, b) in enumerate(zip(ours.split("\t"), theirs.split("\t"))):
                if a != b:
                    break
            print(f"  DIFFERS ({what}), field {k}\n    rust:  {theirs.split(chr(9))[k:k + 3]!r:.700}\n    blood: {ours.split(chr(9))[k:k + 3]!r:.700}")

    def run(option, lines, *more):
        listing = Path(tmp) / "list"
        listing.write_text("".join(f"{line}\n" for line in lines))
        out = []
        for b in (args.bin, args.reference):
            done = subprocess.run([b, option, listing, *more], capture_output=True, timeout=3600)
            if done.returncode or done.stderr:
                print(f"{b}: exit {done.returncode}: {done.stderr[-2000:]!r}")
            got = done.stdout.decode().split("\n")[:-1]
            out.append(got + ["no\tline"] * (len(lines) - len(got)))
        return out

    def compare(what, lines, *more):
        """Run and compare whole lines; the outputs."""
        ours, theirs = run(what, lines, *more)
        for line, a, b in zip(lines, ours, theirs):
            if a != b:
                differs(f"{what} {line}", a, b)
        return theirs

    with tempfile.TemporaryDirectory() as tmp:
        ours, theirs = (subprocess.run([b, "--catalogue"], capture_output=True, text=True).stdout for b in (args.bin, args.reference))
        if ours != theirs:
            differs("catalogue", ours, theirs)
        print(f"catalogue: {theirs.count(chr(10))} scenarios")
        keys = [line.split("\t")[:2] for line in theirs.splitlines()]

        # The shipped files, in full.
        core, spec, ext = CORPUS / "cases", CORPUS / "spec", CORPUS / "extensions"
        shipped = {
            "core": {str(p.relative_to(core))[:-5]: p.read_bytes() for p in sorted(core.rglob("*.json"))},
            "splits": {str(p.relative_to(spec / "cases"))[:-5]: p.read_bytes() for p in sorted((spec / "cases").rglob("*.json"))},
            "overrides": json.loads((spec / "overrides.json").read_bytes()),
            "index": json.loads((ext / "index.json").read_bytes()),
            "cases": [str(p.relative_to(ext / "cases"))[:-5] for p in sorted((ext / "cases").rglob("*.json"))],
            "pending": [str(p.relative_to(ext / "pending"))[:-6] for p in sorted((ext / "pending").rglob("*.telos"))],
        }
        full = compare("--spec", [f"{core}\t{spec}\t", f"{core}/\t{spec}/\t", f"{tmp}/none\t{spec}\t", f"{core}\t{tmp}/none\t"])[0]
        full += compare("--index", [ext, CORPUS / "planned", f"{ext}/", f"{tmp}/none"])[0]
        print(f"shipped files: {len(full)} characters")
        ids = [*shipped["core"], *shipped["splits"]]
        prefixes = sorted({id[:n] for id in ids for n in range(1, len(id) + 1)}) + ["zz", "calls/pipes checker/m", "calls/pipes/typed calls/pipes"]
        compare("--spec", [f"{core}\t{spec}\t{p}" for p in prefixes])
        print(f"selections of spec mode: {len(prefixes)}")

        features = [b["id"] for b in shipped["index"]["bullets"]]
        chosen = ["", "no-such", f"{features[0]} no-such", " ".join(features), *features, *(f"{a} {b}" for a in features for b in features)]
        lines = [f"{ext}\t{p}\t{f}" for p in ("both", "positive", "negative") for f in chosen]
        compare("--select", lines)
        print(f"selections of features: {len(lines)}")

        filters = ["", *{p[:n] for p, _ in keys for n in range(1, len(p) + 1)}, *(f"{p}#{s[:n]}" for p, s in keys for n in range(len(s) + 1)), "a#b#c", "#", "durability/#D1", "durability/replay#D1 cleanup"]
        gone = Extensions(shipped)
        gone.changes = {f"pending/{id}.telos": None for id in shipped["pending"][::2]} | {f"pending/{shipped['pending'][1]}.telos": b"\xff"}
        gone.write(Path(tmp) / "gone")
        lines = [f"{ext}\t255\t{f}" for f in filters] + [f"{ext}\t{n}\t" for n in range(256)] + [f"{tmp}/gone\t{n}\t" for n in (255, 1, 0)]
        compare("--host", lines)
        print(f"host runs: {len(lines)}")

        rng = random.Random(args.seed)
        rules, verdicts, fixed = Counter(), Counter(), Counter()

        mutants = crafted(shipped)
        for _ in range(args.mutants):
            s = Spec(shipped)
            for _ in range(rng.choice([1, 1, 1, 2, 2, 3, 5])):
                (s.edit_override if rng.random() < 0.6 else s.edit_case)(rng)
                if any(x is None for x in [*s.core.values(), *s.spec.values()]):
                    break
            if rng.random() < 0.08:
                junk(rng, s.overrides)
            mutants.append(s)
        for n, s in enumerate(mutants):
            s.write(Path(tmp) / f"s{n}")
        ours, theirs = run("--spec", [f"{tmp}/s{n}/core\t{tmp}/s{n}/spec\t" for n in range(len(mutants))], "--brief")
        for n, (s, a, b) in enumerate(zip(mutants, ours, theirs)):
            verdicts["overrides " + b.split("\t")[1]] += 1
            x, y = a.split("\t"), b.split("\t")
            if y[1] == "broken":
                rules.update(template(line) for line in y[2:])
            if x[:2] == y[:2] and y[1] == "refused" or a == b:
                continue
            # What is left must be rules that Rust does not enforce, each for a reason seen in the files.
            why = None
            if x[0] == y[0] and x[1] == "broken" and y[1] in ("ok", "broken"):
                rest, why = y[2:] if y[1] == "broken" else [], []
                for line in x[2:]:
                    if rest and rest[0] == line:
                        rest.pop(0)
                    else:
                        why.append(known(s, line))
                if rest:
                    why = None
            if why and all(why):
                fixed.update(why)
                fixed["(Rust accepted the overrides)"] += y[1] == "ok"
            else:
                differs(f"overrides {n}", a, b)
        print(f"overrides: {len(mutants)} mutants, the first 6 crafted; broken in Blood only: {dict(fixed)}")

        mutants = []
        for n in range(args.mutants):
            x = Extensions(shipped)
            for _ in range(rng.choice([1, 1, 1, 2, 2, 3, 5])):
                x.edit(rng)
            if rng.random() < 0.08:
                junk(rng, x.index)
            x.write(Path(tmp) / f"x{n}")
            mutants.append(x)
        ours, theirs = run("--index", [f"{tmp}/x{n}" for n in range(len(mutants))], "--brief")
        for n, (m, a, b) in enumerate(zip(mutants, ours, theirs)):
            x, y = a.split("\t"), b.split("\t")
            verdicts["index " + ("consistent" if y[-1] == "--" else "broken" if y[0] == "ok" else y[0])] += 1
            if y[0] == "ok":
                rules.update(template(line) for line in y[y.index("--") + 1:])
            if a == b or x[0] == y[0] == "refused":
                continue
            differs(f"index {n}", a, b)
        print(f"index: {len(mutants)} mutants")
        print(f"verdicts of Rust: {dict(verdicts)}")
        print(f"distinct messages seen: {len(rules)}")
        if args.rules:
            for rule, n in rules.most_common():
                print(f"  {n:6} {rule}")
    print(f"differences: {bad}")
    return 1 if bad else 0


sys.exit(main())
