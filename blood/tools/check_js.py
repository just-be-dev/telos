#!/usr/bin/env -S python3 -I
"""Check that compiled programs do what the runtime does: `telos compile --js` against the recordings of golden/.

    blood build telos.main -o out/telos
    python3 -I tools/check_js.py [GROUP...]          exit status 1 and what differs
    python3 -I tools/check_js.py --only NAME         one program, all of it

Every program of golden/expected with commands is compiled, and run-js.mjs answers the commands in Node. The limit on
scopes is not asked for: compiled programs have JavaScript's heap, which can't be counted.

Four more groups are compared with out/golden, where that is built: `integers`, every operation of the integer types at its
limits (one call in 11, or with --all each of them), `wrong`, every construct on values of every kind (tools/wrong_values.py),
`growing`, programs that grow lists held in more than one place (tools/growing_lists.py), and `numbers`, programs that calculate
(tools/number_trees.py).
"""
import argparse, collections, json, os, re, subprocess, sys, tempfile, time
from concurrent.futures import ThreadPoolExecutor

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
from golden import GOLDEN, Blood, corpus, event, recording, short
from growing_lists import growing_calls
from integer_limits import limit_calls
from number_trees import number_calls
from wrong_values import wrong_calls

BLOOD = os.path.dirname(HERE)


def compiled(binary, cwd, path, out, flags):
    """Why the program at `path` was refused, or None."""
    # From the artifact, as the recordings were made: places are those of the linked program.
    p = subprocess.run([binary, "compile", "--no-cache", "--out", out + ".telosc", path], cwd=cwd, capture_output=True, text=True)
    if p.returncode == 0: p = subprocess.run([binary, "compile", "--js", *flags, "--out", out, out + ".telosc"], cwd=cwd, capture_output=True, text=True)
    return None if p.returncode == 0 else p.stderr.strip().splitlines()[-1:] or [f"exit status {p.returncode}"]


def batch(jobs, limit):
    """The events of each job. A program that ends the process loses its own only."""
    out = []
    while len(out) < len(jobs):
        with tempfile.NamedTemporaryFile("w", suffix=".json") as f:
            json.dump(jobs[len(out):], f)
            f.flush()
            p = subprocess.Popen(["node", "--stack-size=900", os.path.join(HERE, "run-js.mjs"), "--batch", f.name], stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
            try: said, err = p.communicate(timeout=limit)
            except subprocess.TimeoutExpired:
                p.kill()
                said, err = p.communicate()
                err = "no answer in time"
        lines = said.split("\n")[:-1]  # the last may be cut short
        out += [json.loads(l) for l in lines]
        if len(out) < len(jobs): out.append([{"crash": err.strip()[-600:] or f"exit status {p.returncode}"}])
    return out


def some_limits():
    text, calls = limit_calls()
    return text, calls[::11]


def against_runtime(golden, tmp, name, make, module):
    """A made program as a job: its events are what the runtime says now."""
    text, calls = make()
    with open(os.path.join(tmp, name + ".telos"), "w", encoding="utf-8") as f: f.write(text)
    commands = [json.dumps(c) for c in calls]
    return f"{name} {name}", tmp, name + ".telos", commands, [short("< " + e)[2:] for e in Blood(golden, tmp).batch(name + ".telos", commands)], module


def main():
    a = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    a.add_argument("--binary", default=os.path.join(BLOOD, "out/telos"))
    a.add_argument("--golden", default=os.path.join(BLOOD, "out/golden"), help="telos.golden.main")
    a.add_argument("--jobs", type=int, default=os.cpu_count())
    a.add_argument("--limit", type=int, default=20, help="how many differences to show")
    a.add_argument("--only", metavar="NAME")
    a.add_argument("--metered", action="store_true", help="count steps, and take as many at a time as a recording says")
    a.add_argument("--all", action="store_true")
    a.add_argument("--keep", metavar="DIR", help="where the modules go")
    a.add_argument("groups", nargs="*")
    a = a.parse_args()
    subprocess.run([sys.executable, "-I", os.path.join(HERE, "gen_js_runtime.py"), "--check"], check=True)
    binary, began = os.path.abspath(a.binary), time.monotonic()
    count = collections.Counter()
    with tempfile.TemporaryDirectory() as tmp:
        folder = a.keep or os.path.join(tmp, "js")
        os.makedirs(folder, exist_ok=True)
        todo = []
        for group, (cwd, names) in corpus(tmp).items():
            if a.groups and group not in a.groups: continue
            known = recording(f"{GOLDEN}/expected/{group}.txt")
            for name, lines in known.items():
                commands = [re.sub(r',"scopes":\d+', "", l[2:]) for l in lines if l.startswith("> ")]
                if not commands or name not in names or a.only and a.only != name: continue
                events = [l[2:] for l in lines if l.startswith("< ")]
                pairs = [(c, e) for c, e in zip(commands, events) if '"code":"heap-limit"' not in e]
                commands, events = [c for c, _ in pairs], [e for _, e in pairs]
                todo.append((f"{group} {name}", cwd, names[name], commands, events, os.path.join(folder, re.sub(r"\W", "_", f"{group}-{name}") + ".mjs")))
        with ThreadPoolExecutor(a.jobs) as pool:
            made = lambda g, make: pool.submit(against_runtime, a.golden, tmp, g, make, os.path.join(folder, g + ".mjs")) if not a.only and (not a.groups or g in a.groups) else None
            extra = [f for f in (made("integers", some_limits if not a.all else limit_calls), made("wrong", wrong_calls), made("growing", growing_calls), made("numbers", number_calls)) if f] if os.path.exists(a.golden) else []
            for f in extra: todo += [f.result()]
            refusals = list(pool.map(lambda t: compiled(binary, t[1], t[2], t[5], ["--metered"] if a.metered else []), todo))
            ran = [t for t, r in zip(todo, refusals) if r is None]
            for t, r in zip(todo, refusals):
                if r is not None: count["not compiled"] += 1; print(f"=== {t[0]}: {r}")
            size = max(1, min(40, len(ran) // a.jobs + 1))
            parts = [ran[i:i + size] for i in range(0, len(ran), size)]
            said = [e for part in pool.map(lambda p: batch([{"module": t[5], "commands": t[3]} for t in p], 30), parts) for e in part]
        for (name, _, _, commands, events, _), got in zip(ran, said):
            got = [short("< " + event(json.dumps(e, ensure_ascii=False)))[2:] for e in got]
            count["programs"] += 1
            count["commands"] += len(commands)
            if got == events: continue
            count["different"] += 1
            if count["different"] > a.limit: continue
            print(f"=== {name}")
            for c, want, have in zip(commands, events, got + ["nothing"] * len(events)):
                if want != have:
                    print(f"  > {c}\n  recorded {want}\n  compiled {have}")
                    if not a.only: break
    print(f"{dict(count)} in {time.monotonic() - began:.0f} s")
    sys.exit(1 if count["different"] or count["not compiled"] else 0)


if __name__ == "__main__": main()
