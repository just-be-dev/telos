#!/usr/bin/env python3
"""Drive Rust's telos-lsp and Blood's with the same bytes and compare every message and exit status.

    python3 -I tools/parity_lsp.py [--rust BIN] [--blood BIN] [--seed N] [--edits N] [GROUP...]

Groups (all by default): protocol raw files hover utf16 typing edits workspaces large. Messages are compared
as parsed JSON. The places where Rust is wrong are listed in differences/lsp.md: `raw` states what each
server does with them, and `sanctioned` below admits the names Rust does not resolve. Both are counted.
"""
import argparse, collections, json, pathlib, random, re, subprocess, sys, time

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
from messages import same  # noqa: E402

ROOT = pathlib.Path(__file__).resolve().parents[2]
WORD = re.compile(r"[A-Za-z_][A-Za-z0-9_]*")
WIDTHS = re.compile(r"\bU?Int(8|16|32|64)\b")
MAIN = "file:///work%20tree/main.telos"


# --- messages -------------------------------------------------------------------------

def frame(message):
    body = message if isinstance(message, bytes) else json.dumps({"jsonrpc": "2.0", **message}).encode()
    return b"Content-Length: %d\r\n\r\n%s" % (len(body), body)


def note(method, **params):
    return {"method": method, "params": params}


def opened(uri, text, version=1):
    return note("textDocument/didOpen", textDocument={"uri": uri, "languageId": "telos", "version": version, "text": text})


def changed(uri, version, *texts):
    return note("textDocument/didChange", textDocument={"uri": uri, "version": version}, contentChanges=[{"text": t} for t in texts])


def closed(uri):
    return note("textDocument/didClose", textDocument={"uri": uri})


def saved(uri):
    return note("textDocument/didSave", textDocument={"uri": uri})


def query(kind, uri, line, character):
    return {"id": f"{kind} {line}:{character}", "method": f"textDocument/{kind}", "params": {"textDocument": {"uri": uri}, "position": {"line": line, "character": character}}}


START = [{"id": 0, "method": "initialize", "params": {"capabilities": {}}}, note("initialized")]
END = [{"id": "end", "method": "shutdown"}, {"method": "exit"}]


def width(text):
    return len(text.encode("utf-16-le")) // 2


def lines_of(text):
    return text.split("\n")


# --- the two servers --------------------------------------------------------------------

def answers(binary, data):
    p = subprocess.run([binary], input=data, capture_output=True, timeout=600)
    out, rest = [], p.stdout
    while rest:
        head, rest = rest.split(b"\r\n\r\n", 1)
        size = int(head.removeprefix(b"Content-Length: "))
        body = json.loads(rest[:size].decode())
        assert len(rest) >= size and body["jsonrpc"] == "2.0"
        out.append(body)
        rest = rest[size:]
    return p.returncode, out


