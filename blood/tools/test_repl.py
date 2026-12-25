#!/usr/bin/env python3
"""The prompt of `telos repl` in a terminal: keys in, screen out. What needs no terminal is in
repl/repl_tests.blood and cli/repl_tests.blood.

    blood build telos.main -o out/telos && python3 -I tools/test_repl.py [--bin out/telos]
"""
import argparse
import os
import pty
import re
import select
import sys
import time

# What is typed, and what must appear after it.
STEPS = [
    ("", "> "),
    ("1 + 2\r", "3 : Int"),
    ("fn double(n: Int) {\r", ". "),
    ("    n * 2\r}\r", "defined double"),
    ("double(4)\r", "8 : Int"),
    # Up, and one digit changed.
    ("\x1b[A\x1b[D\x7f5\r", "10 : Int"),
    (":type double(4)\r", "Int"),
    ("effect Ask =\r  | Name -> String\r  | Age -> Int\r\r", "defined Ask"),
    ("(Ask.Name, Ask.Age)\r", "Expects String. Type plain text"),
    ("Ada\r", "Expects Int. Type a whole number"),
    ("old\r", "answer refused: Ask.Age expects an Int, like 42; got `old`"),
    ("36\r", '("Ada", 36) : (String, Int)'),
    ("Ask.Name\r", "answer> "),
    ("\x03", "cancelled"),
    ("fn spin() -> Int {\r while true {}\r 1 }\r", "defined spin"),
    ("spin()\r", "spin()"),
    ("\x03", "stopped"),
    ("nope\r", "[<input>:1:1]\r\n 1 │ nope\r\n   · ────\r\n"),
    (":defs\r", "fn spin() -> Int {"),
    (":reset\r:defs\r1\r", "1 : Int"),
    ("1 +\x03", "^C"),
    (":quit\r", ""),
]


def main():
    args = argparse.ArgumentParser()
    args.add_argument("--bin", default="out/telos")
    binary = os.path.abspath(args.parse_args().bin)
    pid, fd = pty.fork()
    if pid == 0:
        os.environ.update(TERM="xterm", LC_ALL="C.UTF-8")
        os.execv(binary, [binary, "repl"])
    seen = ""
    for keys, wanted in STEPS:
        # Drop what the previous step still printed: only what these keys cause counts.
        while keys and select.select([fd], [], [], 0.05)[0]:
            os.read(fd, 65536)
        os.write(fd, keys.encode())
        seen, deadline = "", time.monotonic() + 10
        while True:
            text = re.sub(r"\x1b\[[0-9;]*[A-Za-z]", "", seen)
            if (wanted and wanted in text) or time.monotonic() > deadline:
                break
            if select.select([fd], [], [], 0.05)[0]:
                try:
                    chunk = os.read(fd, 65536)
                except OSError:
                    break
                if not chunk:
                    break
                seen += chunk.decode(errors="replace")
        if wanted not in text:
            sys.exit(f"after {keys!r}: no {wanted!r} in {text!r}")
    status = os.waitstatus_to_exitcode(os.waitpid(pid, 0)[1])
    if status:
        sys.exit(f"exit status {status}")
    print(f"{len(STEPS)} steps")


main()
