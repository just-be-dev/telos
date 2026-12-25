#!/usr/bin/env -S python3 -I
"""Hold the JavaScript journal to the native one: the same calls on the same journal have to be told the same, write the same bytes
and fail the same way.

    blood build telos.main -o out/telos; blood build telos.journal_session.main -o out/journal-session
    python3 -I tools/check_js_journal.py [--walks N] [--seed N]        exit status 1 and what differs

A worker decides nothing but by the records it read, its host's calls and what its appends answered. So for each of the first
programs this follows every journal that such workers can write, one call at a time, and on each it opens the run again, verifies
it, makes every call that is allowed and some that have to be refused, and spoils each append in every way: another worker's record
gets there first, or it fails, with the record there all the same or not. blood/journal/crash_tests.blood holds the native journal
to a model of the spec on these programs. Then come random walks: longer lives, on more programs and values.
"""
import argparse, collections, itertools, json, os, random, re, subprocess, sys, tempfile, threading, time
from concurrent.futures import ThreadPoolExecutor

HERE = os.path.dirname(os.path.abspath(__file__))
BLOOD = os.path.dirname(HERE)

# --- values, as their bytes in a journal --------------------------------------------------------------

text = lambda s: f"{len(s.encode())};{s}"
UNIT, TRUE, FALSE = "U", "T", "F"
integer = lambda n: f"I{n};"
string = lambda s: "S" + text(s)
variant = lambda family, tag, *fields: f"V{family}{text(tag)}{len(fields)};{''.join(fields)}"
ok = lambda v: variant("R", "Ok", v)
err = lambda v: variant("R", "Err", v)
error = lambda name, *fields: variant("E", name, *fields)
some, NONE = lambda v: variant("O", "Some", v), variant("O", "None")
named = lambda family, tag, *fields: variant("N" + text(family), tag, *fields)
tuple_ = lambda *items: f"P{len(items)};{''.join(items)}"
list_ = lambda *items: f"L{len(items)};{''.join(items)}"
record = lambda **fields: f"C{len(fields)};{''.join(text(k) + fields[k] for k in sorted(fields))}"
FLOAT, RANGE = "D3ff8000000000000;", "G1;3;"
hexed = lambda v: v if v == "?" else v.encode().hex()

# Answers no operation below accepts, except by chance.
ODD = ["?", integer(2**70), string("é😀"), FLOAT, RANGE, tuple_(UNIT, TRUE), record(a=UNIT), named("Door", "Open"), named("Result", "Ok", UNIT), list_(), "I01;", ""]

# --- programs -----------------------------------------------------------------------------------------

ASK_LOG = """error Boom
effect Ask =
    | Get(label: String) -> Result<Int, Boom>
effect Log =
    | Ev(label: String) -> Unit
"""
GET = [ok(integer(1)), err(error("Boom"))]
BINDINGS = {"Ask": "observation", "Model": "observation", "Wait": "wait", "Approval": "wait", "Gate": "wait"}

