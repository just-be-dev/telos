#!/usr/bin/env python3
"""Collect Telos programs written inside Rust tests and Markdown, as a second corpus.

    python3 tools/extract_programs.py OUTDIR

Every string literal in the crates that holds a declaration, and every ```telos block, is
written to its own file. Many are not whole programs; both binaries see the same text.
"""
import glob, hashlib, os, re, sys

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
DECL = re.compile(r"^\s*(pub\s+)?(fn|effect|error|type|impl|machine)\s+\w", re.M)
ESC = {"n": "\n", "t": "\t", "r": "\r", '"': '"', "\\": "\\", "0": "\0", "'": "'"}


def literals(text):
    for m in re.finditer(r'r(#*)"(.*?)"\1', text, re.S):
        yield m[2]
    text = re.sub(r'r(#*)".*?"\1', '""', text, flags=re.S)
    for m in re.finditer(r'"((?:[^"\\]|\\.)*)"', text, re.S):
        s = re.sub(r"\\\n\s*", "", m[1])
        s = re.sub(r"\\u\{([0-9a-fA-F]+)\}", lambda u: chr(int(u[1], 16)), s)
        yield re.sub(r"\\(.)", lambda e: ESC.get(e[1], e[1]), s, flags=re.S)


out = sys.argv[1]
os.makedirs(out, exist_ok=True)
seen = set()
for f in sorted(glob.glob(os.path.join(ROOT, "crates/**/*.rs"), recursive=True)):
    for s in literals(open(f).read()):
        if DECL.search(s) and "{}" not in s.split("\n")[0]:
            seen.add((os.path.basename(os.path.dirname(os.path.dirname(f))) + "-" + os.path.basename(f)[:-3], s))
for f in sorted(glob.glob(os.path.join(ROOT, "**/*.md"), recursive=True)):
    if "node_modules" in f: continue
    for m in re.finditer(r"```telos[^\n]*\n(.*?)```", open(f).read(), re.S):
        seen.add(("md-" + os.path.basename(f)[:-3], m[1]))
for where, s in seen:
    name = f"{where}-{hashlib.sha1(s.encode()).hexdigest()[:8]}.telos"
    open(os.path.join(out, name), "w").write(s)
print(len(seen))
