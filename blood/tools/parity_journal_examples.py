#!/usr/bin/env -S python3 -I
"""Play the same scripts against the example workers in Blood and in Rust.

    cargo build --release -p telos-journal --examples        (from the repository root)
    blood build telos.recover.main -o out/telos-recover
    blood build telos.release.main -o out/telos-release
    python3 -I tools/parity_journal_examples.py [--random N] [--seed S] [--reference DIR] [-k TEXT] [-v]

A script is a list of invocations and of things that happen between them: a file torn, damaged, lost or
held by another worker. It is played in six folders: by Rust alone, by Blood alone, by the two in turn
(starting with either) and twice by a random mix of them. After every step all six must agree on
standard output, standard error, the exit status and the bytes of every file. The review deadline is
the one thing taken from the clock: it is checked, then set to the same second in every folder, which is
also how a script lets it pass.

A difference is allowed only where a script says so and names its rule, one of those in
differences/journal-examples.md; the texts of both sides are then checked as well.
"""
import argparse, fcntl, hashlib, os, random, re, subprocess, sys, tempfile, time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
FRAME = re.compile(rb"TJ1 ([0-9a-f]+) ([0-9a-f]{64})\n")
LATER, PAST = 4000000000, 1


def framed(record):
    return b"TJ1 %x %s\n%s\n" % (len(record), hashlib.sha256(record).hexdigest().encode(), record)


def records(data):
    """The records of the whole frames at the start of `data`."""
    out, at = [], 0
    while (m := FRAME.match(data, at)) and data[(end := m.end() + int(m[1], 16)) : end + 1] == b"\n":
        out.append(data[m.end() : end])
        at = end + 1
    return out


def text(t):
    """`t` as the journal's codec writes it."""
    return b"%d;%s" % (len(t), t)


# --- steps ----------------------------------------------------------------------------------------------


class Run:
    """One invocation. `$scan`, `$review` and `$timer` in `args` are the keys of the release run's
    requests. `held` is a file another worker has locked meanwhile. `known(rust, blood)` says what the
    two sides print where they differ on purpose; when `parting`, their files differ after it too. `only`
    names the side that takes the step in every folder."""

    def __init__(self, *args, held=None, known=None, parting=False, env=None, only=None):
        self.args, self.held, self.known, self.parting, self.env, self.only = args, held, known, parting, env, only

    def __repr__(self):
        return " ".join(map(repr, self.args)) + (f" while {self.held} is held" if self.held else "")


class Do:
    """Something that happens to the files between two invocations."""

    def __init__(self, what, act):
        self.what, self.act = what, act

    def __repr__(self):
        return self.what


def edit(name, what, change):
    """Rewrite the file `name`; `change` takes its bytes (none if it is missing) and gives the new ones."""

    def act(d):
        p = d / name
        new = change(p.read_bytes() if p.exists() else None)
        if new is None:
            p.unlink(missing_ok=True)
        else:
            p.parent.mkdir(exist_ok=True)
            p.write_bytes(new)

    return Do(f"{what} {name}", act)


def due(second):
    """Set the review's deadline."""
    return edit("timer", f"at {second} is due:", lambda old: framed(records(old)[0].split(b" ")[0] + b" %d" % second) if old and records(old) else old)


def lose(name):
    return edit(name, "lost:", lambda _: None)


def keep(name, n):
    """Only the first `n` records were committed."""
    return edit(name, f"{n} records of", lambda old: b"".join(map(framed, records(old)[:n])) if old is not None else old)


def tear(name, share):
    """The last append was interrupted after this share of its bytes."""

    def change(old):
        if not old or not records(old):
            return old
        *whole, last = map(framed, records(old))
        return b"".join(whole) + last[: min(int(len(last) * share), len(last) - 1)]

    return edit(name, f"torn at {share:.3f}:", change)


def damage(name):
    """A bit of the first record is wrong."""
    return edit(name, "damaged:", lambda old: old[:90] + bytes([old[90] ^ 1]) + old[91:] if old and len(records(old)) > 1 else old)


# --- playing --------------------------------------------------------------------------------------------