class Run:
    def __init__(self, args):
        self.args, self.sessions, self.messages, self.hits, self.failed = args, 0, 0, 0, 0
        self.known = collections.Counter()

    def fail(self, name, what):
        self.failed += 1
        if self.failed <= 20:
            print(f"DIFFERS {name}: {what}"[:1500])

    def differ(self, name, x, y, texts):
        if self.args.without_widths and (WIDTHS.search(texts) or "only integers, Float" in json.dumps(x)):
            self.known["message on fixed-width integers"] += 1
            return
        if isinstance(x.get("params"), dict) and isinstance(y.get("params"), dict) and x["params"].get("uri") == y["params"].get("uri"):
            p, q = x["params"].get("diagnostics", []), y["params"].get("diagnostics", [])
            x, y = [d for d in p if d not in q] or x, [d for d in q if d not in p] or y
        self.fail(name, f"\n  rust  {json.dumps(x)[:600]}\n  blood {json.dumps(y)[:600]}")

    def session(self, name, messages):
        """Both servers over one whole session; returns their messages."""
        asked, documents, texts = {}, {}, ""
        for i, m in enumerate(messages):
            params = m.get("params") or {}
            document = params.get("textDocument", {}) if isinstance(params, dict) else {}
            if m["method"].endswith("didOpen"):
                documents = {**documents, document["uri"]: document["text"]}
                texts += document["text"] if WIDTHS.search(document["text"]) else ""
            elif m["method"].endswith("didChange") and params["contentChanges"]:
                documents = {**documents, document["uri"]: params["contentChanges"][-1]["text"]}
                texts += documents[document["uri"]] if WIDTHS.search(documents[document["uri"]]) else ""
            elif m["method"].endswith("didClose"):
                documents = {u: t for u, t in documents.items() if u != document["uri"]}
            elif "position" in params:
                messages[i] = m = {**m, "id": f"q{i}"}
                asked[m["id"]] = (m, documents)
        data = b"".join(frame(m) for m in messages)
        (rc, r), (bc, b) = answers(self.args.rust, data), answers(self.args.blood, data)
        self.sessions += 1
        self.messages += len(r)
        if rc != bc or len(r) != len(b):
            self.fail(name, f"exit {rc} and {bc}, {len(r)} and {len(b)} messages")
        unresolved = []
        for x, y in zip(r, b):
            self.hits += x.get("id") in asked and bool(x.get("result"))
            if same(y, x):
                continue
            if x.get("id") in asked and x["id"] == y.get("id") and x.get("result", 0) is None and y.get("result"):
                unresolved.append((*asked[x["id"]], y["result"]))
            else:
                self.differ(name, x, y, texts)
        self.resolved(name, unresolved)
        return r, b

    def resolved(self, name, found):
        """Names Blood resolves and Rust does not: errors and effects in patterns, whose meaning Rust gives
        when the same name stands in a type; and the effect a machine declares inline."""
        probes = {}
        for m, documents, answer in found:
            uri, at = m["params"]["textDocument"]["uri"], m["params"]["position"]
            line = lines_of(documents[uri])[at["line"]].encode("utf-16-le")
            words = [w for w in re.finditer(r"[\w.]+", line.decode("utf-16-le")) if width(line.decode("utf-16-le")[:w.start()]) <= at["character"] < width(line.decode("utf-16-le")[:w.end()])]
            # `.Gone` is the name `Gone` for the linker and the checker.
            word = words[0][0].strip(".") if words else ""
            if word.split(".")[-1][:1].isupper() or "." in word:
                probes.setdefault((uri, id(documents)), (documents, []))[1].append((m, word, answer))
            if word == "effect":
                self.inline(name, documents, m, word, answer)
        for (uri, _), (documents, items) in probes.items():
            text = documents[uri] + "\n"
            # `q.E.Op` in a pattern names `q.E`; a type cannot name an operation, so each path is asked alone.
            paths = sorted({".".join(parts[:k]) for _, word, _ in items for parts in [word.split(".")] for k in range(1, len(parts) + 1)})
            messages = START + [opened(u, t) for u, t in documents.items() if u != uri] + [opened(uri, text, 0)]
            for i, path in enumerate(paths):
                messages += [changed(uri, i + 1, f"{text}fn probe(x: {path}) {{ 1 }}")] + [query(kind, uri, len(lines_of(text)) - 1, 12) for kind in ("hover", "definition")]
            _, out = answers(self.args.rust, b"".join(frame(m) for m in messages + END))
            results = iter([o.get("result") for o in out if str(o.get("id", "")).startswith(("hover", "definition"))])
            meant = {path: [(g or {}).get("contents") or g for g in (next(results), next(results))] for path in paths}
            for m, word, answer in items:
                parts = word.split(".")
                if any((answer.get("contents") or answer) in meant[".".join(parts[:k])] for k in range(1, len(parts) + 1)):
                    self.known["name in a pattern"] += 1
                else:
                    self.inline(name, documents, m, word, answer)

    def inline(self, name, documents, m, word, answer):
        """`effect Counter` for `machine counter` with an inline effect, declared at its `effect`."""
        if "contents" in answer:
            effect = answer["contents"]["value"].removeprefix("effect ")
            for text in documents.values():
                if re.search(r"\bmachine %s\s*\([^{]*\{\s*(//[^\n]*\s*)*effect\s*=" % (effect[:1].lower() + effect[1:]), text) and (word == "effect" or effect in word.split(".")):
                    self.known["inline effect"] += 1
                    return
        else:
            line = lines_of(documents.get(answer["uri"], ""))[answer["range"]["start"]["line"]]
            if line[answer["range"]["start"]["character"]:answer["range"]["end"]["character"]] == "effect":
                self.known["inline effect"] += 1
                return
        self.fail(name, f"\n  only blood answers {json.dumps(m)} on {word!r}: {json.dumps(answer)}")


# --- programs ---------------------------------------------------------------------------

def programs(*folders):
    out = subprocess.run(["git", "-C", str(ROOT), "ls-files", "-z", "--", *[f"{f}*.telos" for f in folders or [""]]], capture_output=True, check=True)
    return [ROOT / n for n in sorted(out.stdout.decode().split("\0")) if n]


def uri_of(path):
    return "file://" + str(path)


def read(path):
    return path.read_bytes().decode()


def imports(path):
    """The other files the graph of `path` reaches, as the CLI finds them."""
    found, todo = [], [path]
    while todo:
        for name in re.findall(r"^\s*(?:pub )?import ([\w/]+)", read(todo.pop()), re.M):
            child = path.parent / f"{name}.telos"
            if not name.startswith("std/") and child != path and child not in found and child.is_file():
                found.append(child)
                todo.append(child)
    return found


