"""Shrink findings to small replayable programs, and replay them.

`minimize` takes the findings of a run, greedily shrinks each case while the same kind
of finding is still reported (fewer arms, simpler patterns, fewer callers, simpler
shape), removes duplicates and writes one `.telos` file per distinct minimal case. Each
file starts with a comment recording what the checker and runtime did, so
`replay FILE...` can tell whether a build still behaves that way.
"""

from __future__ import annotations

import json
import os
import re

from . import telos


def _scenario(name):
    if name == "closed":
        from . import closed

        return closed
    if name == "open":
        from . import open_errors

        return open_errors
    raise ValueError(name)


def _judge(scenario, case):
    from .cli import _model

    mod = _scenario(scenario)
    return mod.judge(_model(), case)


def _has(result, kind):
    for f in result["findings"]:
        if f["kind"] == kind and f.get("confirmed", True):
            return f
    return None


def shrink(scenario, case, kind, budget=400):
    mod = _scenario(scenario)
    best = _judge(scenario, case)
    steps = 0
    progress = True
    while progress and steps < budget:
        progress = False
        for cand in mod.shrink_candidates(case):
            steps += 1
            r = _judge(scenario, cand)
            if _has(r, kind):
                case, best, progress = cand, r, True
                break
            if steps >= budget:
                break
    return case, best


def slug(kind: str) -> str:
    return re.sub(r"[^a-z0-9]+", "-", kind.lower()).strip("-")[:48]


def minimize(args) -> int:
    from .cli import load_case

    if args.telos:
        os.environ["TELOS_BIN"] = os.path.abspath(args.telos)
    by_kind: dict = {}
    with open(args.findings) as f:
        for line in f:
            r = json.loads(line)
            for fd in r["findings"]:
                if "case" in r and fd.get("confirmed", True):
                    by_kind.setdefault(fd["kind"], []).append(r)
    os.makedirs(args.out, exist_ok=True)
    index = []
    for kind, results in sorted(by_kind.items()):
        results.sort(key=lambda r: len(r["key"]))
        minimal: dict = {}
        for r in results[: args.per_kind]:
            case, best = shrink(r["scenario"], load_case(r), kind)
            f = _has(best, kind)
            if f and case.key() not in minimal:
                minimal[case.key()] = (r["scenario"], best, f)
        for n, (key, (scenario, best, f)) in enumerate(sorted(minimal.items(), key=lambda kv: len(kv[0])), 1):
            program = f["replay"]
            if not program:
                continue
            chk = telos.check(program)
            ran = telos.run(program) if "fn main" in program else None
            name = f"{slug(kind)}-{n:02d}.telos"
            head = [
                f"// telos-formal finding ({scenario}): {kind}",
                f"// case: {key}",
                f"// detail: {f['detail'].splitlines()[0][:200]}",
                f"// expect-check: {chk.status} {' '.join(chk.codes())}".rstrip(),
            ]
            if ran is not None:
                head.append(f"// expect-run: exit {ran.exit}")
            with open(os.path.join(args.out, name), "w") as out:
                out.write("\n".join(head) + "\n" + program)
            index.append({"file": name, "kind": kind, "scenario": scenario, "case": key, "detail": f["detail"],
                          "from": len(results)})
            print(f"{name}: {key}")
    with open(os.path.join(args.out, "index.json"), "w") as out:
        json.dump(index, out, indent=2, ensure_ascii=False)
        out.write("\n")
    print(f"{len(index)} minimal cases from {sum(len(v) for v in by_kind.values())} findings in {args.out}")
    return 0


def replay(args) -> int:
    """Run saved findings against a build; exit 1 when one behaves differently now."""
    if args.telos:
        os.environ["TELOS_BIN"] = os.path.abspath(args.telos)
    changed = 0
    for path in args.files:
        text = open(path).read()
        want_check = re.search(r"^// expect-check: (.*)$", text, re.M)
        want_run = re.search(r"^// expect-run: exit (\d+)$", text, re.M)
        chk = telos.check(text)
        got_check = f"{chk.status} {' '.join(chk.codes())}".rstrip()
        line = f"{os.path.basename(path)}: check {got_check}"
        same = not want_check or want_check.group(1).strip() == got_check
        if want_run:
            ran = telos.run(text)
            line += f"; run exit {ran.exit} {(ran.stderr or ran.stdout).strip().splitlines()[-1][:120] if (ran.stderr or ran.stdout).strip() else ''}"
            same = same and int(want_run.group(1)) == ran.exit
        print(line + ("" if same else "   <-- differs from the recorded behaviour"))
        changed += not same
    return 1 if changed else 0


def add_parser(sub):
    m = sub.add_parser("minimize", help="shrink the findings of a run to small replayable programs")
    m.add_argument("findings", help="findings.jsonl of a run")
    m.add_argument("--out", required=True)
    m.add_argument("--telos")
    m.add_argument("--per-kind", type=int, default=40, help="how many findings of each kind to shrink")
    m.set_defaults(fn=minimize)
    r = sub.add_parser("replay", help="run saved findings against a build")
    r.add_argument("files", nargs="+")
    r.add_argument("--telos")
    r.set_defaults(fn=replay)