# Name: source, and what each operation can be answered.
BOOKS = {
    "report": ("""error ModelError(reason: String)
error PublishError(reason: String)
effect Model =
    | Draft(topic: String) -> Result<String, ModelError>
effect Approval =
    | Wait(text: String) -> Bool
effect Reports =
    | Publish(text: String) -> Result<String, PublishError>
fn main() -> Result<String?, ModelError | PublishError> requires { Model, Approval, Reports } {
    let text = Model.Draft("cats")!
    Approval.Wait(text) ? {
        let url = Reports.Publish(text)!
        Some(url)
    } ?? {
        None
    }
}
""", {
        "Model.Draft": [ok(string("text")), err(error("ModelError", string("down")))],
        "Approval.Wait": [TRUE, FALSE],
        "Reports.Publish": [ok(string("url")), err(error("PublishError", string("full")))],
    }),
    "retry": (ASK_LOG + """fn main() -> Result<Int, Boom> requires Ask {
    match Ask.Get("q") {
        Ok(n) => n
        Err(Boom) => Ask.Get("q")!
    }
}
""", {"Ask.Get": GET}),
    "bracket": (ASK_LOG + """fn main() -> Result<Int, Boom> requires { Ask, Log } {
    bracket(fn { Log.Ev("get") }, fn(_) { Log.Ev("free") }, fn(_) { Ask.Get("use")! })
}
""", {"Ask.Get": GET, "Log.Ev": [UNIT]}),
    "race": (ASK_LOG + """fn main() -> Result<Int, Boom> requires { Ask, Log } {
    Task.scope(fn {
        let a = Task.Fork(fn {
            Log.Ev("a")
            Log.Ev("aa")
        })
        let b = Task.Fork(fn { Ask.Get("b")! })
        let n = b.Join!
        a.Join
        n
    })!
}
""", {"Ask.Get": GET, "Log.Ev": [UNIT]}),
    "release": (ASK_LOG + """fn main() -> Result<Int, Boom> requires { Ask, Log } {
    Task.scope(fn {
        let a = Task.Fork(fn {
            bracket(fn { Log.Ev("get") }, fn(_) { Log.Ev("free") }, fn(_) { Log.Ev("use") })
        })
        let b = Task.Fork(fn { Ask.Get("b")! })
        let n = b.Join!
        a.Join
        n
    })!
}
""", {"Ask.Get": GET, "Log.Ev": [UNIT]}),
    "choice": ("""type Next =
    | Received(String)
    | TimedOut
fn main() requires Wait {
    let message = Effect<Wait>.Receive("inbox") |> Effect<Wait>.Map(Received)
    let late = Effect<Wait>.Sleep(seconds(5)) |> Effect<Wait>.Map(fn(_) { TimedOut })
    Effect.perform(Effect<Wait>.Choose([message, late]))
}
""", {"Wait.Receive": [string("hi")], "Wait.Sleep": [UNIT]}),
}