def around(uri, text, kinds=("hover", "definition"), every=False):
    """Queries at each word (before, on, inside, last, after), or at every column."""
    out = []
    for n, line in enumerate(lines_of(text)):
        if every:
            columns = range(width(line) + 2)
        else:
            columns = sorted({c for m in WORD.finditer(line) for s in [width(line[:m.start()])] for c in (s - 1, s, s + 1, s + len(m[0]) - 1, s + len(m[0])) if c >= 0})
        out += [query(k, uri, n, c) for k in kinds for c in columns]
    return out


# --- groups -------------------------------------------------------------------------------

def protocol(run):
    """The scenarios of crates/telos-lsp/tests/protocol.rs, with what they assert."""
    def play(name, *messages):
        return run.session(name, START + list(messages) + END)[1][1:-1]
    out = play("diagnostics_are_versioned", opened(MAIN, '// comment\r\nfn main() { "😀" + missing }'), changed(MAIN, 3, "fn main() {"),
               changed(MAIN, 2, "fn main() { old }"), changed(MAIN, 4, "fn main() { 42 }"), closed(MAIN), query("hover", MAIN, 0, 3))
    found = out[0]["params"]["diagnostics"]
    assert len(out) == 5 and [d["code"] for d in found] == ["type-mismatch", "unknown-name"] and found[1]["severity"] == 1
    assert found[1]["range"] == {"start": {"line": 1, "character": 19}, "end": {"line": 1, "character": 26}}
    assert out[1]["params"]["version"] == 3 and out[1]["params"]["diagnostics"][0]["code"] == "syntax"
    assert out[2]["params"] == {"uri": MAIN, "version": 4, "diagnostics": []} and out[3]["params"] == {"uri": MAIN, "diagnostics": []}
    assert out[4]["result"] is None
    out = play("warnings_and_incomplete", opened(MAIN, "effect Ask = | Get(n: Int) -> Int\nimpl x() for Ask { Get(1) => 1\n Get(2) => 2\n}"),
               changed(MAIN, 2, "effect A = | Get -> Int\neffect B = | Get -> Int\nfn f(x) { let n = x.Get\n g(x) }\nfn g(y: A) -> Int { f(y) }"))
    assert [o["params"]["diagnostics"][0]["severity"] for o in out] == [2, 3]
    out = play("inferred_signature_and_definition", opened(MAIN, "effect Die = | Roll -> Int\nfn roll() { Die.Roll }\nfn main() { roll() }\nfn local(roll: Int) { roll }\n// roll"),
               query("hover", MAIN, 2, 13), query("definition", MAIN, 2, 13), query("definition", MAIN, 1, 12), query("hover", MAIN, 3, 22),
               query("definition", MAIN, 4, 3), changed(MAIN, 2, "fn main() {"), query("hover", MAIN, 2, 13))
    assert out[1]["result"]["contents"]["value"] == "roll: fn() -> Int requires { Die }"
    assert out[2]["result"]["range"]["start"] == {"line": 1, "character": 3} and out[3]["result"]["range"]["start"] == {"line": 0, "character": 7}
    assert [out[i]["result"] for i in (4, 5, 7)] == [None] * 3
    math = "file:///work%20tree/math.telos"
    out = play("std_and_open_imports", opened(MAIN, "import std/int\nfn main() { int.abs(-2) }"), query("hover", MAIN, 1, 17), changed(MAIN, 2, "import math\nfn main() { math.add(1) }"),
               opened(math, "pub fn add(n: Int) { n + 1 }"), query("definition", MAIN, 1, 17), changed(math, 2, "pub fn add(n: String) { n }"), closed(math))
    assert out[1]["result"]["contents"]["value"] == "abs: fn(Int) -> Int" and out[2]["params"]["diagnostics"][0]["code"] == "unresolved-module"
    assert out[3]["params"] == {"uri": MAIN, "version": 2, "diagnostics": []} and out[5]["result"]["uri"] == math
    assert out[5]["result"]["range"]["start"] == {"line": 0, "character": 7}
    assert out[6]["params"]["diagnostics"][0]["code"] == "type-mismatch" and out[9]["params"]["diagnostics"][0]["code"] == "unresolved-module"
    _, out = run.session("invalid_requests", [query("hover", MAIN, 1, 2), *START, {"id": 1, "method": "textDocument/hover", "params": {}}, {"id": 2, "method": "unknown"},
                                              {"id": 3, "method": "shutdown"}, query("definition", MAIN, 1, 2), {"method": "exit"}])
    assert [out[i]["error"]["code"] for i in (0, 2, 3, 5)] == [-32002, -32602, -32601, -32600]