class Lane:
    """A folder and who works in it."""

    def __init__(self, name, sides, base):
        self.name, self.sides, self.cwd, self.turn = name, sides, base / name, 0
        self.cwd.mkdir()

    def side(self, step):
        side = step.only or self.sides[self.turn % len(self.sides)]
        self.turn += 1
        return side


def files(cwd):
    return {str(p.relative_to(cwd)): p.read_bytes() for p in sorted(cwd.rglob("*")) if p.is_file()}


def play(name, command, steps, binaries, base, rng, verbose):
    lanes = [Lane("rust", "R", base), Lane("blood", "B", base), Lane("rust-first", "RB", base), Lane("blood-first", "BR", base)]
    lanes += [Lane(f"mixed-{i}", [rng.choice("RB") for _ in steps], base) for i in range(2)]
    known, count = {}, 0
    for number, step in enumerate(steps):
        where = f"{name}, step {number + 1} ({step})"
        if isinstance(step, Do):
            for lane in lanes:
                (lane.cwd / "d").mkdir(exist_ok=True)
                step.act(lane.cwd / "d")
            continue
        seen = {}
        for lane in lanes:
            side = lane.side(step)
            args = [known.get(a, a) for a in step.args]
            env = {k: v for k, v in os.environ.items() if k != "TELOS_BUILD_ID"} | (step.env or {})
            lock = None
            if step.held:
                lock = open(lane.cwd / "d" / step.held, "ab")
                fcntl.flock(lock, fcntl.LOCK_EX)
            before = int(time.time())
            p = subprocess.run([binaries[side][command], *args], cwd=lane.cwd, env=env, capture_output=True, timeout=30)
            after = int(time.time())
            if lock:
                lock.close()
            count += 1
            out = p.stdout
            # A deadline just taken from the clock: check it, then make it the same everywhere.
            timer = lane.cwd / (args[0] if args else "d") / "timer"
            armed = re.search(rb"review deadline (\d+) ", out)
            if armed and before - 1000 < int(armed[1]) < after + 1000:
                assert before + 300 <= int(armed[1]) <= after + 300, f"{where}, {lane.name}: deadline {armed[1]}"
                (record,) = records(timer.read_bytes())
                assert record.endswith(b" " + armed[1]), f"{where}, {lane.name}: {record}"
                timer.write_bytes(framed(record.split(b" ")[0] + b" %d" % LATER))
                out = out.replace(armed[1], b"%d" % LATER)
            for key, line in (("$scan", rb"pass/fail (\S+)"), ("$review", rb"approve/deny (\S+)")):
                if (m := re.search(line, out)) and key not in known:
                    known[key] = m[1].decode()
            for key, kept in (("$timer", "timer"), ("$publish", "registry")):
                if key not in known and (lane.cwd / "d" / kept).exists() and (got := records((lane.cwd / "d" / kept).read_bytes())):
                    known[key] = got[0].split(b" ")[0].decode()
            if "$scan" in known and "$review" in known:
                known["$swapped"] = known["$review"].split("@")[0] + "@" + known["$scan"].split("@")[1]
            result = (p.returncode, out.decode(), p.stderr.decode())
            seen.setdefault(side, []).append((lane.name, result, files(lane.cwd)))
        if verbose:
            _, (status, out, err), _ = next(iter(seen.values()))[0]
            print(f"--- {where}: {status}\n{out}{err}", end="")
        everyone = [x for side in seen.values() for x in side]
        for lane, result, left in [] if step.parting else everyone[1:]:
            assert left == everyone[0][2], f"{where}: the files of {lane} are not those of {everyone[0][0]}: " + ", ".join(k for k in left.keys() | everyone[0][2].keys() if left.get(k) != everyone[0][2].get(k))
        for side in seen.values():
            for lane, result, _ in side[1:]:
                assert result == side[0][1], f"{where}: {lane} says\n{result}\nand {side[0][0]}\n{side[0][1]}"
        if len(seen) == 2:
            rust, blood = seen["R"][0][1], seen["B"][0][1]
            if step.known:
                assert rust != blood, f"{where}: no difference, though one is expected"
                assert step.known(rust, blood), f"{where}: another difference than the one expected\nRust  {rust}\nBlood {blood}"
            else:
                assert rust == blood, f"{where}:\nRust  {rust}\nBlood {blood}"
        status, out, err = everyone[0][1]
        ENDINGS.add((command, status, re.sub(r"[0-9a-f]{64}|\d+", "#", (out + err).splitlines()[-1])))
    return count


