#!/usr/bin/env python3
"""`telos check --watch` on real files: what it prints after each save. When a change counts is tested in
watch/files_tests.blood.

    blood build telos.main -o out/telos && python3 -I tools/test_watch.py [--bin out/telos]
"""
import argparse
import os
import selectors
import subprocess
import sys
import tempfile
import time

GOOD = "pub fn f() -> Int { %d }\n"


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


def many(path, texts):
    for text in texts:
        write(path, text)
        time.sleep(0.03)


# What happens, and the lines that must follow, exactly.
STEPS = [
    (lambda: None, ["main.telos: verified", "telos: watching 2 files, Ctrl-C to stop"]),
    (lambda: write("util/a.telos", 'pub fn f() -> Int { "a" }\n'),
     ["telos: ./util/a.telos changed", "./util/a.telos:1:19: error[type-mismatch]: f returns: expected Int, found String", "main.telos: rejected"]),
    (lambda: replace("util/a.telos", GOOD % 2), ["telos: ./util/a.telos changed", "main.telos: verified"]),
    (lambda: recreate("util/a.telos", GOOD % 3), ["telos: ./util/a.telos changed", "main.telos: verified"]),
    # The same text again is no change.
    (lambda: replace("util/a.telos", GOOD % 3), []),
    (lambda: many("util/a.telos", [GOOD % 4, "pub fn", GOOD % 5]), ["telos: ./util/a.telos changed", "main.telos: verified"]),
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


def main():
    args = argparse.ArgumentParser()
    args.add_argument("--bin", default="out/telos")
    binary = os.path.abspath(args.parse_args().bin)
    with tempfile.TemporaryDirectory() as folder:
        os.chdir(folder)
        write("util/a.telos", GOOD % 1)
        write("main.telos", "import util/a.{f}\nfn main() -> Int { f() }\n")
        p = subprocess.Popen([binary, "check", "--watch", "main.telos"], stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
        os.set_blocking(p.stdout.fileno(), False)
        ready = selectors.DefaultSelector()
        ready.register(p.stdout, selectors.EVENT_READ)
        try:
            for i, (act, wanted) in enumerate(STEPS):
                act()
                text, deadline = "", time.monotonic() + (5 if wanted else 0.6)
                quiet = None
                # Wait for the lines, then a little longer for one too many.
                while time.monotonic() < (quiet or deadline):
                    if ready.select(0.05):
                        text += (p.stdout.read() or b"").decode()
                    if wanted and quiet is None and text.count("\n") >= len(wanted):
                        quiet = time.monotonic() + 0.4
                if text.splitlines() != wanted:
                    sys.exit(f"step {i}: expected {wanted}, got {text.splitlines()}")
        finally:
            p.kill()
        os.chdir("/")
    print(f"{len(STEPS)} steps")


main()
