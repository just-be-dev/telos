"""Scenario `closed`: a `match` on a parameter of a fully written, closed type.

For one case (a type T and arms) the model answers four questions and each is put to
the real implementation:

  1. spec coverage     is some value of T matched by no unguarded arm?   (§2.3.4)
  2. unreachable arms  which arms match nothing earlier unguarded arms leave? (§2.3.4, §2.3.7)
  3. run-time coverage is some value of T matched by no arm, guards evaluated?
  4. selection         for a value the model picked, which arm is first to match?

The checker answers 1 and 2 with diagnostics (`non-exhaustive`, `unreachable`). The
runtime answers 3 and 4 by running the witness values the solver produced.
"""

from __future__ import annotations

from . import telos
from .lang import SIG, Arm, Case, GConst, show_arm, show_pattern, show_guard, show_type, show_value
from .model import MatchAnalysis, Model

# Finding kinds. SOUNDNESS is the invariant the check exists for; the others are
# divergences from the spec text or from the model that need a human to classify.
SOUNDNESS = "soundness: verified match has an uncovered value"
GUARD_COVERAGE = "spec: verified although only a guard covers some value"
OVER_REJECT = "precision: non-exhaustive reported for a covering match"
MISSED_NONEXH = "spec: no non-exhaustive diagnostic although a value is uncovered"
UNREACH_MISSED = "spec: unreachable arm not reported"
UNREACH_SPURIOUS = "precision: unreachable reported for a reachable arm"
UNREACH_WRONG = "spec: unreachable reported at another arm than the first"
OTHER_DIAG = "harness: checker reported a diagnostic outside the modelled ones"
PROBE_REJECTED = "harness: probe program not verified"
RUNTIME_MISMATCH = "runtime: selected arm differs from the model"
CRASH = "crash: the checker or runtime did not finish normally"

MODELLED_CODES = {"non-exhaustive", "unreachable"}

PARAMS = "t: Bool, f: Bool"
ARGS = "true, false"


def match_fn(name, ty, arms, results=None) -> str:
    lines = [f"fn {name}(x: {show_type(ty)}, {PARAMS}) -> Int {{", "    match x {"]
    for i, a in enumerate(arms):
        r = results[i] if results else i + 1
        lines.append(f"        {show_arm(a)} => {r}")
    lines += ["    }", "}"]
    return "\n".join(lines) + "\n"


def check_program(case: Case, sig=SIG) -> tuple[str, int]:
    """The program whose verdict is under test, and the line of its first arm."""
    header = sig.header()
    return header + match_fn("m", case.ty, case.arms), header.count("\n") + 3


def probe_fn(i, ty, arm) -> str:
    # `?> t` keeps the catch-all reachable whatever the pattern is, so the probe is
    # verified for every pattern and the runtime's matcher alone decides the answer.
    guard = show_guard(arm.guard) if arm.guard is not None else " ?> t"
    return (
        f"fn p{i}(x: {show_type(ty)}, {PARAMS}) -> Int {{\n    match x {{\n"
        f"        {show_pattern(arm.pattern)}{guard} => 1\n        _ => 0\n    }}\n}}\n"
    )


def replay_program(case: Case, value, sig=SIG) -> str:
    return (
        sig.header()
        + match_fn("m", case.ty, case.arms)
        + f"fn main() -> Int {{ m({show_value(value)}, {ARGS}) }}\n"
    )


