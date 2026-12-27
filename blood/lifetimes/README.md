# The search for escapes

These tests ask the checker about thousands of small programs in which something that only works inside a scope is wrapped, passed
around and then taken out of it. A program that lets it out must be refused, and a program that is verified must run and give the
right number. They run with the rest of `blood test`, or alone:

    blood test lifetimes                                # everything here, under 20 seconds on 4 idle cores
    blood test lifetimes -k "two steps" --seeds 8:1500  # 150,000 more with two steps, 12 minutes
    python3 -I tools/seeded_bugs.py lifetimes           # that it finds the bugs in seeded/, about a minute each

They use Blood's [`verify`](https://github.com/anomalyco/blood/tree/v0.0.20/pkg/verify), like [the search for `match` bugs](../matches/README.md).

## What is tried

Each program is a way out: a source, some steps and a sink (`language.blood`).

| Part | Which |
|---|---|
| 21 sources | an installation in a closure, by itself, as an operation (`c.Add`), with `mut` state, or as the default, also with state; an actor; an installation or an actor that a function has around its callback; an exit; a continuation; a task handle; a task scope, by its name and as the one that `Task.Fork` uses; a file; a `mut`; a `mut` of a handler; and a number |
| 48 steps | 12 that wrap it (closure, tuple, record, list, `Some`, a case, `Ok`, an error, a description, a partial application), 3 that take a number beside it, 3 that use it, one of them in a task, and 30 that pass it on: functions, branches, loops, recursion, callbacks, cells, updates in place, handlers, a task, an actor, a bracket, an exit |
| 23 sinks | nowhere, the result, `return`, an error, a cell or an item outside (directly, by a callback, by a callback that is given itself, by a closure made earlier or by a function stored later), a handler outside (by a call, a name, a description, an operation value, a partial application or a function), an exit (directly or by a function) and a task of a scope outside, and the answer of a delegated task. A cell, a handler and an answer also get what a callback returns |

| Test | Ways |
|---|---|
| `every way out` | all with no step or one: 23,667, of which 5,318 can't be written, 9,906 have to be refused, 8,204 have to run and 239 may do either. `Proved` means proved for exactly these programs |
| `ways out with two steps` | a share of the 4,451,328 with two steps, each written in place or in a function of its own: 800 by default. 44,514 seeds try them all, in about 4.5 hours on one core. On 24 December 2026 the seeds from 8 to 1,007 (100,000 ways) found nothing, as did 238,000 ways the day before, with fewer sources, steps and sinks |

## How it decides

`meaning.blood` reads off the spec what becomes of the value, and shares nothing with the checker. A step holds the value, passes it on,
takes a number beside it or uses it (§6.4.1). What crosses the edge of the scope may not hold the source's thing (§6.3, §6.4.2, §7.1, §9). Another
task may not get what belongs to one task (§7.1, §9.2, §9.4.2), and a continuation may not be copied (§7). A requirement for a default is
resolved where a closure is called (§5.6.1), so such a closure may leave and then uses the installation around it there, but a task may not take it to a
scope outside that installation (§9).

A verified program runs, and uses what came out. A wrong number or a defect fails the test too.

## Where the checker is stricter

The spec lets it refuse what it can't establish (§6.3). `may_refuse` says when it does, and any other refusal of a program that is fine fails the test:

- A handler that can give an argument back, from its state or its configuration, is taken to outlive everything. So nothing scoped can go
  through it, even when it stays inside.
- A continuation can be used once more only by the code that has it. After a cell, a closure or a call that does more than give it back the
  checker counts it as used.
- An exit, or an operation as a value, near another function: the checker expects that either may call the other with anything it holds.

## Not covered

- A continuation given to a task. A child may resume its parent's continuation once. What is open in it is the child's from then on
  ([the search for bugs in scopes](../scopes/README.md) tries that), and nothing in it may leave through what the parent has open (§7.1).
  `check/capture_tests.blood` and the conformance case `exit-from-resumed-body` try that for a few programs, not for all ways.
- A copy of a continuation that is never used, such as `(k, k)`. §7 calls the copy invalid. The checker reports a second use.
- `File` is the only resource there is. A host value that borrows something has no type yet.
- Three steps and more, two scoped things in one program, provision lists, effects that include others, modules and rebinding (`given c as d`).
- A handler that calls an argument twice (§7).

## Seeded bugs

Each patch in `seeded/` puts one small bug into the capture analysis, and `tools/seeded_bugs.py` requires the tests to find it. See
[matches](../matches/README.md#seeded-bugs) for how to add one.