# For walks only: more tasks, answered together, state, values of every kind, and ends of every kind.
MORE = {
    "tree": (ASK_LOG + """effect Total = Add(n: Int) -> Int
impl Summed for Total {
    mut all = 0
    Add(n) => {
        all += n
        all
    }
}
fn ask(label: String) -> Int requires Ask { match Ask.Get(label) { Ok(n) => n
 Err(Boom) => 0 - 1 } }
fn main() -> Int requires { Ask, Log } {
    actor(Summed, fn {
        Task.scope(fn {
            let a = Task.Fork(fn {
                Total.Add(ask("a1"))
                Total.Add(ask("a2"))
            })
            let b = Task.Fork(fn {
                Task.scope(fn {
                    let c = Task.Fork(fn { bracket(fn { ask("c") }, fn(n) { Log.Ev("done {n}") }, fn(n) { Total.Add(n) + ask("c2") }) })
                    Total.Add(ask("b")) * c.Join
                })!
            })
            a.Join + b.Join
        })!
    })
}
""", {"Ask.Get": GET, "Log.Ev": [UNIT]}),
    "poll": ("""error Missing(tries: Int)
effect Gate =
    | Open(name: String, at: { x: Int, y: Float }) -> (Bool, Int?)
effect Log =
    | Ev(seen: List<Int>) -> Unit
fn main(limit: Int) requires { Gate, Log } {
    mut seen: List<Int> = []
    mut tries = 0
    while tries < limit {
        tries += 1
        match Gate.Open("gate {tries}", { x: tries, y: 0.5 }) {
            (true, Some(n)) => { return Ok((n, seen, 1..tries)) }
            (true, None) => { return Err(Missing(tries)) }
            (false, Some(n)) => { seen = [..seen, 10 / n] }
            (false, None) => Log.Ev(seen)
        }
    }
    Ok((0, seen, 1..tries))
}
""", {"Gate.Open": [tuple_(t, o) for t in (TRUE, FALSE) for o in (some(integer(2)), some(integer(0)), NONE)], "Log.Ev": [UNIT]}),
    "waits": ("""type Heard = Mail(String) | Late | Closed(Int)
effect Gate =
    | Open(n: Int) -> Int
fn listen(n: Int) requires { Wait, Gate } {
    let mail = Effect<Wait>.Receive("box {n}") |> Effect<Wait>.Map(Mail)
    let late = Effect<Wait>.Sleep(seconds(n)) |> Effect<Wait>.Map(fn(_) { Late })
    match Effect.perform(Effect<Wait>.Choose([mail, late])) {
        Mail(text) => "{text}!"
        Late => {
            let k = Gate.Open(n)
            "late {k}"
        }
        Closed(_) => ""
    }
}
fn main() requires { Wait, Gate } {
    Task.scope(fn {
        let a = Task.Fork(fn { listen(1) })
        let b = Task.Fork(fn { listen(2) })
        (a.Join, b.Join)
    })
}
""", {"Wait.Receive": [string("hi"), string("")], "Wait.Sleep": [UNIT], "Gate.Open": [integer(3)]}),
}
MORE["groups"] = (ASK_LOG + """fn twice(label: String) requires Log {
    Log.Ev(label)
    Log.Ev(label)
    Log.Ev(label)
}
fn group(label: String) -> Result<Int, Boom> requires { Ask, Log } {
    Task.scope(fn {
        let a = Task.Fork(fn { twice(label) })
        let b = Task.Fork(fn { Ask.Get(label)! })
        let n = b.Join!
        a.Join
        n
    })!
}
fn main() requires { Ask, Log } {
    Task.scope(fn {
        let a = Task.Fork(fn { group("one") })
        let b = Task.Fork(fn { twice("two") })
        let c = Task.Fork(fn { group("three") })
        b.Join
        (a.Join, c.Join)
    })
}
""", {"Ask.Get": GET, "Log.Ev": [UNIT]})
# An actor, tasks that somebody else finishes, and an `==` of the program's own.
MORE["actor"] = ("""import std/inbox {Inbox, Mail, ask, send, serve}
import std/equal {Equal}

type Ticket = Ticket(id: Int, name: String)
impl Equal<Ticket> {
    equal(Ticket(a, _), Ticket(b, _)) => a == b
}
""" + ASK_LOG + """type Message =
    | Put(ticket: Ticket)
    | Take(reply: Resolver<Ticket>)
fn desk(inbox: Inbox<Message>) requires { Mail<Message>, Log } {
    mut tickets: List<Ticket> = []
    mut waiting: List<Resolver<Ticket>> = []
    for message in inbox {
        match message {
            Put(ticket) => {
                Log.Ev("put")
                tickets = [..tickets, ticket]
            }
            Take(reply) => {
                waiting = [..waiting, reply]
            }
        }
        match (tickets, waiting) {
            ([ticket, ..left], [reply, ..rest]) => {
                tickets = left
                waiting = rest
                let _ = reply(ticket)
            }
            _ => ()
        }
    }
}
fn number(label: String) -> Int requires Ask {
    match Ask.Get(label) {
        Ok(n) => n
        Err(Boom) => 0
    }
}
fn main() requires { Ask, Log } {
    serve(desk, fn {
        Task.scope(fn {
            let a = Task.Fork(fn { ask(Take) })
            let b = Task.Fork(fn { ask(Take) })
            Task.Fork(fn { send(Put(Ticket(number("one"), "one"))) })
            Task.Fork(fn { send(Put(Ticket(number("two"), "two"))) })
            let (answer, resolve) = Task.Delegate
            Task.Fork(fn {
                let _ = resolve(number("three"))
            })
            (a.Join == b.Join, answer.Join)
        })
    })
}
""", {"Ask.Get": GET, "Log.Ev": [UNIT]})
STARTS = {"poll": [integer(3)]}


