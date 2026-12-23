# The search for task bugs

These tests run every small program of `Task.scope` on the engine, under every order in which a host can answer, and compare how
each run ends with what the spec says (§9 rules 3 and 4, §9.1). They're part of `blood test`, or run alone in a few seconds:

    blood test tasks

They use Blood's [`verify`](https://github.com/anomalyco/blood/tree/v0.0.20/pkg/verify), as the
[search for `match` bugs](../matches/README.md) does. It goes through the answers breadth first, so the first wrong run it reports has the
fewest. A clean run means that no bug showed in these programs. It isn't a proof about every program.

## What is tried

A child gives a value, fails, asks the host for a value, asks and then fails, or joins the first child. The parent joins any of
its children in any order, or none.

| Children | Programs | Runs |
|---|---|---|
| 1 | 8 | 12 |
| 2 | 100 | 190 |
| 3, none of which only gives a value | 768 | 2,144 |

A run is wrong when:

- it crashes, or gives anything but the error of the first child to fail, or a value when no child fails;
- it ends while a request waits, or still waits when every child is done;
- cancelling it at a request it waits for doesn't end it as cancelled, with nothing left waiting.

Scopes inside scopes, actors, `Wait`, cleanup and requests of the parent itself aren't tried.

## Found

A parent that joined a sibling of the failed child crashed with "Joined a task that was cancelled", so the error the program
declares never reached it ([differences/engine.md](../differences/engine.md)).
