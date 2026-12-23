#!/usr/bin/env -S python3 -I
"""Compare the journal codec, its records and the ID texts with Rust, on generated and damaged bytes.

  (cd tools/reference/journal-ref && cargo build --release --bin codec)
  blood build telos.journal_codec.main -o out/journal-codec
  tools/parity_journal_codec.py [--mutants N] [--seed S]

Values are encoded here a third time, from the table in crates/telos-journal/src/codec.rs, and both
sides must accept them and write the same bytes. Real journals come from `codec journals`: runs of
DurableRun over a MemoryStore. A mutant must get the same answer: accepted with the same rendering and
the same bytes, or refused with the same words. The differences of differences/journal-codec.md are
counted apart. Blood runs with a 256 KiB stack, so any native recursion shows.
"""
import argparse
import os
import random
import re
import resource
import struct
import subprocess
import sys
from collections import Counter
from pathlib import Path

BLOOD = Path(__file__).resolve().parent.parent
CHARS = ["a", "Z", "0", "é", "漢", "😀", "\0", "\n", "\t", '"', "\\", ";", ":", "\x7f", "\x85", "\xa0", "\u0301", "\u200b", "\u2028", "\ud7ff", "\ue000", "\ufeff", "\uffff", "\U0010ffff", "'", "-", " "]
NON_FINITE = [0x7FF << 52, 0xFFF << 52, 0x7FF8 << 48, 0xFFF8 << 48 | 1, 0x7FF << 52 | 1, 0xFFFFFFFFFFFFFFFF]
FLOATS = [0, 1 << 63, 1, 0x000FFFFFFFFFFFFF, 0x7FEFFFFFFFFFFFFF, 0x3FB999999999999A, 0x3EE4F8B588E368F1, 0x430C6BF526340000]
NUMBERS = ["0", "1", "2", "3", "00", "01", "-1", "+1", "", " 1", "1 ", "9" * 19, "18446744073709551615", "18446744073709551616", "9223372036854775807", "9223372036854775808", "4294967295", "4294967296", "9" * 40, "é", "1e3", "0x1"]
TAGS = b"UTFIDSGLPVCROENHRXAKWTZocwdf;-09a\0\xff"


# --- canonical bytes ---------------------------------------------------------------------------------

def nat(n):
    return b"%d;" % n


def text(s):
    b = s.encode()
    return nat(len(b)) + b


def some_text(rng):
    if rng.random() < 0.05:
        return "x" * rng.choice([100, 127, 128, 129, 1000])
    return "".join(rng.choice(CHARS) for _ in range(rng.choice([0, 1, 1, 2, 3, 8, 24])))


def integer(rng):
    n = rng.choice([0, 1, 7, 10, 1 << 30, 1 << 62, (1 << 63) - 1, 1 << 63, 1 << 64, 10**29, rng.getrandbits(rng.choice([8, 64, 400]))])
    return b"%d;" % (n if rng.random() < 0.5 else -n)


def value(rng, depth):
    kind = rng.choice("UTFIDSG" if depth == 0 else "UTFIDSGLLPPVVVVCCC")
    if kind in "UTF":
        return kind.encode()
    if kind == "I":
        return b"I" + integer(rng)
    if kind == "G":
        return b"G" + integer(rng) + integer(rng)
    if kind == "D":
        bits = rng.choice(NON_FINITE) if rng.random() < 0.05 else rng.choice(FLOATS) if rng.random() < 0.5 else rng.getrandbits(64) if rng.random() < 0.5 else struct.unpack(">Q", struct.pack(">d", rng.uniform(-1e6, 1e6)))[0]
        return b"D%016x;" % bits
    if kind == "S":
        return b"S" + text(some_text(rng))
    n = rng.randint(2 if kind == "P" else 0, 4)
    if kind == "V":
        # Mostly constructors a program has: Rust renders the others in its debug form.
        family, tag, n = rng.choice([(b"R", "Ok", 1), (b"R", "Err", 1), (b"O", "Some", 1), (b"O", "None", 0), (b"E", some_text(rng), n), (b"N" + text(some_text(rng)), some_text(rng), n)])
        if rng.random() < 0.03:
            family, tag, n = rng.choice([b"R", b"O"]), some_text(rng), rng.randint(0, 4)
        return b"V" + family + text(tag) + nat(n) + b"".join(value(rng, depth - 1) for _ in range(n))
    if kind == "C":
        names = sorted({some_text(rng) for _ in range(n)}, key=lambda s: s.encode())
        return b"C" + nat(len(names)) + b"".join(text(k) + value(rng, depth - 1) for k in names)
    return kind.encode() + nat(n) + b"".join(value(rng, depth - 1) for _ in range(n))


