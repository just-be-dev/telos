# The search for bugs in selective waiting

These tests build requests out of `Sleep`, `Receive`, `Choose` and `Map`, perform them in one task or in several, and run that on the engine in
every order in which the host can answer or cancel. They compare all that the host sees with what §9.5 of the spec says. They're part of
`blood test`, or run alone:

    blood test waits
    python3 -I tools/seeded_bugs.py waits      # that it finds the bugs in seeded/, about a minute each

They use Blood's [`verify`](https://github.com/anomalyco/blood/tree/v0.0.20/pkg/verify) as the [search for bugs in scopes](../scopes/README.md) does.
For one program the host has finitely many orders, and `conform` tries them all, so a clean run is a proof for the programs in the table below. It
says nothing of other programs.

## What is checked

After each act of the host, the real run has to show what `meaning.blood` predicts: which task asks what and in which order, what still waits, what is
taken back and when, the answer that the task goes on with, how the run ends, and which failures it reports beside the result. In particular:

- Performing a request asks for all its leaves at once, in depth-first list order. A description that is performed twice, or by two tasks, or that
  stands twice in one choice, asks each time anew.
- One leaf wins. The others are taken back in the same call and a late answer to them is refused. Of several answers given together the first leaf wins,
  in whatever order the host lists them.
- The transforms above the winner run, the inner ones first, and get the whole answer, a `Result` as such. No other transform runs.
- A cancel before an answer withdraws the whole decision. After an answer, nothing else is asked and no other leaf wins, though the task may never get to
  use its answer. A decision that a release waits for stays until it's answered.
- A defect in a transform ends the run, and what is held is released first.

The host can answer any request, answer up to three together, cancel at any request, or do two of these before it steps the run again. At every such
point it also tries what it may not do: a late answer or cancel, an answer of the wrong type, one token twice, and a good answer together with a bad one.
Each has to be refused, and the run then goes on as if nothing had happened.

`meaning.blood` keeps a queue of tasks much as the scheduler does, because §9.3 fixes that order. So the two could share a mistake. `laws.blood` is there
for that. It looks at one task at a time and knows only the text of the program and the trace. The laws are also checked on runs in the smallest steps,
with a garbage collection after each, that are interrupted after any of them.

## What is tried

| Programs | Number | Runs, up to each act |
|---|---|---|
| one request, performed once: all that have up to 4 leaves, choices and maps | 395 | 1,571 |
| the same with 5 | 1,710 | 9,552 |
| one task: 56 pairs of requests, 11 bodies | 616 | 34,960 |
| a child and its parent: the same, 6 things the parent does | 3,696 | 1,213,955 |
| two children: 56 pairs, 5 bodies for each, 3 things the parent does | 4,200 | 629,140 |

`blood test` runs the first row whole, and for each of its 8 seeds a 512th part of the others. Seeds 0 to 511 cover them all:

    BLOOD_TEST_TIMEOUT_MS=600000 blood test waits -k "several requests" --seeds 0:512 --release
    blood test waits -k "interrupted anywhere" --seeds 0:512 --release
    blood test waits -k "random programs" --seeds 0:1000 --release

These passed on 24 December 2026, in 3 minutes, 1.5 minutes and 3 minutes. The last one draws 100,000 programs of up to four tasks with larger
requests, and tries one random order for each. `blood test` draws 800.

With two children the host does one thing at a time. All 656 choices of up to 5 nodes whose alternatives have different types are refused by the checker.

## Not tried

- What Telos doesn't have yet: sources, `Offer` and rendezvous, a wait for a task's end inside a choice, a clock. So the rule that a scope still accounts
  for a task whose observation lost (§9.5.2) has nothing to apply to. Here a scope accounts for tasks that nobody joins.
- An implementation of `Wait` in the program. A choice under one is a defect today.
- Transforms that fork tasks or resume a continuation, scopes inside scopes, and actors.
- `Sleep` with a negative number.
- Traces and journals of such runs.

## Found

- A run in which every task waited for nothing, for example for an empty choice, ended with a defect at once. No `bracket` released what it held.
- A defect was forgotten if the host cancelled the run while the defect waited for the tasks of a scope to end. The run then ended as cancelled, and
  nothing told of the defect. The same happened in `actor`.

Both are fixed, with tests in `embed/`.

## Open

The spec doesn't settle these, or Telos can't do them yet. `meaning.blood` follows the engine.

- An empty choice "waits until cancelled" (§9.5.1, §12.24). A run in which nothing else can happen ends with the defect `Deadlock` instead, because the
  protocol has no way to say that a run waits and has no request.
- After the host cancels at one leaf and before it steps the run, the other leaves still take an answer, which does nothing. §9.5.2 wants the whole
  decision withdrawn.
- When answers for several tasks are given together, the tasks go on in the order of the list. If that is one event, §9.3 wants the order in which the
  tasks were made.
