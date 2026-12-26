#!/usr/bin/env python3
"""Break programs and follow the advice: the errors of `telos check` against what they promise.

    blood build telos.main -o out/telos
    python3 -I tools/check_messages.py [--binary out/telos] [--show N] [FILE...]

`requires`: each `requires` clause of a program that checks is emptied. If that is an error, the error must be placed
in the code after the clause, its first place must be that position, its path must end at a request or a clause, and
the clause the help gives, pasted over the empty one, must make the program check again. Exit status 1 otherwise.
`names`: each use of a declared function is misspelled; the help must name the function.
"""
import argparse, collections, os, re, shutil, subprocess, sys, tempfile
from concurrent.futures import ThreadPoolExecutor

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
# Emptying the clause of its canonical implementation changes what `main` needs (differences/messages.md).
KNOWN = {"blood/check/corners/canonical-row-forward.telos"}
CLAUSE = re.compile(r"\brequires\s+(\{[^{}]*\}|[A-Z][\w.]*(?:<[^<>{}()]*>)?(?=\s))")
UNLISTED = re.compile(r"^(.*?):(\d+):(\d+): error\[requirements\]: (.*) needs (.*), which its signature doesn't list$")
PLACE = re.compile(r"^    (?:(.*):)?(\d+):(\d+) .*(needs \S+|asks for it|lists it)$")
HELP = re.compile(r"^    help: write `(.*?)`(?:, or handle |$)")
# Advice without a clause: an effect of another module, or type arguments that nothing decides.
UNWRITTEN = re.compile(r"is private to|list \S+ in the signature with the type")


def code(text):
    """`text` with comments and strings blanked, offsets kept."""
    return re.sub(r'"(?:\\.|[^"\\\n])*"|//[^\n]*', lambda m: " " * len(m[0]), text)


class Runner:
    def __init__(self, binary, tree):
        self.binary, self.tree = os.path.abspath(binary), tree

    def check(self, file, text):
        """The output for `file` with `text` in its place. Its imports are read beside it."""
        folder = os.path.dirname(os.path.join(self.tree, file))
        fd, path = tempfile.mkstemp(suffix=".telos", prefix="broken_", dir=folder)
        try:
            with os.fdopen(fd, "w") as f: f.write(text)
            r = subprocess.run([self.binary, "check", os.path.basename(path)], cwd=folder, capture_output=True, text=True, timeout=60)
            return r.returncode, r.stdout.replace(os.path.basename(path), "FILE").splitlines()
        finally:
            os.unlink(path)


def offset(text, line, column):
    lines = text.split("\n")
    prefix = lines[line - 1].encode("utf-16-le")[: 2 * (column - 1)].decode("utf-16-le")
    return sum(len(l) + 1 for l in lines[: line - 1]) + len(prefix)


def clause_case(run, file, text, status, m):
    broken = text[: m.start()] + "requires {}" + text[m.end() :]
    rc, out = run.check(file, broken)
    at = [i for i, l in enumerate(out) if UNLISTED.match(l) and l.startswith("FILE:")]
    if not at: return ("no error" if rc == status else "another error"), None
    helps = set()
    for i in at:
        head = UNLISTED.match(out[i])
        places = []
        for l in out[i + 1 :]:
            if not PLACE.match(l): break
            places.append(PLACE.match(l))
        if not places or (places[0][2], places[0][3]) != (head[2], head[3]): return "wrong", f"the first place is not the error's: {out[i]}"
        if places[-1][4] not in ("asks for it", "lists it"): return "wrong", f"the path does not end at a request: {out[i]}"
        if offset(broken, int(head[2]), int(head[3])) < m.start(): return "wrong", f"placed before its clause: {out[i]}"
        last = out[i + 1 + len(places)]
        if UNWRITTEN.search(last): return "no clause to write", None
        advice = HELP.match(last)
        if advice is None: return ("canonical", None) if "This implementation of" in out[i] else ("wrong", f"no advice: {out[i]}")
        helps.add(advice[1])
    if len(helps) != 1: return "wrong", f"advice differs: {helps}"
    clause = helps.pop()
    rc, after = run.check(file, text[: m.start()] + clause + text[m.end() :])
    if rc == status: return "fixed", None
    return "wrong", f"{m[0]!r} -> {clause!r}: " + " | ".join(l for l in after if not l.startswith("  "))[:400]


def name_case(run, file, text, m):
    name = m[1]
    typo = name[: len(name) // 2] + name[len(name) // 2 + 1 :]
    if re.search(rf"\b{typo}\b", code(text)): return "typo is a name", None
    rc, out = run.check(file, text[: m.start(1)] + typo + text[m.end(1) :])
    for i, l in enumerate(out):
        if l.endswith(f"Unknown name {typo}"):
            advice = out[i + 1] if i + 1 < len(out) else ""
            meant = re.match(r"    help: did you mean `([^`]+)`", advice)
            # Another name may be as near to the typo.
            return ("found" if meant[1] == name else "another name", None) if meant else ("wrong", f"{name} -> {typo}: {l} / {advice}")
    return "another error", None


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--binary", default=os.path.join(ROOT, "blood/out/telos"))
    p.add_argument("--show", type=int, default=20)
    p.add_argument("files", nargs="*")
    a = p.parse_args()
    listed = subprocess.run(["git", "ls-files", "*.telos"], cwd=ROOT, capture_output=True, text=True).stdout.split()
    files = [os.path.relpath(os.path.abspath(f), ROOT) for f in a.files] or listed
    tree = tempfile.mkdtemp(prefix="telos-messages-")
    try:
        for f in listed:
            os.makedirs(os.path.dirname(os.path.join(tree, f)), exist_ok=True)
            shutil.copy(os.path.join(ROOT, f), os.path.join(tree, f))
        run, counts, bad = Runner(a.binary, tree), collections.Counter(), []

        def cases(file):
            text = open(os.path.join(tree, file)).read()
            status, _ = run.check(file, text)
            if status not in (0, 2): return []
            blank, out = code(text), []
            for m in CLAUSE.finditer(blank):
                # Without a clause that names its evidence, the names are unknown too.
                if file not in KNOWN and m[1].strip("{} \n") and not re.search(r"\w\s*:", m[1]): out.append(("requires", file, *clause_case(run, file, text, status, re.compile(re.escape(text[m.start() : m.end()])).match(text, m.start()))))
            declared = set(re.findall(r"\bfn ([a-z]\w{4,})", blank))
            seen = set()
            for m in re.finditer(r"(?<![\w.])(?<!fn )([a-z]\w{4,})\(", blank):
                if m[1] in declared and m[1] not in seen:
                    seen.add(m[1])
                    out.append(("names", file, *name_case(run, file, text, m)))
            return out

        with ThreadPoolExecutor(os.cpu_count()) as pool:
            for found in pool.map(cases, files):
                for kind, file, verdict, why in found:
                    counts[kind, verdict] += 1
                    if verdict == "wrong": bad.append(f"{file}: {why}")
    finally:
        shutil.rmtree(tree)
    for b in bad[: a.show]: print(b)
    for (kind, verdict), n in sorted(counts.items()): print(f"{kind:9} {verdict}: {n}")
    sys.exit(1 if bad else 0)


main()