def deep(rng, depth):
    """A value `depth` containers deep."""
    before, after = [], []
    for _ in range(depth):
        a, b = rng.choice([(b"L1;", b""), (b"L2;T", b""), (b"P2;", b"U"), (b"VO4;Some1;", b""), (b"VN1;a1;E2;", b"F"), (b"C1;1;a", b""), (b"C2;1;a", b"1;bU")])
        before.append(a)
        after.append(b)
    return b"".join(before) + value(rng, 1) + b"".join(reversed(after))


def run_id(rng):
    return "".join(rng.choice("abzAZ09-_.") for _ in range(rng.choice([1, 5, 128])))


def path(rng):
    return "0" + "".join(".%d" % rng.choice([0, 1, 12, 4294967295]) for _ in range(rng.choice([0, 0, 1, 3])))


def op(rng):
    return text(run_id(rng)) + text(path(rng)) + nat(rng.choice([0, 3, (1 << 64) - 1]))


def digest(rng):
    return "%064x" % rng.getrandbits(256)


def values(rng):
    n = rng.randint(0, 3)
    return nat(n) + b"".join(value(rng, 2) for _ in range(n))


def record(rng):
    kind = rng.choice(b"HRXAKWTZ")
    out = bytes([kind])
    if kind == ord("H"):
        out += text(rng.choice(["telos-journal/2", some_text(rng)])) + text(run_id(rng)) + text(digest(rng)) + text(some_text(rng)) + text(some_text(rng)) + nat(rng.choice([1, 0, (1 << 32) - 1])) + text("main") + values(rng)
        n = rng.randint(0, 3)
        return out + nat(n) + b"".join(text(some_text(rng)) + text("v1") + rng.choice([b"o", b"c", b"w"]) for _ in range(n))
    if kind == ord("T"):
        n, m = rng.randint(0, 3), rng.randint(0, 3)
        return out + nat(n) + b"".join(op(rng) + value(rng, 2) for _ in range(n)) + nat(m) + b"".join(op(rng) for _ in range(m))
    if kind == ord("Z"):
        return out + rng.choice([b"c", b"d" + value(rng, 3), b"f" + text("defect") + text(some_text(rng)) + text(some_text(rng))])
    out += op(rng)
    if kind == ord("R"):
        return out + text(some_text(rng)) + text("Name") + text("v1") + text(digest(rng)) + values(rng)
    return out + (nat(rng.choice([1, (1 << 64) - 1])) if kind == ord("X") else value(rng, 3) if kind == ord("A") else b"")


def id_text(rng):
    r, p, s = run_id(rng), path(rng), rng.choice(["0", "3", "18446744073709551615"])
    return rng.choice([r, p, digest(rng), f"{r}/{p}/{s}", f"{r}/{p}/{s}@{digest(rng)}"])


# --- damage --------------------------------------------------------------------------------------------

def mutate(rng, data, other):
    for _ in range(rng.choice([1, 1, 1, 2, 4])):
        n = len(data)
        a, b = sorted((rng.randint(0, n), rng.randint(0, n)))
        kind = rng.randrange(10)
        if kind == 0:
            data = data[:a]
        elif kind == 1 and n:
            i = rng.randrange(n)
            data = data[:i] + bytes([rng.randrange(256)]) + data[i + 1:]
        elif kind == 2 and n:
            i = rng.randrange(n)
            data = data[:i] + bytes([rng.choice(TAGS)]) + data[i + 1:]
        elif kind == 3:
            data = data[:a] + bytes(rng.choice(TAGS) for _ in range(rng.randint(1, 3))) + data[a:]
        elif kind == 4:
            data = data[:a] + data[min(n, a + rng.randint(1, 4)):]
        elif kind == 5:
            data = data[:b] + data[a:b][:200] + data[b:]
        elif kind == 6:
            at = rng.randint(0, len(other))
            data = data[:a] + other[at:]
        else:  # a number: the likeliest place for overflow, huge counts and other spellings
            found = [m.span(1) for m in re.finditer(rb"(-?\d+);", data)]
            if not found:
                continue
            i, j = rng.choice(found)
            old = data[i:j]
            new = rng.choice(NUMBERS).encode() if rng.random() < 0.6 else b"%d" % (int(old) + rng.choice([-1, 1, 2]))
            data = data[:i] + new + data[j:]
    return data