# How invocations ended: a measure of what the scripts reach.
ENDINGS = set()

# --- the scripts ----------------------------------------------------------------------------------------


def text_of(rust, blood):
    """A known difference in the text of an error alone."""
    return lambda r, b: r[0] == b[0] == 1 and r[1] == b[1] and re.fullmatch(rust, r[2].strip()) and re.fullmatch(blood, b[2].strip())


def recover_scripts():
    ada, crash = ("--approve", "ada"), "--crash-in-charge"
    yield "walkthrough", [Run("d"), Run("d", *ada, crash), Run("d"), Run("d")]
    yield "one worker", [Run("d", *ada), Run("d")]
    yield "declined", [Run("d"), Run("d", *ada, "--decline"), Run("d"), Run("d", "--decline")]
    yield "declined, then lost", [Run("d", "--decline", *ada, crash), Run("d"), Run("d")]
    yield "lost, declining too late", [Run("d", crash, *ada), Run("d", "--decline"), Run("d")]
    yield "flags in any order", [Run(crash, "--approve", "bob", "d"), Run(crash, "--decline", "d")]
    for i, name in enumerate(["", " ", "a b", 'q"\\', "é\u200d👩", "--decline", "\n", "x" * 5000]):
        yield f"approver {i}", [Run("d", "--approve", name), Run("d")]
    yield "command lines", [Run(), Run("--decline"), Run("d", "e"), Run("--approve"), Run("d", "--approve"), Run("d", "--what"), Run("--", "d"), Run("-x", "--no"), Run("d", "--approve=ada"), Run("--what", "--approve"), Run("d", "e", "--what")]
    yield "folder names", [Run("d/"), Run("./d", *ada), Run("d/../d//"), Run("deep/er"), Run("deep/er", *ada), Run("-x"), Run("")]
    yield "an empty journal", [edit("order.journal", "empty", lambda _: b""), Run("d")]
    yield "a lost ledger", [Run("d", *ada, crash), lose("provider.ledger"), Run("d"), Run("d")]
    yield "lost twice", [Run("d", *ada, crash), lose("provider.ledger"), Run("d", crash), Run("d", "--decline")]
    yield "a ledger with other charges", [edit("provider.ledger", "used", lambda _: b"order-1/0/22 rcpt\n\norder-1/0/2x y\norder-1/0/2 first one\norder-1/0/2 second\n"), Run("d", *ada), Run("d")]
    yield "a ledger without a last newline", [edit("provider.ledger", "used", lambda _: b"other/0/2 rcpt"), Run("d", *ada), Run("d")]
    for n in range(9):
        yield f"{n} records committed", [Run("d", *ada), keep("order.journal", n), Run("d"), Run("d", *ada), Run("d")]
        yield f"{n} records and a torn one", [Run("d", *ada), keep("order.journal", n), tear("order.journal", 0.7), Run("d", *ada), Run("d")]
    for share in [0, 0.001, 0.02, 0.05, 0.1, 0.3, 0.5, 0.9, 0.999]:
        yield f"torn at {share}", [Run("d"), tear("order.journal", share), Run("d"), tear("order.journal", share), Run("d", *ada, crash), tear("order.journal", share), Run("d"), Run("d")]
    yield "damaged", [Run("d"), damage("order.journal"), Run("d"), Run("d", *ada)]
    yield "held", [Run("d"), Run("d", *ada, held="order.journal"), Run("d", *ada), Run("d", held="order.journal")]
    end = lambda text: edit("order.journal", "ended otherwise:", lambda old: framed(records(old)[0]) + framed(text))
    yield "a cancelled run", [Run("d"), end(CANCELLED), Run("d")]
    yield "a failed run", [Run("d"), end(FAILED), Run("d")]
    yield "another program's journal", [edit("order.journal", "a release in", lambda _: framed(RELEASED)), Run("d", *ada)]
    yield "no journal", [edit("order.journal", "text in", lambda _: b"hello\n"), Run("d")]
    # Known differences.
    twice = lambda r, b: r[0] == 0 and "dispatching again" in r[1] and b[0] == 1 and b[2] == "error: the ledger d/provider.ledger is damaged\n"
    yield "an unreadable ledger", [Run("d", *ada, crash), edit("provider.ledger", "bytes that are no text in", lambda _: b"\xff"), Run("d", known=twice, parting=True)]
    panics = lambda r, b: r[0] == 101 and "ledger is writable" in r[2] and b[0] == 1 and r[1] == b[1] and b[2] == "error: cannot read the ledger d/provider.ledger: Is a directory\n"
    yield "a ledger that cannot be written", [Do("a folder in place of the ledger", lambda d: (d / "provider.ledger").mkdir()), Run("d", *ada, known=panics)]
    file = Do("a file named f", lambda d: (d.parent / "f").write_text(""))
    yield "a folder that cannot be made", [file, Run("f", known=text_of(r"error: File exists \(os error 17\)", r"error: cannot make f: File exists")), Run("f/g", known=text_of(r"error: Not a directory \(os error 20\)", r"error: cannot make f/g: File exists"))]


