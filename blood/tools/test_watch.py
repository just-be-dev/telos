#!/usr/bin/env python3
"""`telos check --watch` and `telos run --watch` on real files: what they print after each save. When a change counts is
tested in watch/files_tests.blood, and what becomes of a run in cli/exec_watch_tests.blood.

    blood build telos.main -o out/telos && python3 -I tools/test_watch.py [--bin out/telos]
"""
import argparse
import itertools
import os
import selectors
import subprocess
import sys
import tempfile
import time

GOOD = "pub fn f() -> Int { %d }\n"
QUIET = 0.1  # seconds that files rest before they are built: QUIET_NS in watch/files.blood


def write(path, text):
    os.makedirs(os.path.dirname(path) or ".", exist_ok=True)
    with open(path, "w") as f:
        f.write(text)


def replace(path, text):
    write("new.tmp", text)
    os.rename("new.tmp", path)


def recreate(path, text):
    os.remove(path)
    time.sleep(0.3)
    write(path, text)


numbers = itertools.count(4)


def many(path):
    """Three saves that make one build. Whether they were too far apart for that, on a machine that is busy."""
    late = False
    for text in (GOOD % next(numbers), "pub fn", GOOD % next(numbers)):
        began = time.monotonic()
        write(path, text)
        time.sleep(0.03)
        late |= time.monotonic() - began > QUIET / 2
    return late


LOG = "effect Log = | Ev(label: String) -> Int\n"
BUSY = LOG + 'fn main() requires Log { bracket(fn { () }, fn(_) { Log.Ev("%s")\n () }, fn(_) { while true { () } }) }\n'


def say(text):
    process.stdin.write(text.encode())
    process.stdin.flush()


# What happens, and the lines that must follow, exactly.
CHECK = [
    (lambda: None, ["main.telos: verified", "telos: watching 2 files, Ctrl-C to stop"]),
    (lambda: write("util/a.telos", 'pub fn f() -> Int { "a" }\n'),
     ["telos: ./util/a.telos changed", "./util/a.telos:1:19: error[type-mismatch]: f returns: expected Int, found String", "    1:15  Int  the declared result", "main.telos: rejected"]),
    (lambda: replace("util/a.telos", GOOD % 2), ["telos: ./util/a.telos changed", "main.telos: verified"]),
    (lambda: recreate("util/a.telos", GOOD % 3), ["telos: ./util/a.telos changed", "main.telos: verified"]),
    # The same text again is no change.
    (lambda: replace("util/a.telos", GOOD % 3), []),
    (lambda: many("util/a.telos"), ["telos: ./util/a.telos changed", "main.telos: verified"]),
    (lambda: write("other.telos", "fn"), []),
    # An import that names no file is watched for.
    (lambda: write("main.telos", "import util/b\nfn main() { b.g() }\n"),
     ["telos: main.telos changed", "main.telos:1:8: error[unresolved-module]: cannot resolve module util/b: no file ./util/b.telos", "main.telos: rejected"]),
    (lambda: write("util/b.telos", "pub fn g() { 1 }\n"), ["telos: ./util/b.telos changed", "main.telos: verified"]),
    # No longer imported.
    (lambda: write("util/a.telos", "nonsense"), []),
    (lambda: os.remove("main.telos"),
     ["telos: main.telos changed", "main.telos: error[read]: No such file or directory (os error 2)"]),
    (lambda: write("main.telos", "fn main() { 1 }\n"), ["telos: main.telos changed", "main.telos: verified"]),
]


RUN = [
    (lambda: None, ["telos: watching 2 files, Ctrl-C to stop", '? Log.Ev("name")']),
    (lambda: say("x\n4\n"), ["telos: answer refused: answer `x`: `x` is not a literal; write a String in double quotes, e.g. '\"x\"'", '? Log.Ev("name")', "5"]),
    (lambda: replace("util/b.telos", "pub fn g(n: Int) { n + 2 }\n"), ["telos: ./util/b.telos changed", '? Log.Ev("name")']),
    # The run that waits is cancelled.
    (lambda: write("run.telos", BUSY % "one"), ["telos: run.telos changed", "run.telos: cancelled"]),
    (lambda: write("run.telos", "fn main() { 1 + true }\n"),
     ["telos: run.telos changed", "run.telos:1:17: error[type-mismatch]: + operand: expected Int, found Bool", "run.telos: rejected"]),
    # The refused program left it running. Cleanup asks, and the next program starts once it has ended.
    (lambda: replace("run.telos", BUSY % "two"), ["telos: run.telos changed", '? Log.Ev("one")']),
    (lambda: say("0\n"), ["run.telos: cancelled"]),
    (lambda: write("run.telos", LOG + "fn main() { 7 }\n"), ["telos: run.telos changed", '? Log.Ev("two")']),
    (lambda: process.stdin.close(),
     ["telos: cleanup abandoned: a release waits on Log.Ev and no answer can follow; the remaining releases do not run", "7"]),
    (lambda: write("run.telos", LOG + "fn main() { 8 }\n"), ["telos: run.telos changed", "8"]),
]


def play(args, steps):
    """Run `telos ARGS` through `steps`; what went wrong is the end of it."""
    global process
    process = subprocess.Popen(args, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
    os.set_blocking(process.stdout.fileno(), False)
    ready = selectors.DefaultSelector()
    ready.register(process.stdout, selectors.EVENT_READ)

    def said(wanted):
        text, deadline = "", time.monotonic() + (5 if wanted else 0.6)
        quiet = None
        # Wait for the lines, then a little longer for one too many.
        while time.monotonic() < (quiet or deadline):
            if ready.select(0.05):
                text += (process.stdout.read() or b"").decode()
            if wanted and quiet is None and text.count("\n") >= len(wanted):
                quiet = time.monotonic() + 0.4
        return text.splitlines()

    try:
        for i, (act, wanted) in enumerate(steps):
            for _ in range(20):
                late = act() is True
                got = said(wanted)
                if got == wanted or not late:
                    break
            if got != wanted:
                sys.exit(f"{args[1]}, step {i}: expected {wanted}, got {got}")
    finally:
        process.kill()


def main():
    args = argparse.ArgumentParser()
    args.add_argument("--bin", default="out/telos")
    binary = os.path.abspath(args.parse_args().bin)
    with tempfile.TemporaryDirectory() as folder:
        os.chdir(folder)
        write("util/a.telos", GOOD % 1)
        write("main.telos", "import util/a {f}\nfn main() -> Int { f() }\n")
        play([binary, "check", "--watch", "main.telos"], CHECK)
        write("util/b.telos", "pub fn g(n: Int) { n + 1 }\n")
        write("run.telos", "import util/b {g}\n" + LOG + 'fn main() { g(Log.Ev("name")) }\n')
        play([binary, "run", "--watch", "--grant", "Log", "run.telos"], RUN)
        os.chdir("/")
    print(f"{len(CHECK) + len(RUN)} steps")


main()
