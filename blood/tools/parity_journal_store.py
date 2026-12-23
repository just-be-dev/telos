#!/usr/bin/env -S python3 -I
"""The Blood file store against Rust's: damaged journals, killed workers and the lock.

  (cd tools/reference/journal-ref && cargo build --release --bin store)
  blood build telos.journal_store.main -o out/journal-store
  tools/parity_journal_store.py --reference STORE scan [--random N] [--seed S] [JOURNAL...]
  tools/parity_journal_store.py --reference STORE kill [--kills N] [--seed S] [--dir DIR]

`scan` gives both stores the same damaged journals and predicts both verdicts with the two models below, which
are written from the documents, not translated from either side. So a difference counts as intended only when the
models say which rule of differences/journal-store.md makes it. `kill` has workers of both kinds append to one file and
kills them, then races them for the lock.
"""
import argparse
import hashlib
import os
import random
import re
import select
import signal
import subprocess
import sys
import tempfile
import time
from collections import Counter
from pathlib import Path

HERE = Path(__file__).resolve().parent.parent
SECTOR = 512
HEAD = re.compile(rb"TJ1 ([0-9a-fA-F]{1,16}) ([0-9a-f]{64})\n")


def frame(record):
    return b"TJ1 %x %s\n%s\n" % (len(record), hashlib.sha256(record).hexdigest().encode(), record)


def whole_frame(data, at):
    """The record of the whole frame at `at`, and where it ends."""
    m = HEAD.match(data, at)
    if m is None:
        return None
    end = m.end() + int(m[1], 16)
    record = data[m.end() : end]
    if data[end : end + 1] != b"\n" or hashlib.sha256(record).hexdigest().encode() != m[2]:
        return None
    return record, end + 1


def could_start_header(text):
    """Whether some well-formed header begins with `text`: complete it, then match the whole."""
    for fill in (b"TJ1 1 " + b"0" * 64 + b"\n")[len(text) :], b"1 " + b"0" * 64 + b"\n", b" " + b"0" * 64 + b"\n", b"0" * (75 - len(text)) + b"\n":
        whole = text + fill
        if re.fullmatch(rb"TJ1 (0|[1-9a-f][0-9a-f]{0,15}) [0-9a-f]{64}\n", whole):
            return True
    m = re.fullmatch(rb"TJ1 (?:0|[1-9a-f][0-9a-f]{0,15}) ([0-9a-f]{0,64})", text)
    return m is not None


