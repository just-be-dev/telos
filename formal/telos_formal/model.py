"""The independent semantics: what a pattern matches, stated as an SMT formula.

A Telos type becomes a Z3 sort (algebraic datatypes for tuples, options, results, error
sets and unions; mathematical integers for `Int`, spec §2.4). A pattern becomes a
predicate over a term of that sort, read straight off the prose of spec §2.3.4
(coverage), §2.3.6 (aliases), §2.3.7 (ranges) and §8.2 (results and errors):

    _ , x            true
    literal          the value equals it
    lo..hi           lo <= value <= hi
    (P, Q)           P matches the first component and Q the second
    K(P, ...)        the value was built by K and each P matches its payload
    P | Q            P matches or Q matches
    P as x           P matches

Questions about a `match` are then satisfiability questions, and a satisfying
assignment is a concrete Telos value that the real runtime can be run on. None of
this shares code or method with the checker (a Maranget matrix algorithm in
`crates/telos-check/src/checker/coverage.rs`) or with the runtime's matcher
(`crates/telos-runtime/src/patterns.rs`).

`String` is modelled as an integer code: patterns can only compare a string with a
literal, so strings behave as an infinite set of atoms. Code `k` of a literal used in
the case is that literal; any other code `n` is rendered as the fresh string "w<n>".
"""

from __future__ import annotations

import z3

from .lang import (
    Arm,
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
    Sig,
    TBool,
    TErr,
    TInt,
    TOption,
    TResult,
    TStr,
    TTuple,
    TUnion,
    TUnit,
    show_type,
)


class Model:
    def __init__(self, sig: Sig):
        self.sig = sig
        self._sorts: dict = {}
        self._str_codes: dict[str, int] = {}
        self._str_names: dict[int, str] = {}

    # --- strings as atoms ------------------------------------------------------------

    def str_code(self, s: str) -> int:
        assert not s.startswith("w"), "literals starting with w collide with fresh strings"
        if s not in self._str_codes:
            code = len(self._str_codes)
            self._str_codes[s] = code
            self._str_names[code] = s
        return self._str_codes[s]

    def str_of(self, code: int) -> str:
        return self._str_names.get(code, f"w{code}")

    # --- sorts -----------------------------------------------------------------------

    def ctors(self, t):
        """The constructors of a datatype-like type: [(name, (payload types...))]."""
        match t:
            case TUnit():
                return [("unit", ())]
            case TTuple(items):
                return [("tuple", tuple(items))]
            case TOption(inner):
                return [("None", ()), ("Some", (inner,))]
            case TResult(ok, errs):
                return [("Ok", (ok,)), ("Err", (TErr(errs),))]
            case TErr(errs):
                return [(e, tuple(ft for _, ft in self.sig.error(e))) for e in errs]
            case TUnion(name):
                return [(c, tuple(p)) for c, p in self.sig.union(name)]
        raise TypeError(t)

    def sort(self, t):
        if isinstance(t, TBool):
            return z3.BoolSort()
        if isinstance(t, (TInt, TStr)):
            return z3.IntSort()
        if t in self._sorts:
            return self._sorts[t]
        name = "T_" + (show_type(t) if not isinstance(t, TErr) else "Err<" + "|".join(t.errs) + ">")
        dt = z3.Datatype(name)
        for cname, payload in self.ctors(t):
            fields = []
            for i, pt in enumerate(payload):
                # A union may mention itself directly (type Nat = | Z | S(Nat)).
                fsort = dt if pt == t else self.sort(pt)
                fields.append((f"{cname}_{i}", fsort))
            dt.declare(cname, *fields)
        s = dt.create()
        self._sorts[t] = s
        return s

    def _ctor_index(self, t, name):
        for i, (cname, payload) in enumerate(self.ctors(t)):
            if cname == name:
                return i, payload
        raise KeyError(f"{name} is not a constructor of {show_type(t) if not isinstance(t, TErr) else t}")

    # --- the meaning of patterns -----------------------------------------------------

    def matches(self, p, t, x, env: dict):
        """A formula true exactly when value `x` of type `t` matches pattern `p`.
        Binders are recorded in `env` as name -> (type, term)."""
        match p:
            case PWild():
                return z3.BoolVal(True)
            case PBind(name):
                env[name] = (t, x)
                return z3.BoolVal(True)
            case PAlias(pattern, name):
                env[name] = (t, x)
                return self.matches(pattern, t, x, env)
            case POr(alts):
                inner: dict = {}
                out = z3.Or(*[self.matches(a, t, x, inner) for a in alts])
                assert not inner, "the fragment has no binders inside or-patterns"
                return out
            case PLit(value):
                if isinstance(t, TBool):
                    return x == z3.BoolVal(value)
                if isinstance(t, TInt):
                    return x == z3.IntVal(value)
                if isinstance(t, TStr):
                    return x == z3.IntVal(self.str_code(value))
                raise TypeError((p, t))
            case PRange(lo, hi):
                assert isinstance(t, TInt)
                return z3.And(x >= lo, x <= hi)
            case PTuple(items):
                if not items:
                    assert isinstance(t, TUnit)
                    return z3.BoolVal(True)
                s = self.sort(t)
                return z3.And(
                    *[
                        self.matches(q, qt, s.accessor(0, i)(x), env)
                        for i, (q, qt) in enumerate(zip(items, t.items, strict=True))
                    ]
                )
            case PCtor(name, args):
                s = self.sort(t)
                idx, payload = self._ctor_index(t, name)
                parts = [s.recognizer(idx)(x)]
                for i, (q, qt) in enumerate(zip(args, payload, strict=True)):
                    parts.append(self.matches(q, qt, s.accessor(idx, i)(x), env))
                return z3.And(*parts)
        raise TypeError(p)

    def guard(self, g, env):
        match g:
            case None:
                return z3.BoolVal(True)
            case GConst(value):
                return z3.BoolVal(value)
            case GIntGt(name, k):
                return env[name][1] > k
            case GBool(name):
                return env[name][1]
        raise TypeError(g)

    def arm(self, arm: Arm, t, x):
        """(pattern formula, pattern-and-guard formula) of one arm."""
        env: dict = {}
        pat = self.matches(arm.pattern, t, x, env)
        return pat, z3.And(pat, self.guard(arm.guard, env))

    # --- values <-> terms ------------------------------------------------------------

    def term(self, t, v):
        """The ground term of a concrete value."""
        if isinstance(t, TBool):
            return z3.BoolVal(v)
        if isinstance(t, TInt):
            return z3.IntVal(v)
        if isinstance(t, TStr):
            return z3.IntVal(self.str_code(v) if v in self._str_codes or not v.startswith("w") else int(v[1:]))
        s = self.sort(t)
        if isinstance(t, TUnit):
            return s.constructor(0)()
        if isinstance(t, TTuple):
            return s.constructor(0)(*[self.term(it, x) for it, x in zip(t.items, v[1], strict=True)])
        idx, payload = self._ctor_index(t, v[1])
        return s.constructor(idx)(*[self.term(pt, x) for pt, x in zip(payload, v[2], strict=True)])

    def value(self, t, e):
        """The concrete value of a ground term from a Z3 model."""
        if isinstance(t, TBool):
            return z3.is_true(e)
        if isinstance(t, TInt):
            return e.as_long()
        if isinstance(t, TStr):
            return self.str_of(e.as_long())
        if isinstance(t, TUnit):
            return ()
        name = e.decl().name()
        if isinstance(t, TTuple):
            return ("tuple", [self.value(it, c) for it, c in zip(t.items, e.children(), strict=True)])
        _, payload = self._ctor_index(t, name)
        return ("ctor", name, [self.value(pt, c) for pt, c in zip(payload, e.children(), strict=True)])

    def holds(self, formula, x, t, v) -> bool:
        """Evaluate a formula over `x` on the concrete value `v` (no solver search)."""
        r = z3.simplify(z3.substitute(formula, (x, self.term(t, v))))
        if z3.is_true(r):
            return True
        if z3.is_false(r):
            return False
        # Ground formulas over integers and datatypes always simplify; if not, decide.
        s = z3.Solver()
        s.add(r)
        return s.check() == z3.sat

    # --- queries ---------------------------------------------------------------------

    def witness(self, t, x, *constraints, avoid=()):
        """A value of type `t` satisfying the constraints, or None when there is none."""
        s = z3.Solver()
        s.set("timeout", 20000)
        s.add(*constraints)
        for v in avoid:
            s.add(x != self.term(t, v))
        r = s.check()
        if r == z3.unsat:
            return None
        if r != z3.sat:
            raise RuntimeError(f"solver answered {r}")
        return self.value(t, s.model().eval(x, model_completion=True))