class Side:
    """A process that answers a line for every line."""

    def __init__(self, *command):
        self.command, self.errors = command, tempfile.TemporaryFile("w+")
        self.process = subprocess.Popen(command, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=self.errors, text=True, encoding="utf-8")

    def ask(self, lines):
        def write():
            try:
                self.process.stdin.writelines(json.dumps(l) + "\n" for l in lines)
                self.process.stdin.flush()
            except BrokenPipeError: pass  # it is told below
        writer = threading.Thread(target=write)
        writer.start()
        out = []
        for l in lines:
            answer = self.process.stdout.readline()
            if not answer:
                self.errors.seek(0)
                raise SystemExit(f"{self.command[0]} stopped at {json.dumps(l)}\n{self.errors.read()[-2000:]}")
            out.append(json.loads(answer))
        writer.join()
        return out

    def close(self):
        self.process.stdin.close()
        self.process.wait()


class Journals:
    """Runs lives in both, on a few processes of each."""

    def __init__(self, folder, jobs):
        self.folder, self.pool = folder, ThreadPoolExecutor(2 * jobs)
        self.native = [Side(f"{BLOOD}/out/journal-session") for _ in range(jobs)]
        self.ours = [Side("node", "--no-warnings", f"{HERE}/journal-js.mjs") for _ in range(jobs)]
        self.lives = self.wrong = 0
        self.kinds = collections.Counter()

    def line(self, name, effects, store, calls, how=None, harm=(), args=None):
        return {
            "program": f"{self.folder}/{name}.telosc", "module": f"{self.folder}/{name}.mjs", "store": store, "harm": list(harm), "calls": calls,
            "bind": [[e, "v1", BINDINGS.get(e, "command")] for e in effects], "open": how or ("recover" if store else "start"), "entry": "main",
            "args": [hexed(a) for a in (STARTS.get(name, []) if args is None else args)],
        }

    def play(self, lines):
        """What the native journal says to each; what the other says has to be the same."""
        size = len(lines) // len(self.native) + 1
        parts = [lines[i:i + size] for i in range(0, len(lines), size)]
        native, ours = ([self.pool.submit(s.ask, p) for s, p in zip(sides, parts)] for sides in (self.native, self.ours))
        native, ours = ([x for f in fs for x in f.result()] for fs in (native, ours))
        self.lives += len(lines)
        for l, want, got in zip(lines, native, ours):
            if "bad" in want: sys.exit(f"{want} for {json.dumps(l)}")
            for s in want["said"]:
                if isinstance(s, list): self.kinds[s[0]["error"]] += 1
                elif "error" in s: self.kinds[s["error"]] += 1
            if want == got or plain(want) == plain(got): continue
            self.wrong += 1
            if self.wrong > 3: continue
            print(f"=== {l['module']} {l['open']} with {len(l['store'])} records, harm {l['harm']}, calls {json.dumps(l['calls'])[:600]}")
            for i, (a, b) in enumerate(itertools.zip_longest(want["said"], got["said"])):
                if a != b: print(f"  call {i}\n    native     {json.dumps(a)[:900]}\n    JavaScript {json.dumps(b)[:900]}"); break
            else: print(f"  native     {[bytes.fromhex(r) for r in want['journal'][len(l['store']):]]}\n  JavaScript {[bytes.fromhex(r) for r in got['journal'][len(l['store']):]]}")
        return native


def plain(answer):
    """The answer as JSON. A message escapes a control character in one of two ways, by who writes it; here it's one."""
    code = lambda m: "\\\\u%04x" % (int(m[1], 16) if m[1] else {"0": 0, "b": 8, "f": 12}[m[2]])
    return re.sub(r"\\\\(?:u\{([0-9a-f]+)\}|([0bf]))", code, json.dumps(answer))


def stand(said):
    """Where a worker stands after something it said."""
    return said[1] if isinstance(said, list) else said


def allowed(pending, answers, records=()):
    """Every call that the host may make after `records`. One dispatch is enough, and a cancel that waits for a release can come
    twice; more of them would never end."""
    made = collections.Counter(bytes.fromhex(r[:2]).decode() for r in records)
    out = [["cancel", i] for i in range(len(pending)) if made["K"] < 2] + [["dispatch", i] for i in range(len(pending)) if made["X"] < 1]
    singles = [(i, hexed(v)) for i, o in enumerate(pending) for v in answers[o[1]]]
    out += [["answer", i, v] for i, v in singles]
    out += [["together", [list(a), list(b)]] for a, b in itertools.permutations(singles, 2) if a[0] != b[0]]
    return out


