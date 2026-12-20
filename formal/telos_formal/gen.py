"""Bounded generation of `match` cases.

Two generators, both deterministic:

* `exhaustive(...)`: for a type, every arm list of length <= K whose patterns come
  from the complete pool of patterns of depth <= D (no or-patterns, aliases, guards).
  Within those bounds nothing is skipped.
* `sampled(...)`: seeded pseudo-random cases near the coverage boundary: start from a
  set of arms that partitions the type, then apply a few edits (drop, reorder,
  duplicate, merge into an or-pattern, generalize, specialize, alias, guard). These
  reach deeper types and the pattern forms the exhaustive pools leave out.
"""

from __future__ import annotations

import itertools
import random

from .lang import (
    BOOL,
    INT,
    SIG,
    STR,
    UNIT,
    Arm,
    Case,
    GBool,
    GConst,
    GIntGt,
    PAlias,
    PBind,
    PCtor,
    PLit,
    POr,
    PRange,
    PTuple,
    PWild,
    TBool,
    TErr,
    TInt,
    TOption,
    TResult,
    TStr,
    TTuple,
    TUnion,
    TUnit,
    pattern_size,
)

#: Integer patterns of the pools: literals and ranges that overlap, abut and nest, on
#: both sides of zero, and one literal past i64 (Int is exact, spec §2.4).
INT_PATTERNS = (PLit(0), PLit(1), PRange(0, 1), PRange(1, 3), PRange(-2, 0), PLit(9223372036854775808))
#: The small pool used inside the exhaustive enumeration.
INT_PATTERNS_SMALL = (PLit(0), PRange(0, 1), PRange(1, 3))
STR_PATTERNS = (PLit("a"), PLit(""), PLit("é"))
STR_PATTERNS_SMALL = (PLit("a"),)

COLOR, SHAPE, NAT = TUnion("Color"), TUnion("Shape"), TUnion("Nat")

#: Types the exhaustive enumeration walks: (type, pattern depth D, max arms K).
EXHAUSTIVE_TYPES = (
    (BOOL, 1, 4),
    (UNIT, 1, 3),
    (INT, 1, 4),
    (STR, 1, 4),
    (COLOR, 1, 4),
    (TOption(BOOL), 2, 4),
    (TTuple((BOOL, BOOL)), 2, 3),
    (TOption(TOption(BOOL)), 2, 3),
    (TResult(BOOL, ("A",)), 2, 4),
    (TResult(UNIT, ("A", "B")), 2, 3),
    (TResult(BOOL, ("A", "B")), 3, 3),
    (NAT, 2, 4),
    (NAT, 3, 3),
    (SHAPE, 2, 3),
    (TTuple((COLOR, BOOL)), 2, 3),
    (TOption(INT), 2, 3),
    (TTuple((INT, BOOL)), 2, 3),
)

#: Types the sampler draws from.
SAMPLED_TYPES = (
    INT,
    STR,
    TTuple((INT, INT)),
    TTuple((BOOL, BOOL, BOOL)),
    TTuple((COLOR, COLOR)),
    TOption(SHAPE),
    TOption(TOption(COLOR)),
    TTuple((NAT, NAT)),
    TResult(INT, ("A", "B", "C")),
    TResult(TOption(SHAPE), ("A", "B")),
    TResult(TTuple((BOOL, STR)), ("C",)),
    TResult(TResult(BOOL, ("A",)), ("B", "C")),
    TTuple((TOption(INT), TResult(COLOR, ("A", "B")))),
    TOption(TTuple((SHAPE, NAT))),
    TTuple((STR, TOption(BOOL))),
    TResult(NAT, ("A", "C")),
    SHAPE,
    NAT,
)


def payloads(t, sig=SIG):
    """[(constructor pattern builder, payload types)] of a type with constructors."""
    match t:
        case TOption(inner):
            return [("None", ()), ("Some", (inner,))]
        case TResult(ok, errs):
            return [("Ok", (ok,)), ("Err", (TErr(errs),))]
        case TErr(errs):
            return [(e, tuple(ft for _, ft in sig.error(e))) for e in errs]
        case TUnion(name):
            return [(c, tuple(p)) for c, p in sig.union(name)]
    raise TypeError(t)


def pool(t, depth, small=True) -> list:
    """Every pattern for `t` with at most `depth` nested constructor/tuple layers."""
    out = [PWild()]
    match t:
        case TBool():
            return out + [PLit(True), PLit(False)]
        case TUnit():
            return out + [PTuple(())]
        case TInt():
            return out + list(INT_PATTERNS_SMALL if small else INT_PATTERNS)
        case TStr():
            return out + list(STR_PATTERNS_SMALL if small else STR_PATTERNS)
    if depth <= 0:
        return out
    if isinstance(t, TTuple):
        for combo in itertools.product(*[pool(i, depth - 1, small) for i in t.items]):
            out.append(PTuple(tuple(combo)))
        return out
    for name, payload in payloads(t):
        for combo in itertools.product(*[pool(p, depth - 1, small) for p in payload]):
            out.append(PCtor(name, tuple(combo)))
    return out