def append_could_leave(data, at):
    """Whether an interrupted append of one frame at `at` can leave data[at:]: every sector of the frame landed
    or reads as zeros (one may be torn inside), and neither its checksum nor whole frames up to the end prove that
    a record was committed there."""
    tail = data[at:]
    for m in re.finditer(rb"TJ1 ", tail[1:]):
        after = m.start() + 1
        while got := whole_frame(tail, after):
            after = got[1]
            if after == len(tail):
                return False
    m = re.match(rb"TJ1 (0|[1-9a-f][0-9a-f]{0,15}) ([0-9a-f]{64})\n", tail)
    if m:
        body, claimed = tail[m.end() :], int(m[1], 16)
        if len(body) > claimed + 1 or (len(body) == claimed + 1 and body[-1:] not in (b"\n", b"\0")):
            return False
        running = hashlib.sha256()
        for i, line in enumerate(body.split(b"\n")[:-1]):
            running.update((b"\n" if i else b"") + line)
            if running.hexdigest().encode() == m[2]:
                return False
        return True
    # The header is cut short by the end of the file or by sectors that never landed.
    for n in range(min(len(tail), 90), -1, -1):
        if could_start_header(tail[:n]):
            edge = min(((at + n) // SECTOR + 1) * SECTOR - at, len(tail))
            return not any(tail[n:edge])
    return False


def blood_model(data):
    """(verdict line without the path, bytes afterwards)."""
    records, at = [], 0
    while (got := whole_frame(data, at)) is not None:
        records.append(got[0])
        at = got[1]
    if at < len(data) and not append_could_leave(data, at):
        return damaged(at), data
    return opened(records, len(data) - at), data[:at]


def rust_model(data):
    records, at = [], 0
    while at < len(data):
        rest = data[at:]
        nl = rest.find(b"\n", 0, 96)
        if nl < 0:
            if len(rest) < 96:
                break
            return damaged(at), data
        m = re.fullmatch(rb"TJ1 ([^ ]*) (.*)", rest[:nl], re.S)
        if m is None or not re.fullmatch(rb"\+?[0-9a-fA-F]+", m[1]) or int(m[1], 16) >= 1 << 64 or not utf8(m[2]):
            return damaged(at), data
        size = int(m[1], 16)
        total = nl + 1 + size + 1
        if total >= 1 << 64:
            return "panic", data
        if len(rest) < total:
            break
        record = rest[nl + 1 : total - 1]
        if rest[total - 1 : total] != b"\n" or hashlib.sha256(record).hexdigest().encode() != m[2]:
            if len(rest) == total:
                break
            return damaged(at), data
        records.append(record)
        at += total
    return opened(records, len(data) - at), data[:at]


def utf8(text):
    try:
        text.decode()
        return True
    except UnicodeDecodeError:
        return False


def opened(records, cut):
    return " ".join([f"open {cut or '-'} {len(records)}"] + ["x" + r.hex() for r in records])


def damaged(at):
    return f"error Corrupt journal PATH is damaged at byte {at}, before its final record"


def why_different(data, rust, blood):
    """The entry of differences/journal-store.md that explains two different predictions."""
    if rust == "panic":
        return "a length near 2^64 overflows"
    if rust.startswith("open") and blood.startswith("error"):
        if any(re.match(rb"TJ1 (\+|0*[0-9a-fA-F]{17})", data[m.start() :]) for m in re.finditer(rb"TJ1 ", data)) and rust.startswith("open -"):
            return "a length with a sign or 17 digits"
        return "damage taken for an interrupted append"
    if rust.startswith("error") and blood.startswith("open"):
        return "an interrupted append taken for damage"
    return None


def verdicts(binary, folder, cases):
    folder.mkdir(exist_ok=True)
    for i, data in enumerate(cases):
        (folder / str(i)).write_bytes(data)
    (folder / "list").write_text("".join(f"{i}\n" for i in range(len(cases))))
    run = subprocess.run([binary, "scan", "list"], cwd=folder, capture_output=True, text=True, timeout=600)
    lines = run.stdout.splitlines()
    if run.returncode or len(lines) != len(cases):
        sys.exit(f"{binary}: status {run.returncode}, {len(lines)} of {len(cases)} answers\n{run.stderr[:500]}")
    return [(line.replace(f"journal {i} ", "journal PATH "), (folder / str(i)).read_bytes()) for i, line in enumerate(lines)]


def damage(rng, data):
    data = bytearray(data)
    for _ in range(rng.choice([1, 1, 1, 2, 3])):
        kind = rng.randrange(10)
        at = rng.randrange(len(data) + 1)
        n = rng.choice([1, 2, 8, 70, 200, 512])
        if kind == 0:
            del data[at:]
        elif kind == 1:
            data[at : at + n] = bytes(len(data[at : at + n]))
        elif kind == 2:
            data[at : at + n] = rng.randbytes(len(data[at : at + n]))
        elif kind == 3:
            del data[at : at + n]
        elif kind == 4:
            data[at:at] = rng.randbytes(n)
        elif kind == 5:
            data += rng.randbytes(n)
        elif kind == 6:  # a sector lost
            s = at // SECTOR * SECTOR
            data[s : s + SECTOR] = bytes(len(data[s : s + SECTOR]))
        elif kind == 7 and data:
            data[min(at, len(data) - 1)] ^= 1 << rng.randrange(8)
        elif kind == 8:  # a header field written again with other digits
            heads = [m for m in HEAD.finditer(data)]
            if heads:
                m = rng.choice(heads)
                field = rng.choice([1, 1, 2])
                a, b = m.span(field)
                data[a:b] = bytes(rng.choices(b"0123456789abcdefA", k=b - a if field == 2 else rng.choice([b - a, 1, 3, 16])))
        elif kind == 9:  # an append interrupted: some of its sectors landed
            size = len(data)
            new = data + frame(rng.randbytes(rng.choice([0, 5, 600, 3000])))
            for s in range(size // SECTOR, len(new) // SECTOR + 1):
                if rng.random() < 0.5:
                    a, b = max(size, s * SECTOR), min(len(new), (s + 1) * SECTOR)
                    new[a:b] = bytes(b - a)
            data = new[: rng.choice([len(new), rng.randrange(size, len(new) + 1)])]
    return bytes(data)


def damage_before_the_last(rng, data):
    """One damage of up to 1500 bytes that leaves the last frame whole: a cut would lose committed records."""
    last, at = 0, 0
    while (got := whole_frame(data, at)) is not None:
        last, at = at, got[1]
    a = rng.randrange(last)
    b = min(last, a + rng.choice([1, 2, 8, 70, 200, 512, 1500]))
    new = rng.choice([bytes(b - a), rng.randbytes(b - a), b"", bytes(rng.choices(b"0123456789abcdef", k=b - a))])
    return data[:a] + new + data[b:]


def cases(args, rng):
    small = b"".join(map(frame, [b"abc", b"", b"line\nline"]))
    embedded = frame(b"first") + frame(b"a journal in a record: " + small + b" and more") + frame(b"last")
    long = b"".join(map(frame, [b"one", b"x\n" * 700, rng.randbytes(1300)]))
    real = [Path(p).read_bytes() for p in args.journals]
    for journal in [small, embedded, long, *real]:
        yield "whole", journal
        for n in range(len(journal)):
            yield "cut at every byte", journal[:n]
        for n in [*range(1, 130), 511, 512, 513, 4096, 9000]:
            yield "a tail of zeros", journal + bytes(n)
    yield "nothing", b""
    for journal in [small, frame(b"hello"), frame(b"\0" * 20) + frame(b"z" * 17)]:
        for at in range(len(journal)):
            for b in range(256):
                if b != journal[at]:
                    yield "every change of one byte", journal[:at] + bytes([b]) + journal[at + 1 :]
    for size in b"ffffffffffffffff", b"fffffffffffffffe", b"ffffffffffffffb8", b"ffffffffffffffb0", b"7fffffffffffffff", b"+3", b"03", b"00000000000000003", b"":
        for body in b"abc\n", b"abc", b"", b"abc\n" + small:
            yield "lengths by hand", small + b"TJ1 %s %s\n%s" % (size, hashlib.sha256(b"abc").hexdigest().encode(), body)
    for journal in [small, embedded, long, *real]:
        for _ in range(200):
            yield "a random tail", journal + rng.randbytes(rng.choice([1, 5, 95, 96, 300, 1000]))
    for _ in range(args.random // 3):
        yield KEEPS_ALL, damage_before_the_last(rng, rng.choice([small, embedded, long, *real]))
    for _ in range(args.random):
        yield "random damage", damage(rng, rng.choice([small, embedded, long, *real]))


KEEPS_ALL = "one damage before the last record"


def scan(args):
    rng = random.Random(args.seed)
    count, reasons, bad = Counter(), Counter(), 0
    batch = []

    def flush():
        nonlocal bad
        data = [d for _, d in batch]
        rust, blood = (verdicts(b, work / n, data) for b, n in [(args.reference, "rust"), (args.bin, "blood")])
        for (kind, d), r, b in zip(batch, rust, blood):
            want_r, want_b = rust_model(d), blood_model(d)
            count[kind] += 1
            wrong = [side for side, got, want in [("Rust", r, want_r), ("Blood", b, want_b)] if got != want]
            if not wrong and r != b:
                reason = why_different(d, r[0], b[0])
                if reason is None:
                    wrong = ["unlisted"]
                reasons[reason, kind] += 1
            if kind == KEEPS_ALL and b[1] != d:
                wrong.append("cut committed records")
            if wrong:
                bad += 1
                if bad <= args.show:
                    print(f"{wrong} on {kind}: {d!r:.600}\n  rust  {r[0]:.200}\n   want {want_r[0]:.200}\n  blood {b[0]:.200}\n   want {want_b[0]:.200}")
        batch.clear()

    with tempfile.TemporaryDirectory(dir=args.dir) as tmp:
        work = Path(tmp)
        for case in cases(args, rng):
            batch.append(case)
            if len(batch) == 4000:
                flush()
        flush()
    for kind, n in count.items():
        print(f"{n:7} {kind}")
    for (reason, kind), n in sorted(reasons.items()):
        print(f"{n:7} differ as listed: {reason} ({kind})")
    print(f"{sum(count.values())} journals, {bad} unexplained")
    return bad


class Worker:
    def __init__(self, binary, folder, name="run"):
        self.p = subprocess.Popen([binary, "append", name], cwd=folder, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL)

    def line(self, timeout=20):
        out = b""
        while not out.endswith(b"\n"):
            if not select.select([self.p.stdout], [], [], timeout)[0]:
                sys.exit("a worker is silent")
            c = os.read(self.p.stdout.fileno(), 1 << 20)
            if not c:
                break
            out += c
        return out

    def kill(self):
        self.p.send_signal(signal.SIGKILL)
        rest = self.p.stdout.read()
        self.p.wait()
        self.p.stdin.close()
        self.p.stdout.close()
        return rest


def file_size(path):
    try:
        return path.stat().st_size
    except FileNotFoundError:
        return 0


def kills(args, folder, sides, rng):
    """Workers take turns on one file; each is killed at a random moment, most often in the middle of an append."""
    expected, sure = [], 0  # what was sent, and how much of it was acknowledged or reported
    stats = Counter()
    for turn in range(args.kills):
        kind = rng.choice(list(sides))
        if len(expected) > 60 or file_size(folder / "run") > 5_000_000 and rng.random() < 0.4:  # keep opening fast
            (folder / "run").unlink()
            expected, sure = [], 0
        w = Worker(sides[kind], folder)
        big = rng.random() < 0.3  # Linux stops a killed process inside a write, but only every 2 MB or so
        size = 12_000_000 if big else rng.choice([10, 3000, 200_000])
        records = [b"%d.%d\n" % (turn, i) + rng.randbytes(rng.randrange(size // 2 if big else 0, size)) for i in range(2 if big else 8)]
        os.set_blocking(w.p.stdin.fileno(), False)
        todo = memoryview(b"".join(r.hex().encode() + b"\n" for r in records))
        # At any moment, or as soon as the file has grown this often: inside a write or its sync.
        end = time.monotonic() + rng.choice([0.002, 0.01, 0.03, 0.1]) * rng.random() * 2 + (0.03 if size > 100_000 else 0)
        grown = rng.randrange(1, 5 if big else 10) if big or rng.random() < 0.5 else 0
        if grown:
            end += 0.5
        length = file_size(folder / "run")
        out = bytearray()
        while (left := end - time.monotonic()) > 0:
            if grown and (now := file_size(folder / "run")) > length:
                length, grown = now, grown - 1
                if not grown:
                    break
            readable, writable, _ = select.select([w.p.stdout], [w.p.stdin] if todo else [], [], 0 if grown else left)
            if readable:
                out += os.read(w.p.stdout.fileno(), 1 << 20)
            if writable:
                try:
                    todo = todo[os.write(w.p.stdin.fileno(), todo) :]
                except BlockingIOError:
                    pass
        out = bytes(out + w.kill())
        stats[f"{kind} killed"] += 1
        lines = out.split(b"\n")[:-1]
        if lines:
            word, cut, n, *shown = lines[0].decode().split(" ")
            got = [bytes.fromhex(s[1:]) for s in shown]
            if word != "open" or len(got) != int(n) or not sure <= len(got) <= len(expected) or got != expected[: len(got)]:
                sys.exit(f"turn {turn}: {kind} opened {lines[0]:.200}, expected {sure} to {len(expected)} records")
            stats[f"{kind} found a torn append"] += cut != "-"
            stats[f"{kind} found an unacknowledged record"] += len(got) > sure
            expected, sure = got, len(got)
            for i, line in enumerate(lines[1:]):
                if line != b"ack %d" % (sure + i):
                    sys.exit(f"turn {turn}: {kind} answered {line:.200}")
            expected += records
            sure += len(lines) - 1
            stats["acknowledged"] += len(lines) - 1
        # What is on the file, read without either store.
        data = (folder / "run").read_bytes() if (folder / "run").exists() else b""
        at, found = 0, []
        while (f := whole_frame(data, at)) is not None:
            found.append(f[0])
            at = f[1]
        if not sure <= len(found) <= len(expected) or found != expected[: len(found)] or at < len(data) and not append_could_leave(data, at):
            sys.exit(f"turn {turn}: {kind} left {len(found)} records, {sure} acknowledged, {len(data) - at} bytes after them")
    return stats


def locks(args, folder, sides):
    stats = Counter()
    busy = b"error Busy journal lock is held by another worker\n"
    for a in sides:
        for b in sides:
            for _ in range(args.races):
                holder = Worker(sides[a], folder, "lock")
                assert holder.line().startswith(b"open"), "the lock is not free"
                late = Worker(sides[b], folder, "lock")
                assert late.line() == busy, f"{b} did not find {a}'s lock"
                late.kill()
                holder.kill()
                after = Worker(sides[b], folder, "lock")
                assert after.line().startswith(b"open"), f"{a}'s lock outlived it"
                after.p.stdin.close()
                after.p.wait()
                stats[f"{a} holds, {b} is refused, then opens"] += 1
                # Both at once, on a file neither has made yet.
                (folder / "lock").unlink()
                pair = [Worker(sides[s], folder, "lock") for s in (a, b)]
                said = sorted(w.line() for w in pair)
                assert said == [busy, b"open - 0\n"], f"{a} against {b}: {said}"
                for w in pair:
                    w.kill()
                stats[f"{a} races {b}, one wins"] += 1
    return stats


def same_bytes(folder, sides, rng):
    """Both write the same journal, and each opens the other's."""
    records = [rng.randbytes(rng.choice([0, 1, 15, 16, 255, 256, 4095, 70_000])) for _ in range(200)]
    text = "".join(r.hex() + "\n" for r in records)
    for name, binary in sides.items():
        subprocess.run([binary, "append", name], cwd=folder, input=text, text=True, check=True, stdout=subprocess.DEVNULL)
    assert (folder / "Rust").read_bytes() == (folder / "Blood").read_bytes() == b"".join(map(frame, records))
    for reader, written in [("Rust", "Blood"), ("Blood", "Rust")]:
        run = subprocess.run([sides[reader], "append", written], cwd=folder, input="", text=True, check=True, capture_output=True)
        assert run.stdout == opened(records, 0) + "\n"
    print(f"{len(records)} records: the same bytes from both, each read by the other")


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--bin", type=Path, default=HERE / "out/journal-store")
    ap.add_argument("--reference", type=Path, default=HERE / "tools/reference/journal-ref/target/release/store")
    ap.add_argument("mode", choices=["scan", "kill"])
    ap.add_argument("journals", nargs="*", help="real journals to damage as well")
    ap.add_argument("--random", type=int, default=40_000)
    ap.add_argument("--kills", type=int, default=600)
    ap.add_argument("--races", type=int, default=25)
    ap.add_argument("--seed", type=int, default=20261223)
    ap.add_argument("--dir", help="where to put the journals: a disk or a tmpfs")
    ap.add_argument("--show", type=int, default=5)
    args = ap.parse_args()
    args.bin, args.reference = args.bin.resolve(), args.reference.resolve()
    if args.mode == "scan":
        sys.exit(1 if scan(args) else 0)
    sides = {"Rust": args.reference, "Blood": args.bin}
    rng = random.Random(args.seed)
    with tempfile.TemporaryDirectory(dir=args.dir) as tmp:
        folder = Path(tmp)
        same_bytes(folder, sides, rng)
        for stats in kills(args, folder, sides, rng), locks(args, folder, sides):
            for what, n in sorted(stats.items()):
                print(f"{n:7} {what}")


if __name__ == "__main__":
    main()