def mutate_text(rng, s):
    for _ in range(rng.choice([1, 1, 2])):
        i = rng.randint(0, len(s))
        s = s[:i] + rng.choice(["", rng.choice("/@.0aF9 "), rng.choice(CHARS), rng.choice(NUMBERS)]) + s[i + rng.randint(0, 2):]
    return s


# --- comparing ------------------------------------------------------------------------------------------

def small_stack():
    resource.setrlimit(resource.RLIMIT_STACK, (256 * 1024, 256 * 1024))


def answers(binary, cases, limit):
    data = b"".join(b"%s %s\n" % (kind.encode(), data.hex().encode()) for kind, data in cases)
    run = subprocess.run([binary], input=data, capture_output=True, preexec_fn=limit, timeout=1200)
    return run.stdout.decode().splitlines(), run


def unescaped(message):
    """Rust's quoted text with the non-ASCII characters it escapes written out."""
    return re.sub(r"\\(\\|u\{([0-9a-f]+)\})", lambda m: m[0] if not m[2] or int(m[2], 16) < 0xA0 else chr(int(m[2], 16)), message)


# How Rust renders a non-finite Float, or an Option or Result under another constructor, and what holds it.
DEBUG_FORM = re.compile(r"(answer to \S+: )?(Variant \{ family: |List\(\[|Tuple\(\[|Record\(\{|Float\()")


def intended(kind, data, rust, blood):
    """The entry of differences/journal-codec.md that explains two answers that are not equal."""
    r, b = ([(w[0], bytes.fromhex(w[1:]).decode()) if w[:1] in "+-" else (w, "") for w in s.split()] if kind == "i" else [(s.split(" ", 1)[0], bytes.fromhex(s.split(" ", 1)[1]).decode())] for s in (rust, blood))
    if [x[0] for x in r] != [x[0] for x in b]:
        return None
    if r[0][0] == "ok":
        if kind == "r" and data[:1] == b"Z" and r[0][1].startswith("terminal outcome ") and b[0][1].startswith("terminal outcome "):
            return "an outcome in Telos text"
        return "a value no program can hold in Telos text" if DEBUG_FORM.match(r[0][1]) else None
    return "a quoted non-ASCII character as it is" if [unescaped(x[1]) for x in r] == [x[1] for x in b] else None


def verdict(kind, answer):
    if kind == "i":
        return "id " + "".join(w[0] for w in answer.split())
    word, shown = answer.split(" ", 1)
    if word != "err":
        return f"{kind} {word}"
    return f"{kind} " + re.sub(r'"(\\.|[^"\\])*"|(?<=byte )\d+|(?<=digest ).*', "..", bytes.fromhex(shown).decode(), flags=re.S)


def compare(args, cases, canonical, tally, differences):
    rust, run = answers(args.reference, cases, None)
    if len(rust) != len(cases):
        sys.exit(f"the Rust side stopped at case {len(rust)}: {run.stderr.decode()[-1000:]}")
    blood, run = answers(args.bin, cases, small_stack)
    bad = 0
    if len(blood) != len(cases) or run.returncode != 0:
        kind, data = cases[min(len(blood), len(cases) - 1)]
        print(f"BLOOD STOPPED (exit {run.returncode}) near {kind} {data[:200]!r}\n{run.stderr.decode()[-1000:]}")
        bad += 1
    for (kind, data), r, b in zip(cases, rust, blood):
        tally[verdict(kind, r)] += 1
        why = None if r == b else intended(kind, data, r, b)
        if why:
            differences[why] += 1
        if (r != b and not why) or (canonical and kind != "i" and not r.startswith("ok ")):
            bad += 1
            if bad <= 10:
                print(f"DIFFERS {kind} {data[:300]!r}\n  rust  {r[:300]}\n  blood {b[:300]}")
    return bad