def exhaustive(t, depth, max_arms):
    """Every arm list of 1..max_arms patterns from pool(t, depth)."""
    ps = pool(t, depth)
    for n in range(1, max_arms + 1):
        for combo in itertools.product(ps, repeat=n):
            yield Case(t, [Arm(p) for p in combo], f"exhaustive(D={depth},K={max_arms})")


def exhaustive_count(t, depth, max_arms) -> int:
    n = len(pool(t, depth))
    return sum(n**k for k in range(1, max_arms + 1))


# --- sampler -------------------------------------------------------------------------


def partition(t, rng: random.Random, depth: int) -> list:
    """Patterns that together match every value of `t` (in a random refinement)."""
    if depth <= 0 or rng.random() < 0.2:
        return [PWild()]
    match t:
        case TBool():
            return [PLit(True), PLit(False)]
        case TUnit():
            return [PTuple(())]
        case TInt():
            cuts = sorted(rng.sample([-3, -1, 0, 1, 2, 5, 9], rng.randint(1, 3)))
            out = []
            for lo, hi in zip(cuts, cuts[1:] + [cuts[-1]]):
                if lo == hi or rng.random() < 0.4:
                    out.append(PLit(lo))
                else:
                    out.append(PRange(lo, hi - 1) if hi - 1 > lo else PLit(lo))
            return out + [PWild()]
        case TStr():
            return rng.sample(list(STR_PATTERNS), rng.randint(1, 2)) + [PWild()]
        case TTuple(items):
            return [PTuple(c) for c in _product(items, rng, depth)]
    out = []
    ctors = payloads(t)
    if isinstance(t, TErr) and len(ctors) > 1 and rng.random() < 0.3:
        # An error set covered by some named errors and a catch-all.
        keep = rng.sample(ctors, rng.randint(1, len(ctors) - 1))
        for name, payload in keep:
            out += [PCtor(name, c) for c in _product(payload, rng, depth)]
        return out + [PWild()]
    for name, payload in ctors:
        out += [PCtor(name, c) for c in _product(payload, rng, depth)]
    return out


def _product(types, rng, depth, cap=12):
    parts = [partition(t, rng, depth - 1) for t in types]
    rows = list(itertools.product(*parts))
    if len(rows) > cap:
        # Too many rows: refine one component only.
        i = rng.randrange(len(types))
        rows = [tuple(q if j == i else PWild() for j in range(len(types))) for q in parts[i]]
    return rows


def positions(p, t, under_or=False, path=()):
    """Every subpattern with its type: (path, pattern, type, inside an or-pattern)."""
    yield path, p, t, under_or
    match p:
        case PTuple(items) if items:
            for i, (q, qt) in enumerate(zip(items, t.items, strict=True)):
                yield from positions(q, qt, under_or, path + (i,))
        case PCtor(name, args):
            payload = dict(payloads(t))[name]
            for i, (q, qt) in enumerate(zip(args, payload, strict=True)):
                yield from positions(q, qt, under_or, path + (i,))
        case POr(alts):
            for i, q in enumerate(alts):
                yield from positions(q, t, True, path + (i,))
        case PAlias(pattern, _):
            yield from positions(pattern, t, under_or, path + (0,))


def replace(p, path, new):
    if not path:
        return new
    i, rest = path[0], path[1:]
    match p:
        case PTuple(items):
            return PTuple(items[:i] + (replace(items[i], rest, new),) + items[i + 1 :])
        case PCtor(name, args):
            return PCtor(name, args[:i] + (replace(args[i], rest, new),) + args[i + 1 :])
        case POr(alts):
            return POr(alts[:i] + (replace(alts[i], rest, new),) + alts[i + 1 :])
        case PAlias(pattern, name):
            return PAlias(replace(pattern, rest, new), name)
    raise TypeError(p)


def names(p) -> set:
    match p:
        case PBind(name):
            return {name}
        case PAlias(pattern, name):
            return {name} | names(pattern)
        case PTuple(items):
            return set().union(*[names(i) for i in items]) if items else set()
        case PCtor(_, args):
            return set().union(*[names(a) for a in args]) if args else set()
        case POr(alts):
            return set().union(*[names(a) for a in alts])
    return set()


