#!/usr/bin/env -S python3 -I
"""The journal's file store on damaged files, under killed workers, and its lock.

    blood build telos.journal_store.main -o out/journal-store
    python3 -I tools/test_journal_file.py [--random N] [--kills N] [--seed S] [--dir DIR] [scan | kill]...

`scan` opens damaged journals and expects what the model below says, which is written from the documents, not
from the code. `kill` has workers take turns on one file and kills each at a random moment, then races two for
the lock. After every kill the file is read without the store: what was acknowledged has to be there.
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
HEAD = re.compile(rb"TJ1 (0|[1-9a-f][0-9a-f]{0,15}) ([0-9a-f]{64})\n")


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


def model(data):
    """(verdict line without the path, bytes afterwards)."""
    records, at = [], 0
    while (got := whole_frame(data, at)) is not None:
        records.append(got[0])
        at = got[1]
    if at < len(data) and not append_could_leave(data, at):
        return damaged(at), data
    return opened(records, len(data) - at), data[:at]


def opened(records, cut):
    return " ".join([f"open {cut or '-'} {len(records)}"] + ["x" + r.hex() for r in records])


def damaged(at):
    return f"error Corrupt journal PATH is damaged at byte {at}, before its final record"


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
    count, bad = Counter(), 0
    batch = []

    def flush():
        nonlocal bad
        data = [d for _, d in batch]
        for (kind, d), got in zip(batch, verdicts(args.bin, work / "scan", data)):
            want = model(d)
            count[kind] += 1
            if got != want or kind == KEEPS_ALL and got[1] != d:
                bad += 1
                if bad <= args.show:
                    print(f"{kind}: {d!r:.600}\n  got  {got[0]:.200}\n  want {want[0]:.200}")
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
    print(f"{sum(count.values())} journals, {bad} wrong")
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


def kills(args, folder, rng):
    """Workers take turns on one file; each is killed at a random moment, most often in the middle of an append."""
    expected, sure = [], 0  # what was sent, and how much of it was acknowledged or reported
    stats = Counter()
    for turn in range(args.kills):
        if len(expected) > 60 or file_size(folder / "run") > 5_000_000 and rng.random() < 0.4:  # keep opening fast
            (folder / "run").unlink()
            expected, sure = [], 0
        w = Worker(args.bin, folder)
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
        stats["killed"] += 1
        lines = out.split(b"\n")[:-1]
        if lines:
            word, cut, n, *shown = lines[0].decode().split(" ")
            got = [bytes.fromhex(s[1:]) for s in shown]
            if word != "open" or len(got) != int(n) or not sure <= len(got) <= len(expected) or got != expected[: len(got)]:
                sys.exit(f"turn {turn}: opened {lines[0]:.200}, expected {sure} to {len(expected)} records")
            stats["found a torn append"] += cut != "-"
            stats["found an unacknowledged record"] += len(got) > sure
            expected, sure = got, len(got)
            for i, line in enumerate(lines[1:]):
                if line != b"ack %d" % (sure + i):
                    sys.exit(f"turn {turn}: answered {line:.200}")
            expected += records
            sure += len(lines) - 1
            stats["acknowledged"] += len(lines) - 1
        # What is on the file, read without the store.
        data = (folder / "run").read_bytes() if (folder / "run").exists() else b""
        at, found = 0, []
        while (f := whole_frame(data, at)) is not None:
            found.append(f[0])
            at = f[1]
        if not sure <= len(found) <= len(expected) or found != expected[: len(found)] or at < len(data) and not append_could_leave(data, at):
            sys.exit(f"turn {turn}: left {len(found)} records, {sure} acknowledged, {len(data) - at} bytes after them")
    return stats


def locks(args, folder):
    stats = Counter()
    busy = b"error Busy journal lock is held by another worker\n"
    lock = lambda: Worker(args.bin, folder, "lock")
    for _ in range(args.races):
        holder = lock()
        assert holder.line().startswith(b"open"), "the lock is not free"
        late = lock()
        assert late.line() == busy, "a second worker did not find the lock"
        late.kill()
        holder.kill()
        after = lock()
        assert after.line().startswith(b"open"), "a killed worker's lock outlived it"
        after.p.stdin.close()
        after.p.wait()
        stats["held, then free once its worker is killed"] += 1
        # Both at once, on a file neither has made yet.
        (folder / "lock").unlink()
        pair = [lock(), lock()]
        said = sorted(w.line() for w in pair)
        assert said == [busy, b"open - 0\n"], said
        for w in pair:
            w.kill()
        stats["raced for, one wins"] += 1
    return stats


def written(args, folder, rng):
    """The file is the frames of its records, and opens with them."""
    records = [rng.randbytes(rng.choice([0, 1, 15, 16, 255, 256, 4095, 70_000])) for _ in range(200)]
    run = lambda text: subprocess.run([args.bin, "append", "whole"], cwd=folder, input=text, text=True, check=True, capture_output=True).stdout
    run("".join(r.hex() + "\n" for r in records))
    assert (folder / "whole").read_bytes() == b"".join(map(frame, records))
    assert run("") == opened(records, 0) + "\n"


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--bin", type=Path, default=HERE / "out/journal-store")
    ap.add_argument("modes", nargs="*", choices=["scan", "kill", []], help="both by default")
    ap.add_argument("--journals", nargs="*", default=[], help="real journals to damage as well")
    ap.add_argument("--random", type=int, default=10_000)
    ap.add_argument("--kills", type=int, default=200)
    ap.add_argument("--races", type=int, default=25)
    ap.add_argument("--seed", type=int, default=20261223)
    ap.add_argument("--dir", help="where to put the journals: a disk or a tmpfs")
    ap.add_argument("--show", type=int, default=5)
    args = ap.parse_args()
    args.bin = args.bin.resolve()
    modes = args.modes or ["scan", "kill"]
    if "scan" in modes and scan(args):
        sys.exit(1)
    if "kill" in modes:
        rng = random.Random(args.seed)
        with tempfile.TemporaryDirectory(dir=args.dir) as tmp:
            folder = Path(tmp)
            written(args, folder, rng)
            for stats in kills(args, folder, rng), locks(args, folder):
                for what, n in sorted(stats.items()):
                    print(f"{n:7} {what}")


if __name__ == "__main__":
    main()
