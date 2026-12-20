"""`python -m telos_formal`: run the bounded checks against a `telos` binary."""

from __future__ import annotations

import argparse
import base64
import collections
import json
import multiprocessing
import os
import pickle
import subprocess
import sys
import time

from . import closed, gen, telos
from .lang import SIG, show_type
from .model import Model

_MODEL = None


def _model():
    global _MODEL
    if _MODEL is None:
        _MODEL = Model(SIG)
        for p in gen.STR_PATTERNS:
            _MODEL.str_code(p.value)
    return _MODEL


def _judge(item):
    scenario, case = item
    try:
        if scenario == "closed":
            return _with_case(closed.judge(_model(), case), case)
        if scenario == "open":
            from . import open_errors

            return _with_case(open_errors.judge(_model(), case), case)
        raise ValueError(scenario)
    except Exception as e:  # a harness failure must be visible, not a silent skip
        import traceback

        return {
            "scenario": scenario,
            "key": case.key(),
            "origin": case.origin,
            "checker": {"status": "?", "codes": []},
            "findings": [{"kind": "harness: exception", "detail": f"{e!r}\n{traceback.format_exc()[-800:]}", "replay": None}],
            "values_run": 0,
        }


def _with_case(result, case):
    if result["findings"]:
        result["case"] = base64.b64encode(pickle.dumps(case)).decode()
    return result


def load_case(result):
    return pickle.loads(base64.b64decode(result["case"]))


def cases(args):
    """(group label, scenario, iterator, exact count)."""
    scenarios = args.scenario.split(",")
    if "closed" in scenarios:
        if not args.no_exhaustive:
            for t, depth, k in gen.EXHAUSTIVE_TYPES:
                k = min(k, args.max_arms) if args.max_arms else k
                label = f"closed exhaustive {show_type(t)} D={depth} K={k}"
                yield label, "closed", gen.exhaustive(t, depth, k), gen.exhaustive_count(t, depth, k)
        if args.samples:
            yield f"closed sampled seed={args.seed}", "closed", gen.sampled(args.seed, args.samples), args.samples
    if "open" in scenarios:
        from . import open_errors

        yield from open_errors.groups(args)
    unknown = set(scenarios) - {"closed", "open"}
    if unknown:
        raise SystemExit(f"unknown scenario: {', '.join(sorted(unknown))}")


def version_of(binary) -> str:
    try:
        return subprocess.run([binary, "--version"], capture_output=True, text=True, timeout=20).stdout.strip()
    except OSError as e:
        sys.exit(f"cannot run {binary}: {e}\nBuild it first (mise run formal does) or set TELOS_BIN.")