def refused(pending, answers, seen):
    """Calls that are refused, or can be: other keys, other inputs, other types."""
    out = [["together", []]]
    keys = [k for k in seen if k not in [o[0] for o in pending]] + ["run/0/99@" + "0" * 64, "run/0.7/0@" + "0" * 64]
    for o in pending: keys += ["other" + o[0][3:], o[0].split("@")[0] + "@" + "1" * 64]
    for k in keys: out += [["cancel", k], ["dispatch", k], ["answer", k, hexed(UNIT)], ["together", [[k, hexed(UNIT)]]]]
    for i, o in enumerate(pending):
        right = [i, hexed(answers[o[1]][0])]
        out += [["answer", i, hexed(v)] for v in ODD if v not in answers[o[1]]]
        out += [["together", [right, right]], ["together", [right, [o[0], hexed("?")]]], ["together", [right, [keys[-1], hexed(UNIT)]]]]
        if len(pending) > 1: out.append(["together", [[(i + 1) % len(pending), hexed(answers[pending[(i + 1) % len(pending)][1]][0])], [i, hexed(RANGE)]]])
    return out


HARMS = ["rival", "early", "lost", "kept"]


def every(j, name, answers):
    """Every journal of a program, and every step from each."""
    effects = sorted({op.split(".")[0] for op in answers})
    line = lambda *a, **k: j.line(name, effects, *a, **k)
    known, level, count = {()}, [()], 0
    seen = set()
    while level:
        # What each journal is: opened again, and verified.
        opened = j.play([line(list(s), []) for s in level])
        lines = [line(list(s), [], how="verify") for s in level if s]
        for s, o in zip(level, opened):
            pending = stand(o["said"][0]).get("pending", [])
            seen.update(p[0] for p in pending)
            # A refused call changes nothing, so one life takes them all. Then it still can go on.
            calls = allowed(pending, answers, s)
            lines.append(line(list(s), refused(pending, answers, sorted(seen)) + calls[:1]))
            # Appends of the opening itself.
            for at in range(len(s), len(o["journal"])):
                lines += [line(list(s), [["cancel", 0]], harm=[at, h, o["journal"][at]]) for h in HARMS]
        j.play(lines)
        steps = [(s, o, c) for s, o in zip(level, opened) for c in allowed(stand(o["said"][0]).get("pending", []), answers, s)]
        # In a life that began here, and in one that has just recovered.
        after = j.play([line(list(s), [c]) for s, _, c in steps])
        j.play([line(o["journal"], [c]) for _, o, c in steps])
        spoiled = []
        for (s, o, c), a in zip(steps, after):
            for at in range(len(o["journal"]), len(a["journal"])):
                spoiled += [line(list(s), [c, ["cancel", 0], c, ["dispatch", next(iter(seen))]], harm=[at, h, a["journal"][at]]) for h in HARMS]
        j.play(spoiled)
        level = []
        for x in [*opened, *after]:
            # A lost worker leaves any part of what it was adding.
            for n in range(1, len(x["journal"]) + 1):
                s = tuple(x["journal"][:n])
                if s not in known: known.add(s); level.append(s)
        count += len(level)
    return count


