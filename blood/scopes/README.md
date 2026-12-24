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
`exit`, hold a resource with `bracket`, start an actor, call it. One of its operations
keeps the reply. Another one offers an answer to every reply that it ever got, the used and abandoned ones too, until one says that
somebody still waited. It asks that reply a second time, which has to say no.

After each act of the host, the real run has to show what `meaning.blood` predicts from §7 to §9.4: which task asks what and in which order, what waits,
what is taken back, how the run ends, and which failures it reports beside the result. The host can:

- answer any request, or cancel the run at any request, also at one that a release makes;
- do two of these before it steps the run again;
- use a token that is spent. That has to be refused and change nothing.

`meaning.blood` keeps a queue of tasks much as the scheduler does, because §9.3 fixes that order. So the two could share a mistake.
`laws.blood` is there for that. It knows only the text of the program and the trace:

- No step runs twice, a request never outlives its scope, and a run that isn't over waits for the host.
- What was acquired is released, once, after its use, and so in reverse order.
- When nothing fails or leaves early, every call whose reply was kept has got one answer.
- After a cancel only releases ask anything, none of them is cut short, and the run ends as cancelled.

The laws are also checked on runs in the smallest steps that are interrupted after each step.

## What is tried

| Programs | Number | Runs, up to each act | Interrupted runs |
|---|---|---|---|
| one child: 11 bodies, 8 things the parent does next | 88 | 1,320 | 3,210 |
| two children that hold nothing | 128 | 1,444 | |
| a child that holds a resource around a scope | 32 | 620 | |
| two children, 13 bodies for the second | 1,144 | 283,328 | 54,725 |
| a child that opens a scope of its own, beside another child | 792 | 481,176 | 46,201 |
| a scope inside a resource, a release or another scope | 352 | 134,429 | 22,842 |
| children that call an actor | 348 | 54,978 | 25,129 |
| one or two tasks, some of a scope around the actor, that keep replies or use them | 710 | 4,274 | 52,948 |
| three such tasks at once | 375 | 721 | 30,772 |

`blood test` runs the first three rows and the last two whole, and a 512th part of the four between them for each of its 8 seeds, without two acts
at a time (341,275 runs in all parts). Seeds 0 to 511 cover those four rows, and 512 to 1023 run them again with two acts at a time:

    BLOOD_TEST_TIMEOUT_MS=600000 blood test scopes -k "cleanup, nested" --seeds 0:1024 --release
    blood test scopes -k "interrupted anywhere" --seeds 0:512 --release
    blood test scopes -k "later, interrupted" --seeds 0:32 --release
    BLOOD_TEST_TIMEOUT_MS=600000 blood test scopes -k "random programs" --seeds 0:1600 --release

These passed on 24 December 2026, in 11, 2, 1 and 2 minutes of one core. The last one draws 8,000 random programs of up to 16 steps, four of
which ask, and tries every order for each. `blood test` draws 40.

## Not tried

- `Wait` and its choices (§9.5), which [`waits/`](../waits/README.md) tries, and an actor that calls another one.
- Loops, values, and state other than the actor's.
- Joining in a release a task that was forked outside it.
- An actor whose setup or clause fails, and a reply in a clause that asks or holds something.

## Found

- A child failed, or the host cancelled, while a sibling's release waited on the host. The run ended with an internal error.
- A cancel at the request of a child's release stopped only that child, and the run went on.
- A release that called an actor waited for ever once its task was cancelled, because the actor stopped first.
- An interrupted task could begin a release and not finish it.

All four are fixed, with tests in `embed/`.

## Open

The spec doesn't settle these. `meaning.blood` follows the engine.

- An acquire can be cancelled. If the host's answer to it and the cancellation arrive together, the resource is never released.
- A failure on its way out is forgotten when a cancellation overtakes it. §9.1 wants every failure in the host's report, but leaves mixed causes open.
- A body of `actor(...)` that fails lets the call that runs finish, as on a normal exit (`finishes_calls`). [concurrency.md](../../docs/concurrency.md)
  says that a failure cancels it.
