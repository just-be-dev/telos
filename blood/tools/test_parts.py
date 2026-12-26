#!/usr/bin/env -S python3 -I
"""All tests of `blood test`, or one part of them, on every core.

    python3 -I tools/test_parts.py [PART/PARTS]      1/1, every test, by default
    python3 -I tools/test_parts.py --plan 1/3        says what each part would test
    python3 -I tools/test_parts.py --compare         whether it finds the tests that `blood test --list` does

`blood test` runs plain tests side by side, but most tests that take a seed one after another, all 8 seeds of each. This
runs the plain tests as one `blood test`, and beside it one `blood test` for each seed: the first seed builds the program
that the others run too. Every test of every file is in exactly one part, so a new test or file needs no change here. A
run fails unless it passed as many tests as this script gave it.
"""
import argparse, json, os, re, subprocess, sys, tempfile, time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

BLOOD = Path(__file__).resolve().parent.parent
SEEDS = 8  # what `blood test` tries by default: 0 to 7
# Seconds on one core of the files that take long. They only balance the parts: the others count as 0.05 a test.
SECONDS = {
    "matches/closed_tests.blood": 54, "journal/crash_tests.blood": 52, "lifetimes/search_tests.blood": 49,
    "engines/chains_tests.blood": 38, "scopes/scopes_tests.blood": 36, "effects/search_tests.blood": 32,
    "matches/open_tests.blood": 29, "waits/waits_tests.blood": 26, "cli/jitcheck_tests.blood": 24,
    "engines/states_tests.blood": 22, "tasks/search_tests.blood": 19, "errors/search_tests.blood": 55, "keys/search_tests.blood": 60, "journal/file_tests.blood": 14,
    "matches/drawn_tests.blood": 10, "cli/conformance_tests.blood": 6, "conformance/runner_tests.blood": 5,
    "engines/exact_tests.blood": 4, "cli/programs_tests.blood": 3, "cli/exec_watch_tests.blood": 3,
}
# A test, or the namespace of those that follow.
TEST = re.compile(r'^(?:namespace ([\w.]+)|test "((?:[^"\\]|\\.)*)"\s*(\(\s*seed\s*:)?)', re.M)
COUNTS = re.compile(r"^ok .*\bpicked=(\d+) executed=\d+ passed=(\d+) failed=0 ", re.M)


def files():
    """{file: ([plain test], [seeded test])}, each test with its namespace."""
    out = {}
    # Every module is in a folder. `.blood` holds the packages.
    for path in sorted(BLOOD.glob("[!.]*/**/*.blood")):
        for namespace, name, seeded in TEST.findall(path.read_text(encoding="utf-8")):
            if namespace: here = namespace
            else: out.setdefault(path.relative_to(BLOOD).as_posix(), ([], []))[bool(seeded)].append(here + "." + re.sub(r"\\(.)", r"\1", name))
    return out


def split(weights, n):
    """The files in `n` lists of about the same weight: the heaviest first, each to the lightest list."""
    lists = [[0.0, i, []] for i in range(n)]
    for f in sorted(weights, key=lambda f: (-weights[f], f)):
        lightest = min(lists)
        lightest[0] += weights[f]
        lightest[2].append(f)
    return lists


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("part", nargs="?", default="1/1")
    p.add_argument("--plan", action="store_true")
    p.add_argument("--compare", action="store_true")
    a = p.parse_args()
    part, parts = map(int, a.part.split("/"))
    if not 1 <= part <= parts: p.error(f"no part {a.part}")
    tests = files()
    chosen = split({f: SECONDS.get(f, 0.05 * len(plain + seeded)) for f, (plain, seeded) in tests.items()}, parts)
    if a.plan:
        for weight, i, names in chosen: print(f"part {i + 1}: {sum(len(t) for f in names for t in tests[f])} tests, {weight:.0f} s\n  {' '.join(names)}")
        return
    if a.compare:
        listed = json.loads(subprocess.run(["blood", "--json", "test", "--list"], cwd=BLOOD, check=True, capture_output=True, text=True).stdout)["choices"]
        theirs, ours = ({(t["name"], t["cases"]) for t in listed}, {(t, SEEDS if k else 1) for both in tests.values() for k in (0, 1) for t in both[k]})
        for t, n in sorted(theirs ^ ours): print(f"only {'`blood test`' if (t, n) in theirs else 'this script'} has {t}, {n} times")
        print(f"{len(listed)} tests")
        sys.exit(theirs != ours or len(listed) != sum(len(t) for both in tests.values() for t in both))
    mine = chosen[part - 1][2]
    plain, seeded = ([t for f in mine for t in tests[f][k]] for k in (0, 1))
    began = time.monotonic()
    # Two runs that both begin with an empty store stop each other.
    if subprocess.run(["blood", "load", "."], cwd=BLOOD).returncode: sys.exit(1)
    # A test may take 30 seconds with the machine to itself. Here it shares it.
    env = {"BLOOD_TEST_TIMEOUT_MS": "120000", **os.environ}

    def run(what, names, *flags):
        """Whether `blood test` passes all of `names`."""
        if not names: return True
        with tempfile.TemporaryFile("w+", encoding="utf-8", errors="replace") as out:
            status = subprocess.run(["blood", "test", "--exact", *(x for n in names for x in ("-k", n)), *flags], cwd=BLOOD, env=env, stdout=out, stderr=subprocess.STDOUT).returncode
            out.seek(0)
            text = out.read()
        counts = COUNTS.search(text)
        good = status == 0 and counts and {*map(int, counts.groups())} == {len(names)}
        print(("" if good else text + "\n") + f"{time.monotonic() - began:5.0f} s  {'passed' if good else 'FAILED'}  {len(names)} {what}", flush=True)
        if not good and status == 0: print(f"`blood test` says {counts and counts[0]!r}, and tools/test_parts.py asked for {len(names)} tests.")
        return bool(good)

    seed = lambda n: run(f"seeded tests, seed {n}", seeded, "--seeds", f"{n}:1")
    with ThreadPoolExecutor(1 + (os.cpu_count() or 1)) as pool:
        others = pool.submit(run, "plain tests", plain)
        good = [seed(0), *pool.map(seed, range(1, SEEDS)), others.result()]
    print(f"part {part} of {parts}: {len(plain)} plain and {len(seeded)} seeded tests, of {sum(len(t) for f in tests.values() for t in f)}")
    sys.exit(not all(good))


if __name__ == "__main__": main()