def outcome(binary, data):
    try:
        code, out = answers(binary, data)
        return code, [{k: v for k, v in m.items() if k != "jsonrpc"} for m in out]
    except Exception as e:
        return "unreadable", repr(e)


def raw(run):
    """Damaged streams and odd messages. `same` ones agree; `fixed` ones are Rust's faults."""
    init = frame(START[0])
    live = frame({"id": 9, "method": "nope"})
    alive = {"id": 9, "error": {"code": -32601, "message": "nope"}}
    good = frame(opened(MAIN, "fn main() { 1 }"))
    hover = lambda params, id=5: frame({"id": id, "method": "textDocument/hover", "params": params})
    where = {"textDocument": {"uri": MAIN}, "position": {"line": 0, "character": 3}}
    same = {
        "nothing": b"", "exit at once": frame({"method": "exit"}), "exit without shutdown": init + frame({"method": "exit"}),
        "shutdown and exit": init + frame(END[0]) + frame(END[1]), "end without exit": init, "shutdown without exit": init + frame(END[0]),
        "messages after exit": init + frame(END[1]) + live, "shutdown twice": init + frame(END[0]) * 2 + frame(END[1]),
        "shutdown before initialize": frame(END[0]) + frame(END[1]), "initialize twice": init * 2 + live, "initialize after shutdown": init + frame(END[0]) + init,
        "open before initialize": good + init + hover(where), "open after shutdown": init + frame(END[0]) + good + frame(END[1]),
        "other headers": b"Content-Type: application/vscode-jsonrpc; charset=utf-8\r\n" + init + b"content-LENGTH: " + live.removeprefix(b"Content-Length: "),
        "the last length counts": b"Content-Length: 3\r\n" + init, "no space after the colon": init.replace(b": ", b":", 1), "bare newlines": init.replace(b"\r\n", b"\n"),
        "no length": b"X: 1\r\n\r\n{}", "empty header": b"\r\n", "a length that is no number": b"Content-Length: two\r\n\r\n{}", "a negative length": b"Content-Length: -2\r\n\r\n{}",
        "a header without colon": b"Content-Length\r\n\r\n", "a header that is not UTF-8": b"X: \xff\r\n" + init, "ends in a header": b"Content-Le", "ends after a header": b"Content-Length: 2\r\n",
        "ends in the content": init[:-3], "a length too long": init + b"Content-Length: 100\r\n\r\n{}",
        "string id": init + frame({"id": "a\"\\\u0001é😀", "method": "nope"}), "negative id": init + frame({"id": -2147483648, "method": "nope"}), "largest id": init + frame({"id": 2147483647, "method": "nope"}),
        "id null": init + frame({"id": None, "method": "nope"}) + live, "id with a fraction": init + frame({"id": 1.5, "method": "nope"}) + live, "id too large": init + frame({"id": 2147483648, "method": "nope"}) + live,
        "id true": init + frame({"id": True, "method": "nope"}) + live, "an answer": init + frame({"id": 1, "result": 3}) + frame({"id": 1, "result": None}) + frame({"id": 1, "error": {"code": 1, "message": "x"}}) + live,
        "unknown notifications": init + frame(note("$/cancelRequest", id=1)) + frame({"method": "$/x"}) + live, "method with an escape": init + frame(b'{"id":1,"method":"textDocument\\/\\u0068over","params":{}}'),
        "spaces in the JSON": init + frame(b' {\n"id" : 1 ,\t"method":"nope"\r\n} '), "no jsonrpc": init + frame(b'{"id":1,"method":"nope"}'),
    }
    for key, bad in {"no params": None, "params null": {}, "no position": {"textDocument": {"uri": MAIN}}, "no document": {"position": where["position"]}, "uri null": {**where, "textDocument": {"uri": None}},
                     "line negative": {**where, "position": {"line": -1, "character": 0}}, "line text": {**where, "position": {"line": "0", "character": 0}}, "line with a fraction": {**where, "position": {"line": 0.0, "character": 0}},
                     "line too large": {**where, "position": {"line": 4294967296, "character": 0}}, "line largest": {**where, "position": {"line": 4294967295, "character": 4294967295}}, "no character": {**where, "position": {"line": 0}},
                     "more fields": {**where, "workDoneToken": 1}, "another document": {**where, "textDocument": {"uri": "file:///other"}}}.items():
        for kind in ("hover", "definition"):
            same[f"{kind}, {key}"] = init + good + frame({"id": 5, "method": f"textDocument/{kind}", **({} if bad is None else {"params": bad})})
    doc = {"uri": MAIN, "languageId": "telos", "version": 1, "text": "fn main() { x }"}
    for key, bad in {"no uri": {k: v for k, v in doc.items() if k != "uri"}, "no language": {k: v for k, v in doc.items() if k != "languageId"}, "no version": {k: v for k, v in doc.items() if k != "version"},
                     "no text": {k: v for k, v in doc.items() if k != "text"}, "version null": {**doc, "version": None}, "version text": {**doc, "version": "1"}, "version large": {**doc, "version": 2 ** 31}, "version negative": {**doc, "version": -5}, "text null": {**doc, "text": None}}.items():
        same["open, " + key] = init + frame(note("textDocument/didOpen", textDocument=bad)) + hover(where)
    vid = {"uri": MAIN, "version": 2}
    whole = {"text": "fn main() { y }"}
    zero = {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 0}}
    for key, (d, c) in {"none": (vid, []), "two": (vid, [{"text": "fn main() { a }"}, whole]), "ranged": (vid, [{**whole, "range": zero}]), "ranged and whole": (vid, [{**whole, "range": zero}, whole]), "range null": (vid, [{**whole, "range": None}]),
                        "range length": (vid, [{**whole, "rangeLength": 4}]), "range length null": (vid, [{**whole, "rangeLength": None}]), "range length text": (vid, [{**whole, "rangeLength": "4"}]), "no text": (vid, [{}]), "no text first": (vid, [{}, whole]),
                        "text null": (vid, [{"text": None}]), "same version": ({**vid, "version": 1}, [whole]), "older version": ({**vid, "version": 0}, [whole]), "version null": ({**vid, "version": None}, [whole]), "no version": ({"uri": MAIN}, [whole]),
                        "another document": ({**vid, "uri": "file:///other"}, [whole]), "changes null": (vid, None), "changes object": (vid, whole), "changes of text": (vid, ["x"])}.items():
        same["change, " + key] = init + good + frame(note("textDocument/didChange", textDocument=d, contentChanges=c)) + hover(where)
    same["close twice"] = init + good + frame(closed(MAIN)) * 2 + hover(where)
    same["close, no uri"] = init + good + frame(note("textDocument/didClose", textDocument={})) + hover(where)
    same["open twice"] = init + good + frame(opened(MAIN, "fn main() { z }", 0)) + frame(changed(MAIN, 1, "fn main() { 3 }"))
    same["params of open null"] = init + frame({"method": "textDocument/didOpen", "params": None}) + frame({"method": "textDocument/didOpen"}) + live
    for name, data in same.items():
        r, b = outcome(run.args.rust, data), outcome(run.args.blood, data)
        run.sessions += 1
        if r != b:
            run.fail(f"raw, {name}", f"\n  rust  {r}\n  blood {b}")
    parse, invalid, spaced = -32700, -32600, "file:///a b/main.telos"
    fixed = {
        # name: the stream, Rust's exit status and what Blood says before going on.
        "JSON cut short": (frame(b"{"), 1, parse), "empty content": (frame(b""), 1, parse), "content that is not UTF-8": (frame(b'"\xff"'), 1, parse), "text after the JSON": (frame(b'{"method":"x"} {}'), 1, parse),
        "a control character in a string": (frame(b'{"method":"\n"}'), 1, parse), "nesting past 128": (frame(b'{"method":"x","params":' + b"[" * 200 + b"]" * 200 + b"}"), 1, parse),
        "a number": (frame(b"3"), 1, invalid), "no method": (frame(b'{"id":1}'), 1, invalid), "method null": (frame(b'{"id":1,"method":null}'), 1, invalid), "a batch": (frame(b'[{"id":1,"method":"nope"}]'), 1, invalid),
        # JSON.stringify writes half a pair of an emoji being typed as an escape.
        "half a surrogate pair": (frame(b'{"method":"x","params":"\\ud83d"}'), 1, None),
    }
    for name, (data, code, error) in fixed.items():
        r, b = outcome(run.args.rust, init + data + live), outcome(run.args.blood, init + data + live)
        said = [(m["id"], m["error"]["code"]) for m in b[1][1:-1]]
        if r[0] != code or len(r[1]) != 1 or b[0] != 0 or b[1][-1] != alive or said != ([(None, error)] if error else []):
            run.fail(f"fixed, {name}", f"\n  rust  {r}\n  blood {b}")
        run.known["damaged message survived"] += 1
    for name, size, code in [("a length past memory", b"99999999999999", -6), ("a length past the address space", b"18446744073709551615", 101)]:
        data = b"Content-Length: " + size + b"\r\n\r\n{}"
        r, b = outcome(run.args.rust, data), outcome(run.args.blood, data)
        if r[0] != code or b != (1, []):
            run.fail(f"fixed, {name}", f"\n  rust  {r}\n  blood {b}")
        run.known["crash on a length"] += 1
    data = init + frame(opened(spaced, "fn main() { 1 }")) + hover({**where, "textDocument": {"uri": spaced}})
    r, b = outcome(run.args.rust, data), outcome(run.args.blood, data)
    if len(r[1]) != 2 or r[1][1]["error"]["code"] != -32602 or b[1][1]["params"]["uri"] != spaced or b[1][2]["result"]["contents"]["value"] != "main: fn() -> Int":
        run.fail("fixed, a URI with a space", f"\n  rust  {r}\n  blood {b}")
    run.known["URI Rust cannot parse"] += 1
    rng = random.Random(run.args.seed)
    data = init + good + b"".join(frame(changed(MAIN, v, f"fn main() {{ '😀{v}' }}")) + hover(where) for v in range(2, 40)) + frame(END[0]) + frame(END[1])
    for most in (1, 7, 200):
        with subprocess.Popen([run.args.blood], stdin=subprocess.PIPE, stdout=subprocess.PIPE) as p:
            at = 0
            while at < len(data):
                step = rng.randint(1, most)
                p.stdin.write(data[at:at + step])
                p.stdin.flush()
                at += step
            p.stdin.close()
            if p.stdout.read() != subprocess.run([run.args.blood], input=data, capture_output=True).stdout:
                run.fail("raw, input in pieces", f"of at most {most} bytes")


