"""The group `integers` of golden.py: every operation and function of the integer types (§2.3.9) at and around its limits."""

FIXED = ["Int8", "Int16", "Int32", "Int64", "UInt8", "UInt16", "UInt32", "UInt64"]
LIMITS = {t: (0, 2 ** int(t[4:]) - 1) if t[0] == "U" else (-2 ** (int(t[3:]) - 1), 2 ** (int(t[3:]) - 1) - 1) for t in FIXED}
BINARY = ["wrapping_add", "wrapping_sub", "wrapping_mul", "bit_and", "bit_or", "bit_xor"]
CHECKED = ["checked_add", "checked_sub", "checked_mul", "checked_div"]
FUNCTIONS = BINARY + CHECKED + ["bit_not", "shift_left", "shift_right", "checked_from", "wrapping_from", "from"]


def limit_calls():
    """A program with a function for every operation, and the calls that take each to its limits."""
    near = lambda ns: sorted({n + d for n in ns for d in (-1, 0, 1)})
    points = near([0, 7, 10] + [s * 2**k for k in (7, 8, 15, 16, 29, 30, 31, 32, 59, 60, 61, 62, 63, 64) for s in (1, -1)])
    text, calls = "", []
    def add(name, params, result, body, arguments):
        nonlocal text
        text += f"fn {name}({', '.join(f'{n}: {t}' for n, t in zip('ab', params))}) -> {result} {{ {body} }}\n"
        calls.extend({"call": name, "args": [{"int": str(n)} for n in ns]} for ns in arguments)
    for t in FIXED + ["Int"]:
        held = [n for n in points if t == "Int" or LIMITS[t][0] <= n <= LIMITS[t][1]]
        if t == "Int": held += [2**90 + 5, -(2**90) - 5, 2**64 + 255, -(2**64) - 129]
        pairs = [(a, b) for a in held for b in held]
        bits = int(t.lstrip("UInt") or 0)
        for i, op in enumerate("+-*/%"): add(f"op{i}_{t}", [t, t], t, f"a {op} b", pairs)
        for i, op in enumerate(["<", "<=", "==", "!="]): add(f"cmp{i}_{t}", [t, t], "Bool", f"a {op} b", pairs)
        for u in FIXED + ["Int"]:
            if t == "Int" or u in LIMITS and LIMITS[t][0] <= LIMITS[u][0] and LIMITS[u][1] <= LIMITS[t][1]: add(f"from_{t}_{u}", [u], t, f"{t}.from(a)", [(n,) for n in points])
            if t == "Int": continue
            add(f"checked_{t}_{u}", [u], t + "?", f"{t}.checked_from(a)", [(n,) for n in points])
            add(f"wrapping_{t}_{u}", [u], t, f"{t}.wrapping_from(a)", [(n,) for n in points + [2**90 + 200, -(2**90) - 200, 2**64 + 2**63, -(2**65) - 1]])
        if t == "Int": continue
        if LIMITS[t][0] < 0: add(f"negate_{t}", [t], t, "-a", [(n,) for n in held])
        add(f"not_{t}", [t], t, f"{t}.bit_not(a)", [(n,) for n in points])
        for f in BINARY: add(f"{f}_{t}", [t, t], t, f"{t}.{f}(a, b)", pairs)
        for f in CHECKED: add(f"{f}_{t}", [t, t], t + "?", f"{t}.{f}(a, b)", pairs)
        for f in ("shift_left", "shift_right"): add(f"{f}_{t}", [t, "Int"], t, f"{t}.{f}(a, b)", [(a, b) for a in held for b in [-2**70, -1, *range(bits + 1), 2**61, 2**64, 2**70]])
        add(f"show_{t}", [t], "String", '"{a}"', [(n,) for n in points])
        add(f"match_{t}", [t], "Int", f"match a {{ {LIMITS[t][0]}..0 => 0\n1..{LIMITS[t][1] // 2} => 1\n{LIMITS[t][1] // 2 + 1}..{LIMITS[t][1] - 1} => 2\n{LIMITS[t][1]} => 3 }}", [(n,) for n in held])
    return text, calls
