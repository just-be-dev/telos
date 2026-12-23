#!/usr/bin/env python3
"""Check that the search for `match` bugs (matches/) finds the ones in matches/seeded.

    python3 -I tools/seeded_bugs.py [NAME...]     e.g. m1 m4; default: all

Each patch puts one small bug into a copy of the checker or the runtime, and the tests of
matches/ have to fail on that copy, with what the bug leads to. About a minute each.
"""
import glob, os, re, shutil, subprocess, sys, tempfile

HERE = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
# What must be found. m3 can't make the checker accept an uncovered value, because integers are split
# into pieces before `head_covers` is asked: it calls arms unreachable that aren't. m6 is in the runtime alone.
WANT = {"m1": "unreachable", "m2": "unsound: ", "m3": "unreachable: ", "m4": "unsound: ", "m5": "unsound: ", "m6": "runtime: "}


def main():
    patches = sorted(glob.glob(os.path.join(HERE, "matches/seeded/*.patch")))
    names = sys.argv[1:]
    patches = [p for p in patches if not names or os.path.basename(p).split("-")[0] in names]
    if not patches: sys.exit("no such patch in matches/seeded")
    bad = 0
    with tempfile.TemporaryDirectory(prefix="telos-seeded-") as tmp:
        # One copy for all, so that Blood only checks again what a patch changes.
        root = os.path.join(tmp, "telos")
        shutil.copytree(HERE, os.path.join(root, "blood"), ignore=shutil.ignore_patterns(".blood", "out", "golden", "reference"))
        for patch in patches:
            name = os.path.basename(patch).split("-")[0]
            subprocess.run(["patch", "-s", "-p1", "-i", patch], cwd=root, check=True)
            ran = subprocess.run(["blood", "test", "matches"], cwd=os.path.join(root, "blood"), capture_output=True, text=True)
            subprocess.run(["patch", "-s", "-R", "-p1", "-i", patch], cwd=root, check=True)
            text = ran.stdout + ran.stderr
            tally = re.search(r"failed=(\d+) skipped=\d+ refused=(\d+)", text)
            if tally and int(tally[1]) and tally[2] == "0" and WANT[name] in text:
                print(f"{name}: found, by {tally[1]} tests", flush=True)
            else:
                bad += 1
                print(f"{name}: NOT found\n{text[-3000:]}", flush=True)
    sys.exit(1 if bad else 0)


main()