def release_scripts():
    start, crash = Run("d", "start", "release-42", "web@abc123"), "--crash-after-publish"
    poll, verify = Run("d", "poll"), Run("d", "verify")
    run = lambda *a, **k: Run("d", *a, **k)
    yes, scanned = run("approve", "$review"), run("pass", "$scan")
    end = [poll, verify, run()]
    yield "walkthrough", [start, poll, scanned, run("approve", "$review", crash), poll, verify]
    yield "approved first", [start, yes, poll, scanned, *end]
    yield "lost after publication, scan last", [start, yes, run("pass", "$scan", crash), verify, run(crash), *end]
    for action, key, late in [("deny", "$review", scanned), ("fail", "$scan", yes), ("cancel", "$scan", yes), ("cancel", "$review", scanned), ("cancel", "$timer", scanned)]:
        yield f"{action} {key}", [start, run(action, key), *end, late, run(action, key)]
        yield f"{action} {key} after the other", [start, late, run(action, key), *end]
        yield f"{action} {key} too late", [start, due(PAST), run(action, key), *end]
    yield "expired", [start, poll, due(PAST), poll, *end, yes]
    yield "expired after the scan", [start, scanned, due(PAST), verify, yes, *end]
    yield "approved in time", [start, yes, due(PAST), poll, scanned, *end]
    yield "mismatched replies", [start, run("approve", "$scan"), run("pass", "$review"), run("pass", "$timer"), run("approve", "$timer"), run("fail", "$review"), run("deny", "$scan"), *end]
    wrong = ["", "x", "@", "release-42/0.0/0", "release-42/0.0/0@", "release-42/0.0/0@12", "release-42/0.0@" + "0" * 64, "release-42/0.0/01@" + "0" * 64, "release-42/1/0@" + "0" * 64, "release-42/0.x/0@" + "0" * 64, "a b/0/0@" + "0" * 64, "release-42/0.0/0@" + "0" * 64, "release-42/0.0/0@" + "F" * 64, "other/0.0/0@" + "0" * 64, 'q"\t\u00e9\u007f/0/0@1', "a/0/0/0@1", "release-42/0.4294967296/0@" + "0" * 64, "release-42/0.0/18446744073709551616@" + "0" * 64]
    yield "wrong keys", [start, *(run("pass", k) for k in wrong), poll]
    yield "swapped digests", [start, Run("d", "poll"), run("approve", "$swapped"), poll]
    yield "command lines", [Run(), run(), poll, verify, yes, run("pass"), run("bogus"), run("start"), run("start", "a"), run("start", "a", "b", "c"), run("start", "a b", "x"), run("start", "", "x"), run("start", "x" * 129, "x"), start, start, run("bogus"), run("poll", "x"), run("verify", "x"), run("pass"), run("pass", "x", "y"), run("start"), run("bogus", "$scan"), run(crash, "poll"), run("poll", crash, crash), run(""), run("--poll"), Run(crash), Run("poll"), Run("", "poll")]
    yield "a crash that has no publication to follow", [run("start", "r", "x", crash), run(crash), run("poll", crash), run("verify", crash)]
    for i, artifact in enumerate(["", 'q"\\', "é\u200d👩\n", "x" * 5000]):
        yield f"artifact {i}", [run("start", "a.b_c-1", artifact), scanned, run("approve", "$review", crash), *end]
    for i, folder in enumerate(["d/", "./d", "deep/er", "-x", ""]):
        yield f"folder {i}", [Run(folder, "start", "r", "x"), Run(folder), Run(folder, "verify")]
    ready = [start, scanned]
    lost = [*ready, run("approve", "$review", crash)]
    yield "an unreachable registry", [*lost, lose("registry"), poll, verify, poll]
    yield "a registry that lost the publication", [*lost, keep("registry", 0), run(crash), poll, *end]
    yield "a registry with a torn publication", [*lost, tear("registry", 0.8), poll, *end]
    other = edit("registry", "another publication in", lambda _: framed(b"other"))
    yield "a registry of another release", [*lost, other, poll, verify]
    yield "a registry used before", [*ready, other, yes, poll]
    yield "the publication there before its dispatch", [*lost, Do("the dispatch marker lost", lambda d: keep("release.journal", len(records((d / "release.journal").read_bytes())) - 1).act(d)), poll, poll]
    yield "replies to a publication", [*lost, run("cancel", "release-42/0/0@" + "0" * 64), run("cancel", "$publish"), run("approve", "$publish"), poll]
    yield "a missing timer", [start, lose("timer"), poll, yes, verify]
    yield "an empty timer", [start, keep("timer", 0), poll, yes]
    yield "a torn timer", [start, tear("timer", 0.5), poll]
    yield "a timer of another request", [start, edit("timer", "another key in", lambda _: framed(b"r/0/0@1 5")), poll]
    yield "a timer with two records", [start, edit("timer", "twice", lambda old: old + old), poll]
    yield "a timer written before its dispatch", [start, keep("release.journal", 4), poll, poll]
    yield "a timer set to a long wait", [start, due(2**64 - 1), poll, yes]
    for held in ["release.journal", "timer", "registry"]:
        yield f"{held} held", [*ready, run("approve", "$review", held=held), run("poll", held=held), run("verify", held=held), poll, verify]
    yield "damaged", [start, damage("release.journal"), poll, verify, yes]
    for share in [0, 0.001, 0.05, 0.5, 0.999]:
        yield f"torn at {share}", [start, tear("release.journal", share), poll, tear("release.journal", share), scanned, tear("release.journal", share), run("approve", "$review", crash), tear("release.journal", share), poll, verify]
    for n in range(18):
        yield f"{n} records committed", [*lost, poll, keep("release.journal", n), verify, poll, scanned, yes, verify]
    yield "an order's journal", [start, edit("release.journal", "an order in", lambda _: framed(ORDERED)), poll, verify]
    yield "a finished run that failed", [start, edit("release.journal", "ended otherwise:", lambda old: framed(records(old)[0]) + framed(FAILED)), poll]
    build = {"TELOS_BUILD_ID": "build-7"}
    yield "another build", [run("start", "r", "x", env=build, only="B"), poll, verify, run("poll", env=build, only="B"), poll]
    number = lambda text: edit("timer", "no number in", lambda old: framed(records(old)[0].split(b" ")[0] + b" " + text))
    odd = text_of(r"Error: ParseIntError \{ kind: \w+ \}", 'Error: "missing or invalid timer record"')
    yield "a damaged deadline", [start, *(x for t in [b"", b"soon", b"-1", b"99999999999999999999"] for x in (number(t), run("poll", known=odd)))]
    file = Do("a file named f", lambda d: (d.parent / "f").write_text(""))
    os_error = lambda code, text: text_of(rf"Error: Os \{{ code: {code}, .* \}}", rf'Error: "{text}"')
    yield "a folder that cannot be made", [file, Run("f", "start", "r", "x", known=os_error(17, "cannot make f: File exists")), Run("f", "poll", known=os_error(20, "missing release journal"))]