class MatchAnalysis:
    """Everything the model says about one `match` (arms on a scrutinee of type `ty`,
    optionally restricted to the values satisfying `domain`)."""

    def __init__(self, model: Model, ty, arms, domain=None, witnesses_per_class=2):
        self.model = model
        self.ty = ty
        self.arms = arms
        x = self.x = z3.Const("x", model.sort(ty))
        dom = self.dom = domain(x) if domain else z3.BoolVal(True)
        both = [model.arm(a, ty, x) for a in arms]
        self.pat = [p for p, _ in both]
        self.full = [f for _, f in both]
        unguarded = [p for p, a in zip(self.pat, arms, strict=True) if a.guard is None]

        # Spec §2.3.4: "A guard alone cannot establish coverage": only unguarded arms count.
        self.spec_uncovered = model.witness(ty, x, dom, z3.Not(z3.Or(*unguarded)))
        # What can actually fall through at run time: guards evaluated.
        self.sem_uncovered = model.witness(ty, x, dom, z3.Not(z3.Or(*self.full)))

        # Spec §2.3.4/§2.3.7: an arm is unreachable when every value its pattern matches
        # is matched by an earlier unguarded arm.
        self.unreachable = []
        earlier = []
        for i, a in enumerate(arms):
            if model.witness(ty, x, dom, self.pat[i], z3.Not(z3.Or(*earlier))) is None:
                self.unreachable.append(i)
            if a.guard is None:
                earlier.append(self.pat[i])

        # Values that reach each arm first at run time, to run the real matcher on.
        self.first: dict[int, list] = {}
        before = []
        for i in range(len(arms)):
            found = []
            for _ in range(witnesses_per_class):
                w = model.witness(ty, x, dom, self.full[i], z3.Not(z3.Or(*before)), avoid=found)
                if w is None:
                    break
                found.append(w)
            self.first[i] = found
            before.append(self.full[i])

    def predicted_arm(self, v):
        """Index of the first arm the model says `v` selects, or None."""
        for i, f in enumerate(self.full):
            if self.model.holds(f, self.x, self.ty, v):
                return i
        return None

    def arm_matches(self, i, v) -> bool:
        return self.model.holds(self.full[i], self.x, self.ty, v)
