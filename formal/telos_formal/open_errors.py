"""Scenario `open`: a `match` on a result whose error set is inferred, and the callers
that feed it (spec §8.1, §8.3.3, §2.3.4 "A generic match must also account for any
unknown tail").

    fn h(r) { match r { ARMS } }                 // no annotation: the error row is inferred
    fn g0() -> Result<Bool, S0> { V0 }           // a caller's declared error set S0
    fn main() -> List<Int> { [h(g0())] }

Invariant (soundness): if the whole program is verified, running it never reaches
"no match arm covers". The model decides, for each caller, whether some value of
`Result<Bool, S>` is matched by no arm; the solver's witness becomes the body of `g`,
so a verified program with a witness is run and must not end in a defect.

The inferred row is modelled as the declared errors plus one phantom error `Other`
that no program can name: an arm is reachable, and a catch-all meaningful, with
respect to that open universe.

This is the scenario that finds F1 of the plato-150 audit on the pre-fix revision
(d7baa17): `fn h(r) { match r { Ok(n) => n  Err(A) => 1 } }` called with `Err(B)`.
"""

from __future__ import annotations

import itertools
import random
from dataclasses import dataclass, field

import z3

from . import telos
from .gen import pool
from .lang import BOOL, SIG, Arm, PCtor, PLit, PRange, PWild, Sig, TResult, show_arm, show_pattern, show_value
from .model import MatchAnalysis, Model

SOUNDNESS = "soundness: verified program passes an error no arm covers"
OVER_REJECT = "precision: rejected although every caller value is covered and the match covers its row"
LENIENT = "spec: verified although the match does not cover its own row or has an unreachable arm"
OTHER_DIAG = "harness: unexpected diagnostic code"
RUNTIME_MISMATCH = "runtime: selected arm differs from the model"
CRASH = "crash: the checker or runtime did not finish normally"

ERRORS = SIG.error_names()
OPEN_SIG = Sig(unions=SIG.unions, errors=SIG.errors + (("Other", ()),))
OPEN_TY = TResult(BOOL, ERRORS + ("Other",))

#: How the match is reached from the callers. `{arms}` is the arm block.
# (`fn h<E>(r: Result<Bool, E>)` is not among them: the checker rejects an error-set
# parameter with `error-type-position`, so that shape would be 100% rejected and vacuous.)
SHAPES = ("direct", "wrapper", "tuple", "lambda", "join", "nested")

#: Diagnostics that are legitimate ways of rejecting a program of this scenario.
REJECTING = {"non-exhaustive", "undeclared-error", "unreachable", "type-mismatch", "pattern"}

_OPEN_MODEL = None


def _model():
    global _OPEN_MODEL
    if _OPEN_MODEL is None:
        _OPEN_MODEL = Model(OPEN_SIG)
        _OPEN_MODEL.str_code("a")
    return _OPEN_MODEL


@dataclass
class OpenCase:
    arms: list
    shape: str
    callers: tuple  # error sets, one per caller function
    origin: str = ""
    meta: dict = field(default_factory=dict)

    def key(self) -> str:
        sets = " ; ".join("|".join(s) for s in self.callers)
        return f"{self.shape} [{sets}] :: " + " ;; ".join(show_arm(a) for a in self.arms)


def _arm_lines(arms, wrap=lambda p: p, indent="        "):
    return "".join(f"{indent}{wrap(show_pattern(a.pattern))} => {i + 1}\n" for i, a in enumerate(arms))


def program(case: OpenCase, values) -> str:
    """The whole program: `values[i]` is what caller i returns."""
    arms = case.arms
    out = [SIG.header()]
    n = len(case.callers)
    calls = [f"h(g{i}())" for i in range(n)]
    match case.shape:
        case "direct":
            out.append("fn h(r) {\n    match r {\n" + _arm_lines(arms) + "    }\n}\n")
        case "wrapper":
            out.append("fn h(r) {\n    match r {\n" + _arm_lines(arms) + "    }\n}\nfn w(r) { h(r) }\n")
            calls = [f"w(g{i}())" for i in range(n)]
        case "tuple":
            out.append(
                "fn h(r) {\n    match (r, true) {\n" + _arm_lines(arms, lambda p: f"({p}, _)") + "    }\n}\n"
            )
        case "join":
            # The row of `r` meets a known error before the match (F1's join variant).
            out.append(
                "fn h(r, c: Bool) {\n    let s = if c { r } else { Err(A) }\n    match s {\n"
                + _arm_lines(arms)
                + "    }\n}\n"
            )
            calls = [f"h(g{i}(), true)" for i in range(n)]
        case "nested":
            # The match sits in a helper that the function called by main calls twice.
            out.append(
                "fn h(r) {\n    match r {\n" + _arm_lines(arms) + "    }\n}\n"
                "fn w(r, n: Int) -> Int {\n    if n == 0 { h(r) } else { w(r, n - 1) }\n}\n"
            )
            calls = [f"w(g{i}(), 2)" for i in range(n)]
        case "lambda":
            pass
        case _:
            raise ValueError(case.shape)
    for i, (errs, v) in enumerate(zip(case.callers, values, strict=True)):
        out.append(f"fn g{i}() -> Result<Bool, {' | '.join(errs)}> {{ {show_value(v)} }}\n")
    if case.shape == "lambda":
        out.append(
            "fn main() -> List<Int> {\n    let h = fn(r) {\n        match r {\n"
            + _arm_lines(arms, indent="            ")
            + "        }\n    }\n    ["
            + ", ".join(calls)
            + "]\n}\n"
        )
    else:
        out.append("fn main() -> List<Int> { [" + ", ".join(calls) + "] }\n")
    return "".join(out)