def files(run):
    """Open, change, close and save every program of the repository, its imports open before or after."""
    rng = random.Random(run.args.seed)
    for path in programs():
        text, uri = read(path), uri_of(path)
        others = [opened(uri_of(p), read(p)) for p in imports(path)]
        cut = rng.randrange(len(text) + 1)
        broken = text[:cut] + text[cut + rng.randrange(1, 40):]
        steps = [saved(uri), changed(uri, 2, text), changed(uri, 3, broken), query("hover", uri, 0, 0), changed(uri, 5, text + "\nfn added_last() { missing }\n"), saved(uri), changed(uri, 4, "stale"), closed(uri)]
        run.session(str(path.relative_to(ROOT)), START + others + [opened(uri, text)] + steps + [closed(m["params"]["textDocument"]["uri"]) for m in others] + END)
        if others:
            run.session(f"{path.relative_to(ROOT)}, imports late", START + [opened(uri, text)] + others + around(uri, text)[::7] + END)


def hover(run):
    """Every column of examples/ and std/, every word of the other programs."""
    for path in programs():
        text, uri = read(path), uri_of(path)
        near = path.relative_to(ROOT).parts[0] in ("examples", "std")
        run.session(str(path.relative_to(ROOT)), START + [opened(uri_of(p), read(p)) for p in imports(path)] + [opened(uri, text)] + around(uri, text, every=near) + END)


