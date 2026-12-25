#!/usr/bin/env python3
"""Write js/runtime_source.blood: js/runtime.js without its comments, in pieces, so that a compiled program carries only
those it can use.

    python3 -I tools/gen_js_runtime.py [--check]

Run it after changing js/runtime.js. --check writes nothing and fails when the file is stale.

A piece is a declaration at the top level, or a member of one of the objects in MEMBERS. It is kept if the program's own
code, or a piece that is kept, mentions its name, so nothing that is named can be missing. That alone would keep nearly
everything, because the loop that runs a program has a case for every kind of frame. So a part can say when it matters:

    //#if new Sched
    ...
    //#end

It is kept only if a kept piece has `new Sched(`. The conditions, any of which is enough (`|`), are

    new X           an object of class X is made
    kind X          a frame or the like with `kind: X` is made
    Builtin x       a `new Builtin("x", ...)` is made
    $b.map, $wrap   the name is mentioned

A class that is only asked for (`v instanceof X`) and never made is written without its body.
"""
import os, re, sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
OUT = os.path.join(ROOT, "js/runtime_source.blood")
MEMBERS = ("$", "$b")

TOKEN = re.compile(r"""
    (?P<space>\s+)
  | (?P<string>"(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])*')
  | (?P<regex>(?<=[(=,])\s*/(?:\\.|\[(?:\\.|[^\]])*\]|[^/\\\n])+/[a-z]*)
  | (?P<name>[A-Za-z_$][\w$]*)
  | (?P<number>\d[\w.]*)
  | (?P<spread>\.\.\.)
  | (?P<other>.)
""", re.X | re.S)


def tokens(text):
    """The tokens of JavaScript `text`, with those in the `${}` of its templates and without the rest of these."""
    out, at, depth = [], 0, []
    in_template = False
    while at < len(text):
        if in_template:
            if text[at] == "\\": at += 2
            elif text[at] == "`": in_template = False; at += 1
            elif text.startswith("${", at): depth.append(0); in_template = False; at += 2; out.append(("other", "("))
            else: at += 1
            continue
        m = TOKEN.match(text, at)
        kind, word = m.lastgroup, m.group()
        at = m.end()
        if word == "`": in_template = True; continue
        if depth and word == "{": depth[-1] += 1
        if depth and word == "}":
            if depth[-1] == 0: depth.pop(); in_template = True; out.append(("other", ")")); continue
            depth[-1] -= 1
        if kind != "space": out.append((kind, word.strip()))
    if in_template or depth: sys.exit("a template that doesn't end:\n" + text)
    return out


def mentions(text, names):
    """What `text` mentions of `names`, and the classes that it only asks for."""
    strong, weak = set(), set()
    ts = tokens(text)
    word = lambda i: ts[i][1] if 0 <= i < len(ts) else ""
    for i, (kind, w) in enumerate(ts):
        if kind != "name": continue
        if w == "kind" and word(i + 1) == ":" and ts[i + 2][0] == "name": strong.add("kind " + word(i + 2))
        # The name of a member, and of a property in an object. (`a ? b : c` has no `{` or `,` in front of the `b`.)
        if word(i - 1) == "." or word(i + 1) == ":" and word(i - 1) in ("{", ","): continue
        if w in MEMBERS and word(i + 1) == ".": strong.add(f"{w}.{word(i + 2)}")
        if w not in names: continue
        if word(i - 1) == "instanceof": weak.add(w); continue
        strong.add(w)
        if word(i - 1) == "new":
            strong.add("new " + w)
            if w == "Builtin" and ts[i + 2][0] == "string": strong.add("Builtin " + word(i + 2)[1:-1])
    return strong, weak - strong


class Part:
    """Some lines of a piece, all under the same conditions."""
    def __init__(self, piece, when): self.piece, self.when, self.text = piece, when, ""