def outcomes(args, rng):
    """`Outcome.show` against the rendering of its parts, which `compare` checks."""
    cases = [("v", value(rng, 3)) for _ in range(2000)]
    shown, _ = answers(args.bin, cases, small_stack)
    records = [("r", b"Zc")] + [("r", b"Zd" + d) for _, d in cases]
    expected = ["terminal outcome cancelled"] + ["terminal outcome done " + bytes.fromhex(s[3:]).decode() for s in shown]
    for _ in range(2000):
        kind, code, message = some_text(rng), some_text(rng), some_text(rng)
        records.append(("r", b"Zf" + text(kind) + text(code) + text(message)))
        expected.append(f"terminal outcome failed ({kind} {code}): {message}")
    said, _ = answers(args.bin, records, small_stack)
    bad = sum(a != "ok " + e.encode().hex() for a, e in zip(said, expected)) + abs(len(said) - len(expected))
    print(f"outcomes in Telos text: {len(records)}, wrong: {bad}")
    return bad


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--bin", default=BLOOD / "out/journal-codec")
    target = Path(os.environ.get("CARGO_TARGET_DIR", Path(__file__).resolve().parent / "reference/journal-ref/target"))
    ap.add_argument("--reference", default=target / "release/codec")
    ap.add_argument("--values", type=int, default=20000)
    ap.add_argument("--mutants", type=int, default=250000)
    ap.add_argument("--runs", type=int, default=2000, help="real journals")
    ap.add_argument("--deep", type=int, default=200000, help="the depth of the deepest values")
    ap.add_argument("--seed", type=int, default=20261223)
    args = ap.parse_args()
    rng = random.Random(args.seed)
    tally, differences, bad = Counter(), Counter(), 0

    listed = subprocess.run([args.reference, "journals", str(args.seed), str(args.runs)], capture_output=True, check=True).stdout
    real = [("r", bytes.fromhex(line[2:])) for line in listed.decode().splitlines()]
    made = [("v", value(rng, rng.randint(0, 5))) for _ in range(args.values)] + [("r", record(rng)) for _ in range(args.values)]
    ids = [("i", id_text(rng).encode()) for _ in range(args.values)]
    far = [("v", deep(rng, args.deep if i < 4 else rng.randint(1000, 20000))) for i in range(12)]
    far += [("r", b"A" + op(rng) + far[0][1]), ("r", b"Zd" + far[1][1])]
    far += [("v", d[: rng.randrange(len(d))]) for _, d in far[:4]]
    bad += compare(args, real + made + ids, True, tally, differences)
    bad += compare(args, far[:14], True, tally, differences)
    bad += compare(args, far[14:], False, tally, differences)
    print(f"canonical: {len(real)} records of {args.runs} real journals, {len(made)} generated values and records, {len(ids)} IDs, {len(far)} deep values (up to {args.deep} levels)")

    bad += outcomes(args, rng)

    seeds = {"r": [d for _, d in real] + [d for k, d in made if k == "r"], "v": [d for k, d in made if k == "v"]}
    left, accepted = args.mutants, Counter(tally)
    while left > 0:
        cases = []
        for _ in range(min(left, 50000)):
            kind = rng.choice("vvrrrri")
            cases.append((kind, mutate_text(rng, id_text(rng)).encode() if kind == "i" else mutate(rng, rng.choice(seeds[kind]), rng.choice(seeds[kind]))))
        bad += compare(args, cases, False, tally, differences)
        left -= len(cases)
    print(f"mutants: {args.mutants}")
    for name, n in sorted((tally - accepted).items(), key=lambda x: -x[1]):
        print(f"  {n:7} {name}")
    print("intended differences:")
    for name, n in differences.most_common():
        print(f"  {n:7} {name}")
    print(f"not explained: {bad}")
    return 1 if bad else 0


sys.exit(main())