def _mentioned(p, under_err=False) -> set:
    match p:
        case PCtor("Err", args):
            return set().union(*[_mentioned(a, True) for a in args])
        case PCtor(name, _) if under_err:
            return {name}
    if hasattr(p, "alts"):
        return set().union(*[_mentioned(a, under_err) for a in p.alts])
    if hasattr(p, "pattern"):
        return _mentioned(p.pattern, under_err)
    return set()


def judge(_closed_model, case: OpenCase) -> dict:
    model = _model()
    s = model.sort(OPEN_TY)
    errsort = s.accessor(1, 0).range()
    names = ERRORS + ("Other",)

    def among(errs, ok=True):
        def dom(x):
            parts = [s.recognizer(0)(x)] if ok else []
            e = s.accessor(1, 0)(x)
            for name in errs:
                parts.append(z3.And(s.recognizer(1)(x), errsort.recognizer(names.index(name))(e)))
            return z3.Or(*parts)

        return dom

    whole = MatchAnalysis(model, OPEN_TY, case.arms, witnesses_per_class=0)
    x = whole.x
    covered = z3.Or(*whole.full)
    caller_sets = list(case.callers)
    values, uncovered = [], []
    for errs in caller_sets:
        w = model.witness(OPEN_TY, x, among(errs)(x), z3.Not(covered))
        uncovered.append(w)
        if w is None:
            # Nothing falls through for this caller: return one of its errors anyway.
            w = model.witness(OPEN_TY, x, among(errs, ok=False)(x))
        values.append(w)
    # Is the match consistent on its own? Row open iff an unknown error is covered.
    row_open = model.witness(OPEN_TY, x, among(("Other",), ok=False)(x), z3.Not(covered)) is None
    mentioned = set().union(*[_mentioned(a.pattern) for a in case.arms])
    extra = {"A"} if case.shape == "join" else set()
    own_row = names if row_open else tuple(n for n in ERRORS if n in mentioned | extra)
    own_gap = model.witness(OPEN_TY, x, among(own_row)(x), z3.Not(covered))
    expected_accept = not whole.unreachable and own_gap is None and not any(u is not None for u in uncovered)

    text = program(case, values)
    chk = telos.check(text)
    codes = set(chk.codes())
    findings = []

    def finding(kind, detail, **extra):
        findings.append({"kind": kind, "detail": detail, "replay": text, **extra})

    out = {
        "scenario": "open",
        "key": case.key(),
        "origin": case.origin,
        "arms": [show_arm(a) for a in case.arms],
        "checker": {"status": chk.status, "codes": sorted(codes)},
        "model": {
            "caller_uncovered": [None if u is None else show_value(u) for u in uncovered],
            "row_open": row_open,
            "own_gap": None if own_gap is None else show_value(own_gap),
            "unreachable": whole.unreachable,
        },
        "findings": findings,
        "values_run": 0,
    }
    if chk.status == "crashed":
        finding(CRASH, chk.raw[-600:])
        return out
    if chk.status == "incomplete" or any(d.code == "unchecked" for d in chk.diagnostics):
        out["incomplete"] = sorted({d.code + ": " + d.message for d in chk.diagnostics if d.code == "unchecked"})
        return out
    if codes - REJECTING:
        finding(OTHER_DIAG, "; ".join(f"{d.code}: {d.message}" for d in chk.errors() if d.code not in REJECTING))
        return out
    verified = chk.status == "verified"
    if not verified:
        if expected_accept:
            finding(OVER_REJECT, "; ".join(f"{d.code}: {d.message}" for d in chk.errors())[:400])
        return out

    ran = telos.run(text)
    out["values_run"] = len(values)
    bad = [show_value(u) for u in uncovered if u is not None]
    if bad:
        finding(
            SOUNDNESS,
            f"callers return {', '.join(bad)}, which no arm covers; running it: exit {ran.exit} "
            f"{(ran.stderr or ran.stdout).strip()[:200]}",
            confirmed=ran.defect,
            witness=bad[0],
        )
        return out
    if not expected_accept:
        why = f"arm {whole.unreachable[0] + 1} is unreachable" if whole.unreachable else f"{show_value(own_gap)} of its own row is uncovered"
        finding(LENIENT, why)
    expect = [whole.predicted_arm(v) + 1 for v in values]
    if ran.exit != 0:
        finding(RUNTIME_MISMATCH if ran.defect else CRASH, f"exit {ran.exit}: {(ran.stderr or ran.stdout).strip()[:300]}")
    elif telos.ints(ran.stdout) != expect:
        finding(RUNTIME_MISMATCH, f"got {ran.stdout.strip()}, model {expect}")
    return out