def damaged(r, records, others):
    """The journal with something wrong in it, which is no journal of this program any more, or still is."""
    records = list(records)
    i = r.randrange(len(records))
    at = 2 * r.randrange(max(1, len(records[i]) // 2))
    kind = r.randrange(8)
    if kind == 0: del records[i]
    elif kind == 1: records.insert(i, records[i])
    elif kind == 2: records[i:i + 2] = records[i:i + 2][::-1]
    elif kind == 3: records[i] = records[i][:at] + "%02x" % r.randrange(256) + records[i][at + 2:]
    elif kind == 4: records[i] = records[i][:at]
    elif kind == 5: records[i] += "55"
    elif kind == 6: records.insert(r.randrange(len(records) + 1), r.choice(r.choice(others)))
    else: records[i] = r.choice(r.choice(others))
    return records


def walks(j, name, answers, r, count):
    """Long lives: any calls in a row, then another worker that goes on from some part of the journal."""
    effects = sorted({op.split(".")[0] for op in answers})
    ends = collections.Counter()
    runs = [([], []) for _ in range(count)]
    written = []
    for _ in range(14):
        lines = [j.line(name, effects, store, calls) for store, calls in runs]
        said = j.play(lines)
        nxt = []
        for (store, calls), o in zip(runs, said):
            now = stand(o["said"][-1])
            if "finished" in now:
                f = now["finished"]
                ends[f if isinstance(f, str) else next(iter(f)) if isinstance(f, dict) else f[1]] += 1
                j_line = j.line(name, effects, o["journal"], [], how="verify")
                nxt.append((j_line, None))
                continue
            pending = now.get("pending", [])
            choice = r.random()
            if choice < 0.2:
                cut = r.randrange(1, len(o["journal"]) + 1)
                nxt.append((o["journal"][:cut], []))
            elif choice < 0.35: nxt.append((store, calls + [r.choice(refused(pending, answers, []))]))
            elif len(pending) > 2 and choice < 0.6:
                some_ = r.sample(range(len(pending)), r.randrange(3, len(pending) + 1))
                nxt.append((store, calls + [["together", [[i, hexed(r.choice(answers[pending[i][1]]))] for i in some_]]]))
            else:
                ok_ = allowed(pending, answers)
                likely = [c for c in ok_ if c[0] != "cancel"] if r.random() < 0.9 else ok_
                nxt.append((store, calls + [r.choice(likely or ok_)] if ok_ else calls))
        written += [o["journal"] for o in said if o["journal"]]
        j.play([l for l, c in nxt if c is None])
        runs = [(s, c) for s, c in nxt if c is not None]
        if not runs: break
    spoiled = [damaged(r, r.choice(written), written) for _ in range(4 * count)]
    j.play([j.line(name, effects, s, [["cancel", 0]], how=how) for s in spoiled for how in ("recover", "verify")])
    other = r.choice(written)
    for change in ["v2", "command"], ["v1", "wait"]:
        l = j.line(name, effects, other, [])
        l["bind"][0][1:] = change
        j.play([l])
    j.play([{**j.line(name, effects, other, []), "bind": []}])
    return ends


def main():
    p = argparse.ArgumentParser()
    p.add_argument("--walks", type=int, default=100, help="random lives of each program")
    p.add_argument("--seed", type=int, default=1)
    p.add_argument("--jobs", type=int, default=os.cpu_count() or 2)
    p.add_argument("--only")
    a = p.parse_args()
    began = time.monotonic()
    with tempfile.TemporaryDirectory(prefix="js-journal-") as folder:
        for name, (source, _) in {**BOOKS, **MORE}.items():
            path = f"{folder}/{name}"
            with open(path + ".telos", "w", encoding="utf-8") as f: f.write(source)
            for args in ["-o", path + ".telosc", path + ".telos"], ["--js", "-o", path + ".mjs", path + ".telosc"]:
                done = subprocess.run([f"{BLOOD}/out/telos", "compile", *args], capture_output=True, text=True)
                if done.returncode: sys.exit(done.stdout + done.stderr)
        j = Journals(folder, a.jobs)
        for name, (_, answers) in BOOKS.items():
            if a.only in (None, name): print(f"{name}: {every(j, name, answers)} journals, {j.lives} lives so far, {j.wrong} differ", flush=True)
        r = random.Random(a.seed)
        for name, (_, answers) in {**BOOKS, **MORE}.items():
            if a.only in (None, name): print(f"{name}: walks ended {dict(walks(j, name, answers, r, a.walks))}", flush=True)
        for side in [*j.native, *j.ours]: side.close()
    print(f"{j.lives} lives, {j.wrong} differ, in {time.monotonic() - began:.0f} s; refusals {dict(j.kinds)}")
    sys.exit(1 if j.wrong else 0)


if __name__ == "__main__": main()