def cut(source):
    """The parts of the file in order."""
    parts, piece, when, member = [], None, [], None
    def add(line):
        now = [list(w) for w in when] + ([[f"{piece}.{member}"]] if member else [])
        if not parts or parts[-1].piece != piece or parts[-1].when != now: parts.append(Part(piece, now))
        parts[-1].text += line
    for line in source.splitlines(True):
        rule = re.fullmatch(r"\s*//#(if (.*)|end)\n", line)
        if rule:
            if rule[2]: when.append([w.strip() for w in rule[2].split("|")])
            elif when: when.pop()
            else: sys.exit("//#end without //#if")
            continue
        line = re.sub(r"[ ]+// .*$", "", line)
        if re.match(r"\s*//", line) or not line.strip(): continue
        start = re.match(r"(?:(?:const|let|class|(?:async )?function\*?) ([\w$]+)|([\w$]+)(\.[\w$]+)?)", line)
        if start:
            if when: sys.exit("a condition around a whole piece: " + line)
            member = None
            # `$.ne = ...` belongs to that member, and `$T2.prototype.size = 2` to the class.
            piece = start[1] or start[2] + (start[3] if start[2] in MEMBERS else "")
        elif piece in MEMBERS:
            if named := re.match(r"  ([\w$]+)[(:]", line): member = named[1]
            elif line.startswith("}"): member = None
        add(re.sub(r"^[ ]+", "", line))
    if when: sys.exit("//#if without //#end")
    return parts


def generated(source):
    parts = cut(re.sub(r"^\s*/\*\*.*?\*/\n", "", source, flags=re.S | re.M))
    ids = {}  # everything that can be mentioned or made, by number: pieces first
    for p in parts: ids.setdefault(p.piece, len(ids))
    pieces = len(ids)
    for p in parts:
        strong, weak = mentions(p.text, set(list(ids)[:pieces]))
        p.needs, p.asks = sorted(strong - {p.piece}), sorted(weak - {p.piece})
        for name in p.needs: ids.setdefault(name, len(ids))
        for name in p.asks:
            if not any(q.piece == name and q.text.startswith("class ") for q in parts): sys.exit(f"instanceof {name}: no class")
    members = {name for p in parts for w in p.when for name in w if w == [name] and name.split(".")[0] in MEMBERS}
    for p in parts:
        for name in (n for w in p.when for n in w):
            if name not in ids and name not in members: sys.exit(f"//#if {name}: nothing in the file makes or mentions it")
            ids.setdefault(name, len(ids))
    links = []
    for p in parts:
        links += [ids[p.piece], len(p.when)]
        for group in (p.needs, p.asks, *p.when): links += [len(group), *(ids[n] for n in group)]
    text = "".join(p.text for p in parts)
    marks = "#"
    while f'"{marks}' in text: marks += "#"
    lines = [", ".join(map(str, links[i:i + 40])) for i in range(0, len(links), 40)]
    names = " ".join(n.replace(" ", ":") for n in ids)
    return len(text), f'''/// js/runtime.js without its comments, in parts that a program can do without (js/shake.blood).
/// Generated by tools/gen_js_runtime.py; edit that, not this.
namespace js

/// What a part can need, by number: the names of pieces and members, `new:X`, `kind:X` and `Builtin:x`.
const RUNTIME_NAMES: str = r"{names}"

/// For each part: its piece; how many conditions it has; then lists, each after its length: what it needs, the classes it
/// only asks for, and for each condition what fulfils it.
const RUNTIME_LINKS: [u16; {len(links)}] = [
    {(chr(10) + "    ").join(lines)}
]

const RUNTIME_PARTS: [str; {len(parts)}] = [
{chr(10).join(f'r{marks}"{p.text}"{marks}' for p in parts)}
]
'''


with open(os.path.join(ROOT, "js/runtime.js"), encoding="utf-8", newline="") as f: size, text = generated(f.read())
if "--check" in sys.argv[1:]:
    if not os.path.exists(OUT) or open(OUT, encoding="utf-8", newline="").read() != text:
        sys.exit("js/runtime_source.blood is stale: run python3 -I tools/gen_js_runtime.py")
else:
    with open(OUT, "w", encoding="utf-8", newline="") as f: f.write(text)
print(f"{size} bytes")