# --- generation ----------------------------------------------------------------------

#: The pattern pool of the exhaustive part: Result<Bool, open> patterns of depth 3 with
#: a reduced payload pool.
def open_pool() -> list:
    err = [PWild(), PCtor("A"), PCtor("B", (PWild(),)), PCtor("B", (PLit(0),)), PCtor("C", (PWild(), PWild())),
           PCtor("C", (PLit(True), PWild()))]
    return [PWild(), PCtor("Ok", (PWild(),)), PCtor("Ok", (PLit(True),))] + [PCtor("Err", (e,)) for e in err]


def subsets(names):
    for n in range(1, len(names) + 1):
        yield from itertools.combinations(names, n)


def exhaustive(shape, max_arms):
    ps = open_pool()
    for n in range(1, max_arms + 1):
        for combo in itertools.product(ps, repeat=n):
            for errs in subsets(ERRORS):
                yield OpenCase([Arm(p) for p in combo], shape, (errs,), f"exhaustive(K={max_arms})")


def exhaustive_count(max_arms) -> int:
    n = len(open_pool())
    return sum(n**k for k in range(1, max_arms + 1)) * (2 ** len(ERRORS) - 1)


def sampled(seed, count):
    """Seeded cases with richer patterns, any shape and one or two callers."""
    from .gen import _edit, partition

    rng = random.Random(seed)
    all_sets = list(subsets(ERRORS))
    closed_ty = TResult(BOOL, ERRORS)
    seen = set()
    made = 0
    while made < count:
        # Arms that partition Result<Bool, W> for some written set W, then a few edits.
        written = rng.choice(all_sets)
        arms = [Arm(p) for p in partition(TResult(BOOL, written), rng, 3)]
        if rng.random() < 0.3:
            arms.append(Arm(rng.choice([PWild(), PCtor("Err", (PWild(),))])))
        if rng.random() < 0.5:
            rng.shuffle(arms)
        for _ in range(rng.choice([0, 0, 1, 1, 2])):
            arms = _edit(closed_ty, arms, rng)
        if not arms or len(arms) > 8 or any(a.guard is not None for a in arms):
            continue
        shape = rng.choice(SHAPES)

        def caller():
            if rng.random() < 0.6:
                return tuple(e for e in written if rng.random() < 0.7) or written
            return rng.choice(all_sets)

        callers = (caller(),) if shape == "lambda" or rng.random() < 0.5 else (caller(), caller())
        case = OpenCase(arms, shape, callers, f"sampled(seed={seed})")
        if case.key() in seen:
            continue
        seen.add(case.key())
        made += 1
        yield case


def groups(args):
    if not args.no_exhaustive:
        k = min(3, args.max_arms) if args.max_arms else 3
        yield f"open exhaustive direct K={k}", "open", exhaustive("direct", k), exhaustive_count(k)
        for shape in SHAPES[1:]:
            k2 = min(2, k)
            yield f"open exhaustive {shape} K={k2}", "open", exhaustive(shape, k2), exhaustive_count(k2)
    if args.samples:
        yield f"open sampled seed={args.seed}", "open", sampled(args.seed, args.samples), args.samples


def shrink_candidates(case: OpenCase):
    from .gen import simplifications

    if len(case.callers) > 1:
        for i in range(len(case.callers)):
            yield OpenCase(case.arms, case.shape, case.callers[:i] + case.callers[i + 1 :], case.origin)
    for i, errs in enumerate(case.callers):
        if len(errs) > 1:
            for j in range(len(errs)):
                yield OpenCase(case.arms, case.shape, case.callers[:i] + (errs[:j] + errs[j + 1 :],) + case.callers[i + 1 :], case.origin)
    if case.shape != "direct":
        yield OpenCase(case.arms, "direct", case.callers, case.origin)
    for i in range(len(case.arms)):
        if len(case.arms) > 1:
            yield OpenCase(case.arms[:i] + case.arms[i + 1 :], case.shape, case.callers, case.origin)
    for i, arm in enumerate(case.arms):
        for p in simplifications(arm.pattern):
            yield OpenCase(case.arms[:i] + [Arm(p)] + case.arms[i + 1 :], case.shape, case.callers, case.origin)