def run(args) -> int:
    binary = os.path.abspath(args.telos) if args.telos else os.path.abspath(telos.telos_bin())
    os.environ["TELOS_BIN"] = binary
    version = version_of(binary)
    os.makedirs(args.out, exist_ok=True)
    started = time.time()
    groups = []
    findings = []
    status_counts = collections.Counter()
    kind_counts = collections.Counter()
    total = values_run = 0
    not_compared = collections.Counter()
    not_compared_examples = {}
    with multiprocessing.Pool(args.jobs) as workers:
        for label, scenario, it, count in cases(args):
            g = {"group": label, "cases": 0, "expected_cases": count, "verified": 0, "rejected": 0, "other": 0,
                 "values_run": 0, "findings": collections.Counter()}
            for r in workers.imap_unordered(_judge, ((scenario, c) for c in it), chunksize=8):
                g["cases"] += 1
                st = r["checker"]["status"]
                g["verified" if st == "verified" else "rejected" if st == "rejected" else "other"] += 1
                status_counts[st] += 1
                g["values_run"] += r["values_run"]
                for why in r.get("incomplete", ()):
                    not_compared[why] += 1
                    old = not_compared_examples.get(why)
                    if old is None or len(r["key"]) < len(old):
                        not_compared_examples[why] = r["key"]
                if r.get("probe_incomplete"):
                    not_compared["(witness values not run: the checker reports the probe match incomplete)"] += 1
                for f in r["findings"]:
                    g["findings"][f["kind"]] += 1
                    kind_counts[f["kind"]] += 1
                if r["findings"]:
                    findings.append(r)
            total += g["cases"]
            values_run += g["values_run"]
            g["findings"] = dict(g["findings"])
            groups.append(g)
            if not args.quiet:
                extra = f"  findings: {g['findings']}" if g["findings"] else ""
                print(f"  {label}: {g['cases']} cases, {g['verified']} verified, {g['rejected']} rejected, "
                      f"{g['values_run']} witness values run{extra}", flush=True)

    findings.sort(key=lambda r: (r["findings"][0]["kind"], len(r["key"]), r["key"]))
    summary = {
        "telos": {"binary": binary, "version": version},
        "label": args.label,
        "arguments": {"scenario": args.scenario, "seed": args.seed, "samples": args.samples,
                      "exhaustive": not args.no_exhaustive, "max_arms": args.max_arms},
        "seconds": round(time.time() - started, 1),
        "cases": total,
        "checker_status": dict(status_counts),
        "witness_values_run": values_run,
        "findings_by_kind": dict(kind_counts),
        "not_compared": [{"reason": k, "cases": n, "smallest": not_compared_examples.get(k)}
                         for k, n in not_compared.most_common()],
        "cases_with_findings": len(findings),
        "groups": groups,
    }
    with open(os.path.join(args.out, "summary.json"), "w") as f:
        json.dump(summary, f, indent=2)
        f.write("\n")
    with open(os.path.join(args.out, "findings.jsonl"), "w") as f:
        for r in findings:
            f.write(json.dumps(r, ensure_ascii=False) + "\n")

    print(f"\ntelos: {version} ({binary})")
    print(f"{total} cases in {summary['seconds']}s; checker: {dict(status_counts)}; {values_run} witness values run")
    for k, n in not_compared.most_common():
        print(f"not compared: {n} cases: {k}" + (f"\n    e.g. {not_compared_examples[k]}" if k in not_compared_examples else ""))
    known = set()
    if args.baseline and os.path.exists(args.baseline):
        with open(args.baseline) as f:
            known = {(e["scenario"], e["kind"], e["key"]) for e in json.load(f)}
    current = sorted({(r["scenario"], f["kind"], r["key"]) for r in findings for f in r["findings"]})
    new = [c for c in current if c not in known]
    if args.write_baseline:
        with open(args.write_baseline, "w") as f:
            json.dump([{"scenario": s, "kind": k, "key": key} for s, k, key in current], f, indent=1, ensure_ascii=False)
            f.write("\n")
    if kind_counts:
        print("findings:")
        for kind, n in sorted(kind_counts.items()):
            print(f"  {n:6d}  {kind}")
        print(f"details: {os.path.join(args.out, 'findings.jsonl')} (minimize with `minimize`)")
    else:
        print("findings: none")
    if args.expect_findings:
        # Sensitivity runs: the build is known to be wrong, so finding nothing is the failure.
        want = args.expect_findings
        hits = sum(1 for r in findings for f in r["findings"]
                   if f["kind"].startswith(want) and f.get("confirmed", True))
        print(f"confirmed `{want}` findings: {hits} (expected at least 1)")
        return 0 if hits else 1
    if args.baseline:
        gone = len(known - set(current))
        print(f"baseline {args.baseline}: {len(current) - len(new)} known, {len(new)} new, {gone} no longer found")
        for s, k, key in new[:20]:
            print(f"  NEW {k}: {key}")
        return 1 if new else 0
    return 1 if kind_counts else 0


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(prog="telos_formal", description=__doc__)
    sub = ap.add_subparsers(dest="cmd", required=True)
    r = sub.add_parser("run", help="generate cases, ask the model and the implementation, report differences")
    r.add_argument("--telos", help="telos binary (default target/debug/telos or $TELOS_BIN)")
    r.add_argument("--scenario", default="closed,open", help="closed, open or both (comma separated)")
    r.add_argument("--seed", type=int, default=1)
    r.add_argument("--samples", type=int, default=4000, help="sampled cases per sampled scenario")
    r.add_argument("--no-exhaustive", action="store_true")
    r.add_argument("--max-arms", type=int, default=0, help="cap K of the exhaustive groups (0: as declared)")
    r.add_argument("--jobs", type=int, default=os.cpu_count())
    r.add_argument("--out", default=os.path.join(os.path.dirname(__file__), "..", "out", "run"))
    r.add_argument("--label", default="")
    r.add_argument("--quiet", action="store_true")
    r.add_argument("--expect-findings", nargs="?", const="soundness", default=None, metavar="KIND",
                   help="sensitivity runs: succeed only when a confirmed finding whose kind starts with KIND "
                        "(default: soundness) exists")
    r.add_argument("--baseline", help="JSON list of known findings; exit 1 only for findings not in it")
    r.add_argument("--write-baseline", help="write the findings of this run as a baseline")
    r.set_defaults(fn=run)

    from . import minimize

    minimize.add_parser(sub)
    args = ap.parse_args(argv)
    return args.fn(args)


if __name__ == "__main__":
    sys.exit(main())
