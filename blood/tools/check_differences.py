#!/usr/bin/env python3
"""Check the programs of differences/checker/, on which Blood differs from Rust on purpose.

    blood build telos.main -o out/telos && blood build telos.run.main -o out/telos-run
    python3 tools/check_differences.py [--update] [NAME...]

`NAME.expected` holds what Blood prints for `NAME.telos`: for each command, a line `$ check`,
`$ verdict` (`check` without the types) or `$ run`, the output and `[exit N]`. `run` calls `main`; its value is shown as `telos run` prints it. An entry is stale when Rust prints the same; it fails then,
as it does when differences/checker.md does not name the program. `--update` writes the files.
"""
import argparse, glob, json, os, re, resource, subprocess, sys

# Both in Rust's words: differences/messages.md.
os.environ["TELOS_AS_RUST"] = "1"

HERE = os.path.dirname(os.path.abspath(__file__))
BLOOD = os.path.dirname(HERE)
DIR = os.path.join(BLOOD, "differences/checker")
TELOS = os.path.join(BLOOD, "../target/release/telos")
COMMANDS = {
    "check": ([BLOOD + "/out/telos", "check", "--types"], [TELOS, "check", "--types"]),
    "verdict": ([BLOOD + "/out/telos", "check"], [TELOS, "check"]),
    "run": ([BLOOD + "/out/telos-run"], [TELOS, "run"]),
}


def limit():
    # Some of Rust's bugs take all the memory there is.
    resource.setrlimit(resource.RLIMIT_AS, (1 << 30, 1 << 30))
    resource.setrlimit(resource.RLIMIT_CORE, (0, 0))


def output(command, name):
    try:
        call = b'{"call": "main", "args": []}\n'
        r = subprocess.run([*command, name + ".telos"], stdout=subprocess.PIPE, stderr=subprocess.STDOUT, input=call, cwd=DIR, timeout=20, preexec_fn=limit)
        text = r.stdout.decode(errors="replace")
        # The event of tools/RUN-PROTOCOL.md.
        event = json.loads(text) if text.startswith("{") else {}
        if "refused" in event: text = event["refused"].rstrip("\n") + "\n"
        if "display" in event: text = event["display"] + "\n"
        return text + f"[exit {r.returncode}]\n"
    except subprocess.TimeoutExpired:
        return "[timeout]\n"


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--update", action="store_true")
    p.add_argument("names", nargs="*")
    a = p.parse_args()
    listed = open(os.path.join(BLOOD, "differences/checker.md")).read()
    names = a.names or sorted(os.path.basename(f)[:-6] for f in glob.glob(DIR + "/*.telos"))
    bad = 0
    for name in names:
        path = os.path.join(DIR, name + ".expected")
        want = open(path).read() if os.path.exists(path) else "$ check\n"
        commands = re.findall(r"^\$ (\w+)$", want, re.M)
        got, rust = ("".join(f"$ {c}\n{output(COMMANDS[c][side], name)}" for c in commands) for side in (0, 1))
        if a.update: open(path, "w").write(got)
        problems = []
        if got != want and not a.update: problems.append(f"Blood prints\n{got}instead of\n{want}")
        if got == rust: problems.append("Rust prints the same: the entry is stale")
        if f"`{name}`" not in listed: problems.append("differences/checker.md does not name it")
        for x in problems: print(f"{name}: {x}")
        bad += bool(problems)
    print(f"{len(names)} programs, {bad} with a problem")
    sys.exit(1 if bad else 0)


main()
