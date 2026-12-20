"""The bounded fragment of Telos the bug finder talks about: types, values, patterns,
and how each is written in Telos source.

Nothing here knows about the Rust implementation or about Z3. `model.py` gives the
fragment its meaning; `telos.py` asks the real checker and runtime.
"""

from __future__ import annotations

import json
from dataclasses import dataclass, field

# --- types ---------------------------------------------------------------------------


@dataclass(frozen=True)
class TUnit:
    pass


@dataclass(frozen=True)
class TBool:
    pass


@dataclass(frozen=True)
class TInt:
    pass


@dataclass(frozen=True)
class TStr:
    pass


@dataclass(frozen=True)
class TTuple:
    items: tuple


@dataclass(frozen=True)
class TOption:
    inner: object


@dataclass(frozen=True)
class TResult:
    ok: object
    errs: tuple  # error names, in declaration order


@dataclass(frozen=True)
class TErr:
    """The error position of a `Result` (not a value type of its own, spec §8.1)."""

    errs: tuple


@dataclass(frozen=True)
class TUnion:
    name: str


@dataclass(frozen=True)
class Sig:
    """The declarations every generated program starts with."""

    unions: tuple  # ((name, ((ctor, (payload types...)), ...)), ...)
    errors: tuple  # ((name, ((field, type), ...)), ...)

    def union(self, name):
        return dict(self.unions)[name]

    def error(self, name):
        return dict(self.errors)[name]

    def error_names(self):
        return tuple(n for n, _ in self.errors)

    def header(self) -> str:
        out = []
        for name, fields in self.errors:
            if fields:
                inner = ", ".join(f"{f}: {show_type(t)}" for f, t in fields)
                out.append(f"error {name}({inner})")
            else:
                out.append(f"error {name}")
        for name, ctors in self.unions:
            parts = []
            for c, payload in ctors:
                parts.append(f"{c}({', '.join(show_type(t) for t in payload)})" if payload else c)
            out.append(f"type {name} = | " + " | ".join(parts))
        return "\n".join(out) + "\n"


UNIT, BOOL, INT, STR = TUnit(), TBool(), TInt(), TStr()

#: The declarations of the first check. Small on purpose: one nullary error, one with an
#: `Int` payload, one with two fields; an enumeration, a union with payloads and a
#: recursive union.
SIG = Sig(
    unions=(
        ("Color", (("Red", ()), ("Green", ()), ("Blue", ()))),
        ("Shape", (("Dot", ()), ("Circle", (INT,)), ("Pair", (BOOL, TUnion("Color"))))),
        ("Nat", (("Z", ()), ("S", (TUnion("Nat"),)))),
    ),
    errors=(
        ("A", ()),
        ("B", (("code", INT),)),
        ("C", (("flag", BOOL), ("why", STR))),
    ),
)


def show_type(t) -> str:
    match t:
        case TUnit():
            return "Unit"
        case TBool():
            return "Bool"
        case TInt():
            return "Int"
        case TStr():
            return "String"
        case TTuple(items):
            return "(" + ", ".join(show_type(i) for i in items) + ")"
        case TOption(inner):
            return show_type(inner) + "?"
        case TResult(ok, errs):
            return f"Result<{show_type(ok)}, {' | '.join(errs)}>"
        case TUnion(name):
            return name
    raise TypeError(t)


# --- values --------------------------------------------------------------------------
# A value is a Python tree: (), bool, int, str, ("tuple", [..]), ("ctor", name, [..]).
# `Ok`, `Err`, `Some`, `None`, union constructors and errors are all ("ctor", ...).


def show_value(v) -> str:
    if v == ():
        return "()"
    if isinstance(v, bool):
        return "true" if v else "false"
    if isinstance(v, int):
        return str(v)
    if isinstance(v, str):
        return json.dumps(v, ensure_ascii=False)
    if v[0] == "tuple":
        return "(" + ", ".join(show_value(x) for x in v[1]) + ")"
    if v[0] == "ctor":
        if not v[2]:
            return v[1]
        return f"{v[1]}({', '.join(show_value(x) for x in v[2])})"
    raise TypeError(v)


# --- patterns ------------------------------------------------------------------------


@dataclass(frozen=True)
class PWild:
    pass


@dataclass(frozen=True)
class PBind:
    name: str


@dataclass(frozen=True)
class PLit:
    value: object  # bool, int or str


@dataclass(frozen=True)
class PRange:
    lo: int
    hi: int


@dataclass(frozen=True)
class PTuple:
    items: tuple  # () is the unit pattern


@dataclass(frozen=True)
class PCtor:
    name: str
    args: tuple = ()


@dataclass(frozen=True)
class POr:
    alts: tuple


@dataclass(frozen=True)
class PAlias:
    pattern: object
    name: str


# Guards: a tiny language whose meaning the model can state exactly.
@dataclass(frozen=True)
class GConst:
    """`if t` / `if f`, where `t` and `f` are Bool parameters the harness passes as
    `true` and `false`: a guard the checker cannot see through."""

    value: bool


@dataclass(frozen=True)
class GIntGt:
    """`if NAME > K` for an `Int` binder of the arm's pattern."""

    name: str
    k: int


@dataclass(frozen=True)
class GBool:
    """`if NAME` for a `Bool` binder of the arm's pattern."""

    name: str


@dataclass(frozen=True)
class Arm:
    pattern: object
    guard: object = None


def show_pattern(p, top=True) -> str:
    match p:
        case PWild():
            return "_"
        case PBind(name):
            return name
        case PLit(value):
            return show_value(value)
        case PRange(lo, hi):
            return f"{lo}..{hi}"
        case PTuple(items):
            return "(" + ", ".join(show_pattern(i) for i in items) + ")"
        case PCtor(name, args):
            if not args:
                return name
            return f"{name}({', '.join(show_pattern(a) for a in args)})"
        case POr(alts):
            return " | ".join(show_pattern(a, top=False) for a in alts)
        case PAlias(pattern, name):
            inner = show_pattern(pattern, top=False)
            # `as` takes one base pattern (§2.3.6): group an or-pattern or another alias.
            if isinstance(pattern, (POr, PAlias)):
                inner = f"({inner})"
            return f"{inner} as {name}"
    raise TypeError(p)


def show_guard(g) -> str:
    match g:
        case None:
            return ""
        case GConst(value):
            return " if t" if value else " if f"
        case GIntGt(name, k):
            return f" if {name} > {k}"
        case GBool(name):
            return f" if {name}"
    raise TypeError(g)


def show_arm(arm: Arm) -> str:
    return show_pattern(arm.pattern) + show_guard(arm.guard)


def pattern_size(p) -> int:
    match p:
        case PTuple(items):
            return 1 + sum(pattern_size(i) for i in items)
        case PCtor(_, args):
            return 1 + sum(pattern_size(a) for a in args)
        case POr(alts):
            return 1 + sum(pattern_size(a) for a in alts)
        case PAlias(pattern, _):
            return 1 + pattern_size(pattern)
    return 1


@dataclass
class Case:
    """One generated question: a scrutinee type and the arms of a `match` on it."""

    ty: object
    arms: list
    origin: str = ""  # how the generator made it (for reports)
    meta: dict = field(default_factory=dict)

    def key(self) -> str:
        return show_type(self.ty) + " :: " + " ;; ".join(show_arm(a) for a in self.arms)
