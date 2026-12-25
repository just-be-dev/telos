#!/usr/bin/env python3
"""Check that the tests find the bugs in every `seeded` folder.

    python3 -I tools/seeded_bugs.py [--apply] [FOLDER | NAME...]     e.g. matches, or m1 m4; default: all

Each patch in FOLDER/seeded puts one small bug into a copy of the checker or the runtime, and the tests of
FOLDER have to fail on that copy. The first line of the patch says with what text. About a minute each.
`--apply` only says which patches no longer apply, in a second.
"""
import glob, os, re, shutil, subprocess, sys, tempfile

HERE = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
SAYS = "Found as: "


def main():
    names = sys.argv[1:]
    apply_only = "--apply" in names
    if apply_only: names.remove("--apply")
    picked = []
    for patch in sorted(glob.glob(os.path.join(HERE, "*/seeded/*.patch"))):
        folder = os.path.basename(os.path.dirname(os.path.dirname(patch)))
        name = os.path.basename(patch).split("-")[0]
        if not names or folder in names or name in names: picked.append((folder, name, patch))
    if not picked: sys.exit("no such patch in */seeded")
    bad = 0
    with tempfile.TemporaryDirectory(prefix="telos-seeded-") as tmp:
        # One copy for all, so that Blood only checks again what a patch changes.
        root = os.path.join(tmp, "telos")
        shutil.copytree(HERE, os.path.join(root, "blood"), ignore=shutil.ignore_patterns(".blood", "out", "golden", "reference"))
        # Some tests read these.
        for part in ("examples", "conformance", "lib"): os.symlink(os.path.join(os.path.dirname(HERE), part), os.path.join(root, part))
        for folder, name, patch in picked:
            with open(patch, encoding="utf-8") as f: first = f.readline().rstrip("\n")
            if not first.startswith(SAYS): sys.exit(f"{patch}: the first line has to say '{SAYS}...'")
            tried = subprocess.run(["patch", "-s", "--dry-run", "-p1", "-i", patch], cwd=root, capture_output=True, text=True)
            if tried.returncode:
                bad += 1
                print(f"{folder}/{name}: the patch no longer applies, so make it again (blood/matches/README.md)\n{tried.stdout}", flush=True)
                continue
            if apply_only: continue
            subprocess.run(["patch", "-s", "-p1", "-i", patch], cwd=root, check=True)
            ran = subprocess.run(["blood", "test", folder], cwd=os.path.join(root, "blood"), capture_output=True, text=True)
            subprocess.run(["patch", "-s", "-R", "-p1", "-i", patch], cwd=root, check=True)
            text = ran.stdout + ran.stderr
            tally = re.search(r"failed=(\d+) skipped=\d+ refused=(\d+)", text)
            if tally and int(tally[1]) and tally[2] == "0" and first[len(SAYS):] in text:
                print(f"{folder}/{name}: found, by {tally[1]} tests", flush=True)
            else:
                bad += 1
                print(f"{folder}/{name}: NOT found\n{text[-3000:]}", flush=True)
    sys.exit(1 if bad else 0)


main()