def judge(model: Model, case: Case, witnesses_per_class=2) -> dict:
    ty, arms = case.ty, case.arms
    a = MatchAnalysis(model, ty, arms, witnesses_per_class=witnesses_per_class)
    text, first_line = check_program(case)
    chk = telos.check(text)
    codes = set(chk.codes())
    findings = []

    def finding(kind, detail, replay=None, **extra):
        findings.append({"kind": kind, "detail": detail, "replay": replay, **extra})

    out = {
        "scenario": "closed",
        "key": case.key(),
        "origin": case.origin,
        "type": show_type(ty),
        "arms": [show_arm(x) for x in arms],
        "checker": {"status": chk.status, "codes": sorted(codes)},
        "model": {
            "spec_uncovered": None if a.spec_uncovered is None else show_value(a.spec_uncovered),
            "sem_uncovered": None if a.sem_uncovered is None else show_value(a.sem_uncovered),
            "unreachable": a.unreachable,
        },
        "findings": findings,
        "values_run": 0,
    }
    if chk.status == "crashed":
        finding(CRASH, chk.raw[-600:], text)
        return out
    for code in sorted(codes - MODELLED_CODES):
        finding(OTHER_DIAG, f"{code}: " + "; ".join(d.message for d in chk.errors() if d.code == code), text)
    if codes - MODELLED_CODES:
        return out
    verified = chk.status == "verified"
    if chk.status == "incomplete" or any(d.code == "unchecked" for d in chk.diagnostics):
        # The checker says it did not check this match (and `run` refuses it): an
        # admitted limit of the implementation, counted but not compared. The status
        # is `rejected` when another error accompanies the `incomplete[unchecked]`
        # note; the coverage verdict is missing all the same.
        out["incomplete"] = sorted({d.code + ": " + d.message for d in chk.diagnostics if d.code == "unchecked"})
        return out

    # 1. coverage, against the checker.
    says_nonexh = "non-exhaustive" in codes
    if verified and a.sem_uncovered is not None:
        replay = replay_program(case, a.sem_uncovered)
        ran = telos.run(replay)
        finding(
            SOUNDNESS,
            f"{show_value(a.sem_uncovered)} matches no arm; running it: exit {ran.exit} "
            f"{(ran.stderr or ran.stdout).strip()[:200]}",
            replay,
            confirmed=ran.defect,
            witness=show_value(a.sem_uncovered),
        )
    elif verified and a.spec_uncovered is not None:
        finding(GUARD_COVERAGE, f"{show_value(a.spec_uncovered)} is matched by guarded arms only", text)
    if says_nonexh and a.spec_uncovered is None:
        msg = next(d.message for d in chk.errors() if d.code == "non-exhaustive")
        finding(OVER_REJECT, msg, text)
    if not says_nonexh and not verified and a.spec_uncovered is not None:
        finding(MISSED_NONEXH, f"{show_value(a.spec_uncovered)} is uncovered", text)

    # 2. unreachable arms, against the checker (it reports the first one).
    reported = [d.line - first_line for d in chk.errors() if d.code == "unreachable"]
    if a.unreachable and not reported:
        finding(UNREACH_MISSED, f"arm {a.unreachable[0] + 1}: {show_arm(arms[a.unreachable[0]])}", text)
    elif reported and not a.unreachable:
        finding(UNREACH_SPURIOUS, f"arm {reported[0] + 1}: {show_arm(arms[reported[0]])}", text)
    elif reported and reported[0] != a.unreachable[0]:
        finding(UNREACH_WRONG, f"checker: arm {reported[0] + 1}, model: arm {a.unreachable[0] + 1}", text)

    # 3 and 4. run the solver's values through the real matcher.
    values = []
    for i in range(len(arms)):
        values += a.first[i]
    if a.sem_uncovered is not None:
        values.append(a.sem_uncovered)
    if not values:
        return out
    header = SIG.header()
    body = "".join(probe_fn(i, ty, arm) for i, arm in enumerate(arms))
    calls, expect = [], []
    for v in values:
        sv = show_value(v)
        for i in range(len(arms)):
            calls.append(f"p{i}({sv}, {ARGS})")
            expect.append(1 if a.arm_matches(i, v) else 0)
    # The whole match too, when the checker lets it run and the model says it returns.
    run_m = verified
    if run_m:
        body += match_fn("m", ty, arms)
        for v in values:
            arm = a.predicted_arm(v)
            if arm is not None:
                calls.append(f"m({show_value(v)}, {ARGS})")
                expect.append(arm + 1)
    program = header + body + "fn main() -> List<Int> {\n    [" + ",\n     ".join(calls) + "]\n}\n"
    ran = telos.run(program)
    out["values_run"] = len(values)
    if ran.exit == telos.EXIT_INCOMPLETE:
        # The checker gives up on a probe (`P ?> t => 1; _ => 0`), so these values
        # cannot be run: counted, not a finding.
        out["values_run"] = 0
        out["probe_incomplete"] = True
    elif ran.exit == telos.EXIT_REJECTED:
        finding(PROBE_REJECTED, (ran.stderr or ran.stdout).strip()[:400], program)
    elif ran.exit != 0:
        finding(CRASH if not ran.defect else RUNTIME_MISMATCH, f"exit {ran.exit}: {(ran.stderr or ran.stdout).strip()[:300]}", program)
    else:
        got = telos.ints(ran.stdout)
        if got != expect:
            bad = [(c, e, g) for c, e, g in zip(calls, expect, got) if e != g][:3]
            detail = "; ".join(f"{c} = {g}, model {e}" for c, e, g in bad) or f"length {len(got)} vs {len(expect)}"
            finding(RUNTIME_MISMATCH, detail, program)
    return out


def shrink_candidates(case: Case):
    """Smaller cases to try when minimizing a finding (see minimize.py)."""
    from .gen import simplifications

    for i in range(len(case.arms)):
        yield Case(case.ty, case.arms[:i] + case.arms[i + 1 :], case.origin)
    for i, arm in enumerate(case.arms):
        if arm.guard is not None and not isinstance(arm.guard, GConst):
            yield Case(case.ty, case.arms[:i] + [Arm(arm.pattern, GConst(True))] + case.arms[i + 1 :], case.origin)
        for p in simplifications(arm.pattern, bound=_bound_names(arm.guard)):
            yield Case(case.ty, case.arms[:i] + [Arm(p, arm.guard)] + case.arms[i + 1 :], case.origin)


def _bound_names(guard):
    name = getattr(guard, "name", None)
    return {name} if name else set()