def _edit(t, arms: list, rng: random.Random) -> list:
    arms = list(arms)
    kind = rng.choice(
        ["drop", "drop", "swap", "dup", "merge", "generalize", "specialize", "specialize", "alias", "guard", "guard", "wild", "move-last"]
    )
    i = rng.randrange(len(arms))
    arm = arms[i]
    if kind == "drop" and len(arms) > 1:
        del arms[i]
    elif kind == "swap" and len(arms) > 1:
        j = rng.randrange(len(arms))
        arms[i], arms[j] = arms[j], arms[i]
    elif kind == "dup":
        arms.insert(rng.randint(i, len(arms)), arm)
    elif kind == "merge" and len(arms) > 1:
        j = rng.choice([k for k in range(len(arms)) if k != i])
        a, b = arms[i], arms[j]
        if a.guard is None and b.guard is None and not names(a.pattern) and not names(b.pattern):
            merged = Arm(POr(_alts(a.pattern) + _alts(b.pattern)))
            arms = [x for k, x in enumerate(arms) if k not in (i, j)]
            arms.insert(min(i, j), merged)
    elif kind == "generalize":
        ps = [(path, q) for path, q, _, _ in positions(arm.pattern, t) if path and not names(q)]
        if ps:
            path, _ = rng.choice(ps)
            arms[i] = Arm(replace(arm.pattern, path, PWild()), arm.guard)
    elif kind == "specialize":
        ps = [(path, qt) for path, q, qt, _ in positions(arm.pattern, t) if isinstance(q, PWild)]
        if ps:
            path, qt = rng.choice(ps)
            choices = pool(qt, 1, small=False)[1:]
            if choices:
                arms[i] = Arm(replace(arm.pattern, path, rng.choice(choices)), arm.guard)
    elif kind == "alias":
        ps = [(path, q) for path, q, _, under in positions(arm.pattern, t) if not under and not isinstance(q, (PAlias, PBind))]
        if ps:
            path, q = rng.choice(ps)
            used = names(arm.pattern)
            name = next(n for n in ("w", "v", "u", "s", "r") if n not in used)
            arms[i] = Arm(replace(arm.pattern, path, PAlias(q, name)), arm.guard)
    elif kind == "guard" and arm.guard is None:
        ps = [
            (path, qt)
            for path, q, qt, under in positions(arm.pattern, t)
            if isinstance(q, PWild) and not under and isinstance(qt, (TInt, TBool))
        ]
        if ps and rng.random() < 0.6:
            path, qt = rng.choice(ps)
            if isinstance(qt, TInt):
                arms[i] = Arm(replace(arm.pattern, path, PBind("n")), GIntGt("n", rng.choice([-1, 0, 2])))
            else:
                arms[i] = Arm(replace(arm.pattern, path, PBind("b")), GBool("b"))
        else:
            arms[i] = Arm(arm.pattern, GConst(rng.random() < 0.5))
    elif kind == "wild":
        arms.append(Arm(PWild()))
    elif kind == "move-last" and len(arms) > 1:
        arms.append(arms.pop(i))
    return arms


def _alts(p) -> tuple:
    return p.alts if isinstance(p, POr) else (p,)


def sampled(seed: int, count: int, max_arms=8, max_size=40):
    """`count` seeded cases over SAMPLED_TYPES (deterministic for a given seed)."""
    rng = random.Random(seed)
    made = 0
    seen = set()
    while made < count:
        t = rng.choice(SAMPLED_TYPES)
        arms = [Arm(p) for p in partition(t, rng, rng.randint(1, 3))]
        if rng.random() < 0.5:
            rng.shuffle(arms)
        edits = rng.choice([0, 1, 1, 2, 2, 3, 4])
        for _ in range(edits):
            arms = _edit(t, arms, rng)
        if not arms or len(arms) > max_arms or sum(pattern_size(a.pattern) for a in arms) > max_size:
            continue
        case = Case(t, arms, f"sampled(seed={seed})")
        if case.key() in seen:
            continue
        seen.add(case.key())
        made += 1
        yield case


# --- shrinking -----------------------------------------------------------------------


def simplifications(p, bound=frozenset()):
    """Patterns one step simpler than `p`, keeping the binders named in `bound`."""
    if isinstance(p, (PWild,)):
        return
    if not (names(p) & set(bound)):
        yield PWild()
    match p:
        case PAlias(pattern, name):
            if name not in bound:
                yield pattern
            for q in simplifications(pattern, bound):
                yield PAlias(q, name)
        case POr(alts):
            for i in range(len(alts)):
                rest = alts[:i] + alts[i + 1 :]
                yield rest[0] if len(rest) == 1 else POr(rest)
            for i, a in enumerate(alts):
                for q in simplifications(a, bound):
                    yield POr(alts[:i] + (q,) + alts[i + 1 :])
        case PTuple(items):
            for i, a in enumerate(items):
                for q in simplifications(a, bound):
                    yield PTuple(items[:i] + (q,) + items[i + 1 :])
        case PCtor(name, args):
            for i, a in enumerate(args):
                for q in simplifications(a, bound):
                    yield PCtor(name, args[:i] + (q,) + args[i + 1 :])
        case PRange(lo, _):
            yield PLit(lo)