def random_scripts(rng, n):
    torn = lambda name: rng.choice([tear(name, rng.random()), keep(name, rng.randrange(18)), lose(name)] if name != "timer" else [tear(name, rng.random()), keep(name, rng.randrange(2)), lose(name)])
    for i in range(n):
        steps = []
        if i % 3 == 0:
            for _ in range(rng.randrange(3, 9)):
                if rng.random() < 0.25:
                    steps.append(rng.choice([torn("order.journal"), tear("order.journal", rng.random()), lose("provider.ledger")]))
                flags = [f for f, p in ((("--approve", rng.choice("ab")), 0.6), (("--crash-in-charge",), 0.5), (("--decline",), 0.3)) if rng.random() < p]
                rng.shuffle(flags)
                steps.append(Run("d", *(a for f in flags for a in f), held="order.journal" if steps and isinstance(steps[-1], Run) and rng.random() < 0.05 else None))
            yield f"random {i}", "recover", steps
        else:
            steps = [Run("d", "start", f"r{i}", "x")]
            for _ in range(rng.randrange(3, 11)):
                if rng.random() < 0.2:
                    steps.append(rng.choice([due(PAST), due(PAST), torn("release.journal"), tear("release.journal", rng.random()), torn("registry"), torn("timer")]))
                command = rng.choice([["poll"], ["verify"], [], *[["pass", "$scan"], ["approve", "$review"]] * 3, ["fail", "$scan"], ["deny", "$review"], ["cancel", rng.choice(["$scan", "$review", "$timer"])], ["start", "again", "y"]])
                steps.append(Run("d", *command, *(["--crash-after-publish"] if rng.random() < 0.4 else [])))
            yield f"random {i}", "release", steps