def utf16(run):
    """The same with letters of 1 to 4 bytes in every string and comment, tabs, CR LF, and no last newline."""
    marks = ["é", "漢", "😀", "a😀é", "\u0301", "\ufeff", "👩\u200d💻", "\u2028"]
    for i, path in enumerate(programs("examples/", "std/", "conformance/extensions/")):
        text = re.sub(r'(?<!")"(?=[^"\n]*")(?!")', lambda m: '"' + marks[(m.start() + i) % len(marks)], read(path))
        text = re.sub(r"//", lambda m: "// " + marks[(m.start() + i) % len(marks)], text)
        if i % 2:
            text = text.replace("\n", "\r\n")
        if i % 3 == 0:
            text = text.rstrip()
        uri = uri_of(path)
        run.session(f"{path.relative_to(ROOT)} in UTF-16", START + [opened(uri_of(p), read(p)) for p in imports(path)] + [opened(uri, text)] + around(uri, text) + END)
    text = 'error Gone(id: Int)\nfn f(s: String, n: Int) { n }\nfn main() { f("😀é漢", f("👩\u200d💻", 1)) + f("\U0001f600", missing) }\nfn g(x) { match x { "😀" => Err(Gone(1))\n _ => Ok(f("é", 2)) } }\nfn h(x) { match g(x) { Ok(n) => n\n Err(Gone(n)) => f("漢", n) } }\n'
    run.session("names after wide letters", START + [opened(MAIN, text)] + around(MAIN, text, every=True) + END)


