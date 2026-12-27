# The search for bugs in scopes, cleanup and cancellation

These tests run small programs of nested tasks, resources and actors on the engine, in every order in which the host can answer
or cancel. They compare all that the host sees with what the spec says. They're part of `blood test`, or run alone:

    blood test scopes
    python3 -I tools/seeded_bugs.py scopes      # that it finds the bugs in seeded/, about a minute each

They use Blood's [`verify`](https://github.com/anomalyco/blood/tree/v0.0.20/pkg/verify), as the
[search for `match` bugs](../matches/README.md) does. For one program the host has finitely many orders, and `conform` tries them all, so
a clean run is a proof for the programs in the table below. It says nothing of other programs. [`tasks/`](../tasks/README.md) tries more shapes
of one flat scope.

## What is checked

The programs are straight lines of steps (`language.blood`): ask the host, fail, fork, join, open a scope or a `boundary`, leave it with
`exit`, hold a resource with `bracket`, start an actor, call it, or make a request that a child task resumes.

After each act of the host, the real run has to show what `meaning.blood` predicts from §7 to §9.4 and §9.7: which task asks what and in which order, what waits,
what is taken back, how the run ends, and which failures it reports beside the result. The host can:

- answer any request, or cancel the run at any request, also at one that an acquire or a release makes;
- give up once on a request that an acquire needs, which cancels the run too;
- answer or cancel twice before it steps the run again;
- use a token that is spent. That has to be refused and change nothing.

`meaning.blood` keeps a queue of tasks much as the scheduler does, because §9.3 fixes that order. So the two could share a mistake.
`laws.blood` is there for that. It knows only the text of the program and the trace:

- No step runs twice, a request never outlives its scope, and a run that isn't over waits for the host.
- What was acquired is released, once, after its use, and so in reverse order. That holds for every acquire that got its last answer.
- After a cancel only acquires that began and releases ask anything, none of them is cut short unless the host gave up on it, no
  other acquire begins, and the run ends as cancelled.

The laws are also checked on runs in the smallest steps that are interrupted after each step.

## What is tried

| Programs | Number | Runs, up to each act, one at a time | Interrupted runs |
|---|---|---|---|
| one child: 13 bodies, 8 things the parent does next | 104 | 995 | 3,997 |
| two children that hold nothing | 128 | 728 | |
| a child that holds a resource around a scope | 32 | 260 | |
| two children, 15 bodies for the second | 1,560 | 97,010 | 81,528 |
| a child that opens a scope of its own, beside another child | 936 | 80,869 | 60,767 |
| a scope inside a resource, a release or another scope | 416 | 30,751 | 27,943 |
| children that call an actor | 348 | 11,748 | 25,903 |
| acquires of all kinds: with steps, failures, tasks, joins, calls or an `exit` in them | 124 | 11,271 | 8,710 |
| a request in a scope, an acquire, a release or an actor, whose clause asks the host and then has a child resume it | 248 | 9,552 | 18,668 |

`blood test` runs the first three rows whole, also with two acts at a time, and a 512th part of the next five for each of its 8 seeds,
without two acts at a time (231,649 runs in all parts). Seeds 0 to 511 cover those five rows, and 512 to 1023 run them again with two acts
at a time. Its 8 seeds run the last row whole, and seeds 8 to 15 do that with two acts at a time (63,333 runs):

    BLOOD_TEST_TIMEOUT_MS=600000 blood test scopes -k "cleanup, nested" --seeds 0:1024 --release
    blood test scopes -k "interrupted anywhere" --seeds 0:512 --release
    BLOOD_TEST_TIMEOUT_MS=600000 blood test scopes -k "random programs" --seeds 0:1600 --release
    blood test scopes -k "a continuation that a child resumes" --seeds 0:16 --release
    blood test scopes -k "hand on continuations" --seeds 0:800 --release

The first two passed on 24 December 2026, the others on 26 December, and the last two again on 27 December after a change. The first takes about half an hour of one core, the others a few minutes. The
third draws 8,000 random programs of up to 16 steps, four of which ask, and tries every order for each. The last one draws as many in
which a child can resume a request, and interrupts them too. `blood test` draws 40 and 80.

## Not tried

- `Wait` and its choices (§9.5), which [`waits/`](../waits/README.md) tries, and an actor that calls another one.
- Delegated tasks (§9.6), which only the ordinary tests in `embed/bracket_tests.blood` try with a `bracket`.
- Loops, values, and state other than the actor's.
- An implementation without an actor that children inherit. A child stopped inside its clause released without it, which
  `embed/bracket_tests.blood` has a test for.
- Joining in a release a task that was forked outside it.
- An actor whose setup or clause fails.

## Found

- A child failed, or the host cancelled, while a sibling's release waited on the host. The run ended with an internal error.
- A cancel at the request of a child's release stopped only that child, and the run went on.
- A release that called an actor waited for ever once its task was cancelled, because the actor stopped first.
- An interrupted task could begin a release and not finish it.
- An acquire could be cancelled. When its answer and the cancel, or a sibling's failure, arrived together, the resource was never released.
  An acquire of two steps lost what its first step got. §9.7 settles it: an acquire that began finishes, and is then released.
- A cancel that waited for a release was forgotten when the release left through an `exit`, and the run went on.
- A child that resumed a request from inside a scope couldn't close it, and the run ended with an internal error.
- A cancel that waited for an acquire was forgotten when a child of the clause resumed that acquire, and the run went on.
- A child that finished a release couldn't go where its end led, because of a dropped continuation or a sibling's failure, and the run ended
  with a defect. When a cancel had begun the release, it was forgotten.

All nine are fixed, with tests in `embed/` or, for the last three, here.

## Open

The spec doesn't settle these. `meaning.blood` follows the engine.

- A failure on its way out is forgotten when a cancellation overtakes it. §9.1 wants every failure in the host's report, but leaves mixed causes open.
- A body of `actor(...)` that fails lets the call that runs finish, as on a normal exit (`finishes_calls`). [concurrency.md](../../docs/concurrency.md)
  says that a failure cancels it.