def samples(binaries, base):
    """Records the scripts above put into journals."""
    global CANCELLED, FAILED, RELEASED, ORDERED
    FAILED = b"Zf" + text(b"defect") + text(b"boom") + text('it "broke"\n'.encode())
    call = lambda command, *args: subprocess.run([binaries["R"][command], *args], cwd=base, capture_output=True, text=True)
    out = call("release", "s", "start", "r", "x").stdout
    call("release", "s", "cancel", re.search(r"pass/fail (\S+)", out)[1])
    done = records((base / "s/release.journal").read_bytes())
    RELEASED, CANCELLED = done[0], done[-1]
    call("recover", "o")
    ORDERED = records((base / "o/order.journal").read_bytes())[0]


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--random", type=int, default=90)
    ap.add_argument("--seed", type=int, default=1)
    ap.add_argument("--reference", type=Path, default=Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target")) / "release/examples")
    ap.add_argument("-k", default="", help="only scripts whose name holds this")
    ap.add_argument("-v", action="store_true")
    o = ap.parse_args()
    binaries = {"R": {c: str(o.reference.resolve() / c) for c in ("recover", "release")}, "B": {c: str(ROOT / f"blood/out/telos-{c}") for c in ("recover", "release")}}
    scripts = []
    with tempfile.TemporaryDirectory(prefix="telos-examples-") as tmp:
        base = Path(tmp)
        samples(binaries, base)
        scripts += [(n, "recover", s) for n, s in recover_scripts()] + [(n, "release", s) for n, s in release_scripts()]
        scripts += random_scripts(random.Random(o.seed), o.random)
        scripts = [(f"{c}: {n}", c, s) for n, c, s in scripts if o.k in f"{c}: {n}"]

        def one(job):
            i, (name, command, steps) = job
            (base / str(i)).mkdir()
            try:
                return play(name, command, steps, binaries, base / str(i), random.Random(f"{o.seed} {i}"), o.v), None
            except AssertionError as e:
                return 0, str(e)

        with ThreadPoolExecutor(2) as pool:
            done = list(pool.map(one, enumerate(scripts)))
    bad = [e for _, e in done if e]
    for e in bad[:20]:
        print("DIFFERENT", e)
    print(f"{len(scripts)} scripts, {sum(n for n, _ in done)} invocations, {len(ENDINGS)} different endings, {sum(1 for _, _, s in scripts for x in s if isinstance(x, Run) and x.known)} known differences, {len(bad)} scripts differ")
    sys.exit(bool(bad))


if __name__ == "__main__":
    main()