def typing(run):
    """Files typed from the first line to the last, asked about on the way."""
    for path in programs("examples/", "std/"):
        text, uri = read(path), uri_of(path)
        points = [m.end() for m in re.finditer(r"\s|\(|\{", text)]
        points = points[::max(1, len(points) // 60)]
        messages = [opened(uri_of(p), read(p)) for p in imports(path)] + [opened(uri, "", 0)]
        for v, end in enumerate(points + [len(text)]):
            part = text[:end]
            messages += [changed(uri, v + 1, part), query("hover", uri, part.count("\n"), max(0, width(part.split("\n")[-1]) - 1)), query("definition", uri, part.count("\n") // 2, 3)]
        run.session(f"{path.relative_to(ROOT)} typed", START + messages + END)


def damaged(rng, text):
    """One edit: words and symbols dropped, doubled, swapped or replaced."""
    tokens = re.findall(r"\w+|\s+|[^\w\s]", text)
    for _ in range(rng.choice([1, 1, 1, 2, 5])):
        if len(tokens) < 3:
            break
        i, j = rng.randrange(len(tokens)), rng.randrange(len(tokens))
        kind = rng.randrange(6)
        if kind == 0: del tokens[i]
        elif kind == 1: tokens.insert(i, tokens[j])
        elif kind == 2: tokens[i], tokens[j] = tokens[j], tokens[i]
        elif kind == 3: tokens[i] = tokens[j]
        elif kind == 4: del tokens[i:i + rng.randrange(1, 12)]
        else: tokens[i] = rng.choice(["{", "}", "(", ")", "\n", "=>", "match", "fn", "😀", '"', "..", ".", "?", "!", "import std/int\n", "Err", "given"])
    return "".join(tokens)


def edits(run):
    """Random edits of every program, each from the last state or from the start, with questions between."""
    rng = random.Random(run.args.seed)
    paths = programs()
    for n in range(run.args.edits):
        path = rng.choice(paths)
        text, uri = read(path), uri_of(path)
        messages, now = [opened(uri_of(p), read(p)) for p in imports(path)] + [opened(uri, text)], text
        for v in range(2, 12):
            now = damaged(rng, now if rng.random() < 0.5 else text)
            messages.append(changed(uri, v, now))
            words = around(uri, now)
            messages += rng.sample(words, min(len(words), 15))
        run.session(f"{path.relative_to(ROOT)}, edits {n} of seed {run.args.seed}", START + messages + END)


MODULES = {
    "a": ["import b\nimport c as other\nfn main() { b.f(other.g()) }", "import b.{f, Gone}\nfn main(x) { match x { Gone(n) => f(n)\n _ => 0 } }", "import b\nfn main(x) { match x { b.Gone(n) => b.f(n)\n _ => 1 } }\nfn ask(x) { match x { b.Ask.Get => 1 } }",
          "fn main() { 1 }", "import a\nfn main() { 1 }", "import missing\nimport std/nothing\nfn main() { 1 }", "import b\nfn main() { b.Ask.Get }\nfn h(k: b.Ask) { b.count() }", "import std/int\nimport b\nfn main() { int.abs(b.f(1)) }"],
    "b": ["pub error Gone(id: Int)\npub effect Ask = | Get -> Int\npub fn f(n: Int) -> Int { n }\npub machine count() {\n    effect = Next -> Int\n    state = Int\n    initial 0\n    n, Next => (n + 1, n)\n}", "import c\npub fn f(n) { c.g() + n }",
          "pub fn f(n: String) { n }\npub error Gone(id: Int)", "pub fn f(", "import a\npub fn f(n) { n }", "fn f(n) { n }", "pub import c.{g as f}", "import std/int\npub fn f(n: Int) { int.abs(n) }"],
    "c": ["pub fn g() { 1 }", "import a\npub fn g() { 1 }", "pub fn g() { missing }", "import b\npub fn g() { b.f(1) }", "pub fn g() -> String { 1 }", "\u00e9"],
    "sub/d": ["import b\nfn main() { b.f(1) }", "import sub/d\nfn main() { 1 }"],
}


def workspaces(run):
    """Modules opened, changed and closed in any order: broken, cyclic, private, missing, renamed."""
    rng = random.Random(run.args.seed)
    for n in range(run.args.edits):
        root = rng.choice(["file:///w", "file:///work%20tree", "untitled:x", "file://", "vscode-remote://ssh%2Bhost/home/a@b", "file:///c%3A/%C3%A9"])
        messages, version, texts = [], 0, {}
        for _ in range(25):
            name = rng.choice(list(MODULES))
            uri, version = f"{root}/{name}.telos", version + 1
            what = rng.random()
            if name not in texts or what < 0.1:
                texts[name] = rng.choice(MODULES[name])
                messages.append(opened(uri, texts[name], version))
            elif what < 0.7:
                texts[name] = rng.choice(MODULES[name])
                messages.append(changed(uri, version, texts[name]))
            elif what < 0.85:
                del texts[name]
                messages.append(closed(uri))
            for name in rng.sample(sorted(texts), min(2, len(texts))):
                messages += rng.sample(around(f"{root}/{name}.telos", texts[name]), 3) if texts[name] != "\u00e9" else []
        run.session(f"workspace {n} of seed {run.args.seed}", START + messages + END)
    run.session("entry without a directory", START + [opened("untitled:one", "import b\nfn main() { b.f(1) }"), opened("untitled:b", "pub fn f(n) { n }"), query("hover", "untitled:b", 0, 7)] + END)


def large(run):
    """Large documents, read in many pieces."""
    functions = "".join(f"/// Step {i} 😀\nfn step{i}(n: Int) -> Int {{ step{max(0, i - 1)}(n) + {i} }}\n" for i in range(3000))
    run.session("3,000 functions", START + [opened(MAIN, functions), *[query(k, MAIN, 2 * i + 1, c) for i in range(0, 3000, 50) for k in ("hover", "definition") for c in (4, 32)], changed(MAIN, 2, functions + "fn bad() { nowhere }")] + END)
    comment = "fn main() { 1 }\n" + "// 漢字 and 😀 and é\n" * 400000
    run.session("a 10 MB comment", START + [opened(MAIN, comment), query("hover", MAIN, 0, 4), changed(MAIN, 2, comment + "fn f() { x }"), query("definition", MAIN, 400001, 3)] + END)
    run.session("a line of 2 MB", START + [opened(MAIN, 'fn main() { "' + "😀" * 500000 + '" + missing }')] + END)
    run.session("many errors", START + [opened(MAIN, "".join(f"fn f{i}() {{ missing{i} }}\n" for i in range(5000)))] + END)
    run.session("deep nesting", START + [opened(MAIN, "fn main() { " + "(" * 5000 + "1" + ")" * 5000 + " }")] + END)


def latency(args):
    """Milliseconds from a change to its diagnostics, for one letter typed at the end of a comment."""
    largest = sorted(programs("std/"), key=lambda p: -p.stat().st_size)[:2]
    for path in largest + [ROOT / "examples/checkers/checkers.telos", ROOT / "examples/atm.telos"]:
        text, uri = read(path), uri_of(path)
        shown = []
        for binary in (args.rust, args.blood):
            with subprocess.Popen([binary], stdin=subprocess.PIPE, stdout=subprocess.PIPE) as p:
                def ask(*messages):
                    p.stdin.write(b"".join(frame(m) for m in messages))
                    p.stdin.flush()
                    size = int(p.stdout.readline().split(b": ")[1])
                    p.stdout.readline()
                    return p.stdout.read(size)
                ask(START[0])
                ask(opened(uri, text))
                took = []
                for v in range(2, 2 + args.runs):
                    began = time.perf_counter()
                    ask(changed(uri, v, f"{text}\n// {'x' * (v % 40)}"))
                    took.append((time.perf_counter() - began) * 1000)
                ask(END[0])
                p.stdin.write(frame(END[1]))
            took.sort()
            shown.append(f"median {took[len(took) // 2]:.2f} ms, 95% {took[len(took) * 95 // 100]:.2f} ms")
        print(f"{path.relative_to(ROOT)} ({len(text.encode())} bytes): Rust {shown[0]}; Blood {shown[1]}")


GROUPS = [protocol, raw, files, hover, utf16, typing, edits, workspaces, large]


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--rust", default=str(ROOT / "target/release/telos-lsp"))
    p.add_argument("--blood", default=str(ROOT / "blood/out/telos-lsp"))
    p.add_argument("--seed", type=int, default=1)
    p.add_argument("--edits", type=int, default=100, help="random sessions of `edits` and `workspaces`")
    p.add_argument("--without-widths", action="store_true", help="count apart what differs in programs with Int8 to UInt64, until the checker has them")
    p.add_argument("--latency", action="store_true", help="time a change instead")
    p.add_argument("--runs", type=int, default=100, help="changes timed for each program")
    p.add_argument("groups", nargs="*", metavar="GROUP")
    args = p.parse_args()
    if args.latency:
        return latency(args)
    unknown = set(args.groups) - {g.__name__ for g in GROUPS}
    if unknown:
        sys.exit(f"no such group: {', '.join(unknown)}")
    failed = 0
    for group in GROUPS:
        if args.groups and group.__name__ not in args.groups:
            continue
        run, began = Run(args), time.perf_counter()
        group(run)
        known = "".join(f", {n} {k}" for k, n in sorted(run.known.items()))
        print(f"{group.__name__}: {run.sessions} sessions, {run.messages} messages, {run.hits} names resolved by both, {run.failed} differ{known} ({time.perf_counter() - began:.0f} s)", flush=True)
        failed += run.failed
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    main()
