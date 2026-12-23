#!/usr/bin/env -S python3 -I
"""Parity of the conformance case format between the Blood port and the Rust reference.

Both read every case file of conformance/ and thousands of mutated ones. They must agree on the
verdict (accepted, invalid with the broken rules, refused), on the bytes of an accepted case
written back, and on every mismatch between a case and its mutants, for both strictness levels.

  blood build telos.cases.main -o out/cases
  (cd tools/reference/conformance-ref && CARGO_TARGET_DIR=... cargo build --release)
  tools/parity_conformance.py --reference .../conformance-ref [--mutants N] [--seed S]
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
REPO = Path(__file__).resolve().parents[2]


class Obj(list):
    """An object as its [key, value] pairs, so that a key can occur twice."""


class Raw(str):
    """JSON text put in as it is."""


def parse(text):
    return json.loads(text, object_pairs_hook=lambda pairs: Obj([list(p) for p in pairs]))


def write(v):
    if isinstance(v, Raw):
        return str(v)
    if isinstance(v, Obj):
        return "{" + ",".join(json.dumps(k, ensure_ascii=False) + ": " + write(x) for k, x in v) + "}"
    if isinstance(v, list):
        return "[" + ", ".join(write(x) for x in v) + "]"
    return json.dumps(v, ensure_ascii=False)


def V(tag, x):
    return Obj([[tag, x]])


def request(*args):
    return Obj([["effect", "Io"], ["op", "read"], ["args", list(args)]])


def failure(kind, loc=None, message=None):
    out = Obj([["kind", kind], ["loc", loc and Obj([["line", loc[0]], ["col", loc[1]]])]])
    return Obj(out + [["message", message]]) if message is not None else out


# Holds every key and every shape of the format, which few shipped cases do.
RICH = Obj([
    ["format", "telos-conformance/1"], ["title", "é😀 \"q\" \\ \u0001\u007f\b\f\n\r\t/"], ["source", "a.telos"],
    ["modules", Obj([["lib/z", "z.telos"], ["lib/a", "a.telos"], ["_x9", "é.telos"]])], ["tier", "legacy"], ["spec", ["§1", "§2"]],
    ["quirk", "q"], ["note", "n"], ["load", "ok"],
    ["check", Obj([["status", "rejected"], ["diagnostics", [
        Obj([["code", "a-b"], ["severity", s], ["loc", Obj([["line", 1], ["col", 2]])], ["message", "m"]]) for s in ("error", "warning")] + [
        Obj([["code", "c"], ["severity", "incomplete"], ["loc", None]])]], ["types", Obj([["g", "Int"], ["f", "() -> Int"]])]])],
    ["signatures", Obj([["g", Obj([["params", ["x"]], ["requirements", ["Io"]]])], ["f", Obj([["params", []], ["requirements", []]])]])],
    ["runs", [
        Obj([["name", "values"], ["mode", "call"], ["entry", "f"], ["args", [
            V("int", "-12"), V("int", "123456789012345678901234567890"), V("float", "2.5E+300"), V("float", "-0.0"), V("bool", True), V("string", "s\u2028"), "unit",
            V("tuple", [V("int", "1"), "unit"]), V("list", [V("float", "0.1"), V("list", [])]), V("range", Obj([["first", "-5"], ["last", "3"]])),
            V("ok", V("err", "unit")), V("error", Obj([["name", "E"], ["fields", [V("int", "0")]]])),
            V("variant", Obj([["family", "T"], ["tag", "A"], ["fields", []]])), V("opaque", "<function>")]],
            ["expect", Obj([["value", V("ok", V("float", "3"))], ["display", "Ok(3.0)"]])], ["tier", "normative"], ["spec", []], ["quirk", "q"], ["note", "n"]]),
        Obj([["name", "fails"], ["mode", "call"], ["entry", "g"], ["args", []], ["expect", V("failure", failure("runtime", (3, 4), "boom"))]]),
        Obj([["name", "resume"], ["mode", "start"], ["entry", "g"], ["args", []], ["capabilities", ["Io"]], ["script", [
            Obj([["request", request(V("int", "1"))], ["resume", V("string", "a")]]),
            Obj([["reuse", "resume"], ["answer", "unit"], ["expect", failure("host", None, "used")]]),
            Obj([["reuse", "cancel"], ["expect", failure("host")]])]], ["expect", V("pending", request())]]),
        Obj([["name", "cancel"], ["mode", "start"], ["entry", "g"], ["args", []], ["script", [
            Obj([["request", request()], ["cancel", True]]), Obj([["reuse", "cancel"], ["expect", failure("host")]])]], ["expect", V("cancelled", True)]]),
    ]],
])

KEYS = """format title source modules tier spec quirk note load check signatures runs name mode entry args capabilities script expect
 status diagnostics types code severity loc message kind line col params requirements request resume cancel reuse answer value display failure
 cancelled pending int float bool string unit tuple list range ok err error variant opaque first last fields family tag effect op""".split()
INTS = ["0", "-0", "7", "-7", "00", "012", "-012", "+1", "1.0", "1e3", "", "-", " 1", "1 ", "١", "9" * 60, "-" + "9" * 40, "--1", "0x1", "1_0"]
FLOATS = ["0", "-0", "-0.0", "0.0", "3", "0.5", "5e-1", "1e400", "-1e400", "1e-400", "-1e-400", "5e-324", "2e-324", "1.7976931348623157e308",
          "1.7976931348623159e308", "1e16", "1e15", "123456789012345680", "0.0001", "0.00001", "1.", ".5", "1e", "1e+", "01.5", "+1", "NaN", "inf",
          "1E5", "1.0E-5", "9007199254740993", "0.30000000000000004", "1" + "0" * 400, "0." + "0" * 400 + "1", "1.5.2", "1e5.", "", "-",
          "2.2250738585072011e-308", "4.35", "1e22", "1e23", "8.41e21", "5e-5"]
NUMBERS = ["0", "-0", "1", "2", "-1", "1.0", "1e0", "1E2", "1.5", "4294967295", "4294967296", "18446744073709551616", "1" * 50, "1e400", "01", "+1", ".5", "1."]
WORDS = ["syntax", "runtime", "host", "ok", "OK", "unit", "Unit", "normative", "legacy", "call", "start", "resume", "cancel", "error", "warning",
         "incomplete", "verified", "rejected", "main", "telos-conformance/1", "telos-conformance/2", "", "a/b", "/a", "a/", "a//b", "A/b", "a.b", "9a"]
JUNK = [Raw(x) for x in ("null", "true", "false", "0", "1", "-1", "1.5", '""', '"unit"', '"ok"', "[]", "{}", "[1, 2]", '{"int": "1"}', '{"unit": null}',
                         '{"x": 1}', '{"failure": {"kind": "host", "loc": null}}', '{"int": "1", "int": "2"}', '["a"]', '[null]')]
STRINGS = [Raw(x) for x in (r'"\u0041"', r'"\ud83d\ude00"', r'"\ud83d"', r'"\ude00"', r'"\ud83dx"', r'"\ud83d\u0041"', r'"\u0000"', r'"\u001f\u007f"',
                            r'"\b\f\n\r\t\/\\\""', r'"\x41"', r'"\u12"', '"\u2028\u2029"', '"a\tb"', '"é😀"')]


def nodes(v, path=()):
    """Every place a value stands at: (container, index or pair, value, the keys on the way)."""
    if isinstance(v, Obj):
        for i, (k, x) in enumerate(v):
            yield v, i, x, path + (k,)
            yield from nodes(x, path + (k,))
    elif isinstance(v, list):
        for i, x in enumerate(v):
            yield v, i, x, path + (i,)
            yield from nodes(x, path + (i,))


def put(holder, i, x):
    if isinstance(holder, Obj):
        holder[i][1] = x
    else:
        holder[i] = x


def objects(v):
    return [x for x in [v, *(n[2] for n in nodes(v))] if isinstance(x, Obj)]


# The order of the keys each struct of the format has in Rust.
STRUCTS = [("kind", "loc", "message"), ("effect", "op", "args"), ("line", "col"), ("params", "requirements"), ("first", "last"), ("name", "fields"),
           ("family", "tag", "fields"), ("code", "severity", "loc", "message")]


def edit(rng, v):
    """One change to `v`, in place; returns its name."""
    kind = rng.choice("drop rename duplicate retype junk value value value insert shuffle wrap positional rules item number".split())
    objs = [o for o in objects(v) if o]
    places = list(nodes(v))
    if kind == "drop":
        o = rng.choice(objs)
        o.pop(rng.randrange(len(o)))
    elif kind == "rename":
        o = rng.choice(objs)
        pair = rng.choice(o)
        pair[0] = rng.choice([rng.choice(KEYS), pair[0] + "x", pair[0].upper(), "", rng.choice(WORDS), pair[0][:-1]])
    elif kind == "duplicate":
        maps = [p[2] for p in places if p[3][-1] in ("modules", "types", "signatures") and isinstance(p[2], Obj) and p[2]]
        o = rng.choice(maps if maps and rng.random() < 0.4 else objs)
        again = copy.deepcopy(rng.choice(o))
        if type(again[1]) is str and rng.random() < 0.5:
            again[1] += "2"
        elif rng.random() < 0.3:
            again[1] = rng.choice(JUNK)
        o.insert(rng.randrange(len(o) + 1), again)
    elif kind in ("retype", "junk"):
        holder, i, _, _ = rng.choice(places)
        put(holder, i, rng.choice(JUNK) if kind == "junk" else copy.deepcopy(rng.choice(places)[2]))
    elif kind == "value":
        holder, i, x, path = rng.choice([p for p in places if isinstance(p[2], (str, int, bool)) and not isinstance(p[2], Obj)])
        if isinstance(x, bool):
            put(holder, i, not x)
        elif isinstance(x, int):
            put(holder, i, Raw(rng.choice(NUMBERS)))
        elif path[-1] in ("int", "first", "last") and rng.random() < 0.9:
            put(holder, i, rng.choice(INTS))
        elif path[-1] == "float" and rng.random() < 0.95:
            put(holder, i, rng.choice(FLOATS) if rng.random() < 0.4 else repr(rng.choice([rng.uniform(-1, 1), rng.randint(-9**9, 9**9) / 1000, rng.random() * 10.0 ** rng.randint(-320, 308)])))
        else:
            put(holder, i, rng.choice([rng.choice(WORDS), rng.choice(STRINGS), str(x)[1:], str(x) + "x"]))
    elif kind == "insert":
        o = rng.choice(objs)
        o.insert(rng.randrange(len(o) + 1), [rng.choice(KEYS), copy.deepcopy(rng.choice([rng.choice(JUNK), rng.choice(places)[2]]))])
    elif kind == "shuffle":
        rng.shuffle(rng.choice([o for o in [*objs, *(p[2] for p in places)] if isinstance(o, list) and o]))
    elif kind == "wrap":
        holder, i, x, _ = rng.choice(places)
        put(holder, i, rng.choice([lambda: [x], lambda: V(rng.choice(KEYS), x), lambda: V(x, None) if type(x) is str else [x]])())
    elif kind == "positional":
        found = [p for p in places if isinstance(p[2], Obj) and any(set(k for k, _ in p[2]) <= set(s) for s in STRUCTS)]
        if found:
            holder, i, x, _ = rng.choice(found)
            put(holder, i, [y for _, y in x])
    elif kind == "rules":
        runs = dict(map(tuple, v)).get("runs") if isinstance(v, Obj) else None
        run = rng.choice(runs) if isinstance(runs, list) and runs else None
        if not isinstance(run, Obj):
            return kind
        keys = {k: i for i, (k, _) in enumerate(run)}
        choice = rng.randrange(6)
        if choice == 0 and "mode" in keys:
            run[keys["mode"]][1] = rng.choice(["call", "start"])
        elif choice == 1:
            v[:] = [p for p in v if p[0] != "load"] + [["load", V("failure", failure("syntax", (1, 1)))]]
        elif choice == 2 and "expect" in keys:
            run[keys["expect"]][1] = copy.deepcopy(rng.choice([V("cancelled", True), V("pending", request()), V("value", "unit"), V("failure", failure("host"))]))
        elif choice == 3 and "script" in keys and isinstance(run[keys["script"]][1], list):
            script = run[keys["script"]][1]
            script.insert(rng.randrange(len(script) + 1), copy.deepcopy(rng.choice([step for r in dict(map(tuple, RICH))["runs"] for step in dict(map(tuple, r)).get("script", [])])))
        elif choice == 4:
            v.append(["modules", Obj([[rng.choice(WORDS + ["lib", "a\nb", "_", "a/9", "é"]), rng.choice(["", "x.telos"])] for _ in range(rng.randint(0, 3))])])
        else:
            run.append(rng.choice([["script", []], ["capabilities", ["Io"]]]))
    elif kind == "item":
        lists = [p[2] for p in places if isinstance(p[2], list) and not isinstance(p[2], Obj) and p[2]]
        if lists:
            xs = rng.choice(lists)
            if rng.random() < 0.5:
                xs.pop(rng.randrange(len(xs)))
            else:
                xs.insert(rng.randrange(len(xs) + 1), copy.deepcopy(rng.choice(xs)))
    else:
        found = [p for p in places if p[3][-1] in ("line", "col")]
        if found:
            holder, i, _, _ = rng.choice(found)
            put(holder, i, rng.choice([Raw(rng.choice(NUMBERS)), rng.randint(1, 99)]))
    return kind


def nest(rng, v):
    depth = rng.choice([5, 60, 110, 118, 119, 120, 121, 122, 123, 124, 125, 126, 127, 128, 129, 200, 3000])
    holder, i, _, _ = rng.choice([p for p in nodes(v) if p[3][-1] in ("args", "value")])
    if rng.random() < 0.5:
        value = '{"list": [' * (depth // 2) + ']}' * (depth // 2)
    else:
        value = '{"ok": ' * depth + '"unit"' + "}" * depth
    put(holder, i, Raw(f"[{value}]" if isinstance(holder, Obj) and holder[i][0] == "args" else value))


def damage(rng, data):
    data = bytearray(data)
    kind = rng.randrange(9)
    at = rng.randrange(len(data))
    if kind == 0:
        del data[at:]
    elif kind == 1:
        data[at] = rng.randrange(256)
    elif kind == 2:
        del data[at:at + rng.randint(1, 4)]
    elif kind == 3:
        data[at:at] = rng.choice([b",", b"}", b"]", b"{", b"[", b'"', b"\\", b":", b"0", b"//x\n", b"/**/", b"\x00", b"\x0b", b"\xff", b"\xc3", b"\xed\xa0\x80", b" ", b"\xc2\xa0"])
    elif kind == 4:
        data[:0] = rng.choice([b"\xef\xbb\xbf", b" \r\n\t", b"\x0c", b"0", b"null"])
    elif kind == 5:
        data += rng.choice([b" ", b"\n\n", b",", b"}", b"{}", b"null", b"\x00"])
    elif kind == 6:
        marks = [m.start() for m in re.finditer(rb"[}\]]", data)]
        at = rng.choice(marks)
        data[at:at] = b","
    elif kind == 7:
        data[:] = data.replace(b'"', b"'", rng.randint(1, 2)) if rng.random() < 0.5 else data.replace(b":", b"", 1)
    else:
        marks = [m.start() for m in re.finditer(rb"[,:]", data)]
        at = rng.choice(marks)
        data[at:at + 1] = rng.choice([b";", b",,", b"::", b"\n , ", b""])
    return bytes(data)


def run(binary, option, lines, tmp):
    lines = [str(line) for line in lines]
    listing = tmp / "list"
    listing.write_text("".join(f"{line}\n" for line in lines))
    done = subprocess.run([binary, option, listing], capture_output=True, timeout=1200)
    if done.returncode or done.stderr:
        print(f"{binary}: exit {done.returncode}: {done.stderr[-2000:]!r}")
    out = done.stdout.decode().split("\n")[:-1]
    return [out[i][len(line) + 1:] if i < len(out) and out[i].startswith(f"{line}\t") else None for i, line in enumerate(lines)]


def lenient(path, reason):
    """Whether Rust takes this file only through serde's other spellings: a struct as an array of its fields, or a plain
    enum variant as an object with a null. See differences/conformance.md."""
    m = re.match(r"\$((?:\.[^.\[: ]+|\[\d+\])*): expected (.*), found (an array|an object|the key .*)$", reason)
    if not m:
        return None
    v = json.loads(path.read_bytes())
    for key, index in re.findall(r"\.([^.\[]+)|\[(\d+)\]", m[1]):
        v = v[key] if key else v[int(index)]
    if m[3] == "an array" and isinstance(v, list) and m[2] == "an object":
        return "a struct as an array"
    if isinstance(v, dict) and len(v) == 1 and next(iter(v.values())) is None:
        return "a plain variant as an object"
    return None


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--bin", default=HERE / "out/cases")
    ap.add_argument("--reference", default=Path(os.environ.get("CARGO_TARGET_DIR", Path(__file__).resolve().parent / "reference/conformance-ref/target")) / "release/conformance-ref")
    ap.add_argument("--mutants", type=int, default=5000)
    ap.add_argument("--seed", type=int, default=20261223)
    ap.add_argument("--show", type=int, default=10, help="how many differences to print")
    args = ap.parse_args()
    bad = 0

    # Why a file is refused may be worded differently, but it is said.
    def same(a, b):
        return a == b or a and b and re.match(r"refused\t.", a) and re.match(r"refused\t.", b)

    def report(what, names, ours, theirs):
        nonlocal bad
        for name, a, b in zip(names, ours, theirs):
            if not same(a, b):
                bad += 1
                if bad <= args.show:
                    print(f"  DIFFERS ({what}) {name}\n    rust:  {(b or 'no line')[:300]}\n    blood: {(a or 'no line')[:600]}")

    with tempfile.TemporaryDirectory() as tmp:
        tmp = Path(tmp)
        files = sorted((REPO / "conformance").rglob("*.json"))
        rich = tmp / "rich.json"
        rich.write_text(write(RICH))
        files.append(rich)
        ours, theirs = (run(b, "--list", files, tmp) for b in (args.bin, args.reference))
        accepted = [f for f, line in zip(files, theirs) if line.startswith("accepted\t")]
        report("file", files, ours, theirs)
        print(f"files: {len(files)}, {len(accepted)} cases; written back differently from the source: ", end="")
        changed = [f for f, line in zip(files, ours) if f in accepted and f != rich and json.loads(line.split("\t")[1]) != json.loads(f.read_bytes())]
        print(f"{len(changed)} {[f.name for f in changed]}")

        # Awkward names and links, beside the shipped corpora.
        odd = tmp / "odd"
        (odd / "d.json").mkdir(parents=True)
        case = write(RICH).replace('"a.telos"', '"../s.telos"', 1)
        for name in (".json", "a.b.json", "a.json", "a.JSON", "json", "a-b.json", "d.json/e.json", "d.json/missing.json", "é.json", " .json"):
            (odd / name).write_text(case.replace("../s.telos", "s.telos") if "missing" in name else case)
        (tmp / "s.telos").write_text("fn f() { 1 }")
        for name in ("a.telos", "z.telos", "é.telos"):
            (odd / name).write_text("")
            (odd / "d.json" / name).write_text("")
        (odd / "d.json/s.telos").symlink_to("nowhere")
        (odd / "s.telos").write_bytes(b"\xff")
        (odd / "link").symlink_to("d.json")
        (odd / "link.json").symlink_to("a.json")
        (odd / "dangling.json").symlink_to("nowhere")
        dirs = [REPO / "conformance" / d for d in ("cases", "extensions/cases", "extensions", "spec/cases", "planned", "")] + [odd, tmp / "none", Path(f"{odd}/")]
        ours, theirs = ([subprocess.run([b, "--corpus", d], capture_output=True, text=True).stdout for d in dirs] for b in (args.bin, args.reference))
        report("corpus", dirs, ours, theirs)
        print(f"corpora: {len(dirs)}; lines: {sum(x.count(chr(10)) for x in ours)}")

        rng = random.Random(args.seed)
        mutants, origin, kinds = [], [], Counter()
        for n in range(args.mutants):
            source = rich if rng.random() < 0.4 else rng.choice(accepted)
            text = source.read_text()
            v = parse(text)
            if rng.random() < 0.15:
                data = damage(rng, text.encode())
                kinds["damaged text"] += 1
            else:
                if rng.random() < 0.04 and any(p[3][-1] in ("args", "value") for p in nodes(v)):
                    nest(rng, v)
                    kinds["nested"] += 1
                else:
                    for _ in range(rng.choice([1, 1, 1, 2, 3])):
                        try:
                            kinds[edit(rng, v)] += 1
                        except (IndexError, TypeError, ValueError, AttributeError):
                            kinds["no place"] += 1  # an earlier edit left nothing of the kind
                data = write(v).encode("utf-8", "surrogatepass")
            path = tmp / f"m{n:06}.json"
            path.write_bytes(data)
            mutants.append(path)
            origin.append(source)
        ours, theirs = (run(b, "--list", mutants, tmp) for b in (args.bin, args.reference))
        known = Counter()
        for i, path in enumerate(mutants):
            if ours[i] and ours[i].startswith("refused\t") and not theirs[i].startswith("refused\t"):
                why = lenient(path, ours[i][8:].replace("\\n", "\n"))
                if why:
                    known[why] += 1
                    ours[i] = theirs[i] = None
        report("mutant", mutants, ours, theirs)
        verdicts = Counter(line.split("\t", 1)[0] for line in theirs if line)
        rules = Counter(rule for line in theirs if line and line.startswith("invalid\t") for rule in re.findall(r"\$[^;]*?: ([^;]+)", line))
        print(f"mutants: {len(mutants)} ({', '.join(f'{n} {k}' for k, n in kinds.most_common())})")
        print(f"  verdicts: {dict(verdicts)}; {len(rules)} of the 15 rules seen; refused here only: {dict(known)}")

        pairs = [f"{a}\t{b}" for a, b, line in zip(origin, mutants, theirs) if line and line.startswith("accepted\t")]
        pairs += [f"{a}\t{b}" for a, b in ((rng.choice(accepted), rng.choice(accepted)) for _ in range(500))]
        ours, theirs = (run(b, "--pairs", pairs, tmp) for b in (args.bin, args.reference))
        report("pair", pairs, ours, theirs)
        normative, informative, plain = (sum(bool(x) for line in theirs for x in [("\t" + line).split("\t--")[k].strip("\t")]) for k in range(3))
        print(f"pairs: {len(pairs)}; with a normative mismatch {normative}, an informative one {informative}, any {plain}")
    print(f"differences: {bad}")
    return 1 if bad else 0


sys.exit(main())
