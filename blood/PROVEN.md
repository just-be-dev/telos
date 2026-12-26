# What is proven about Telos, and what is only searched

Some tests in `blood test` don't try a few examples. They try every case of a kind, or thousands of random ones, and compare the real
checker and runtime with what the [spec](../spec/README.md) says. They use Blood's own
[`verify`](https://github.com/anomalyco/blood/tree/v0.0.20/pkg/verify), which needs no solver. This page says what each of them shows.

Three words are used with care:

- **Proven** means that every case within the limits was tried, on the real code. It holds for those cases and for nothing larger.
- **Searched** means that many cases were tried, picked at random or a share at a time. No bug showed. That's not a proof.
- **Not checked** means that only ordinary tests look at it, if any do.

Nothing here is a proof about every Telos program, and none of it proves that the spec is right.

| Part                                                                                                                                                 | Proven                                                                                                                                                                    | Searched                                                                                                          | Not checked                                                                                |
| ---------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------ |
| [`match`](matches/README.md): covered, reachable, the right arm runs                                                                                 | 36,573 matches: every list of up to 3 or 4 arms over 18 small types, of up to 1, 2 or 4 arms over 4 types with lists in them, and of up to 2 or 3 arms on inferred errors | 24,180 matches on lists of lists, 1,600 random ones with up to 8 arms and guards                                  | records, operations in patterns, guards with effects                                       |
| [Handlers and continuations](effects/README.md): what the checker accepts never goes wrong, and gives the values and requests the spec says          | 23,787 programs: every one out of a few constructs, up to 4 to 6 of them                                                                                                  | 837,789 larger ones, once                                                                                         | machines, tasks, completion clauses, generic effects, effects with more than one operation |
| [What stays in its scope](lifetimes/README.md): nothing that only works in a scope gets out of it                                                    | 14,291 programs: 20 sources, up to one of 48 steps, 19 ways out                                                                                                           | 340,000 of the 3.5 million with two steps                                                                         | three steps, a continuation given to a task, machines, modules                             |
| [Tasks in one scope](tasks/README.md): how the scope ends                                                                                            | 876 programs with up to 3 children, in every order of answers                                                                                                             |                                                                                                                   | see the next row                                                                           |
| [Scopes, cleanup, cancellation and actors](scopes/README.md): what runs, in which order, what is released, how it ends                               | 3,884 programs, with every answer and cancel in every order, one act at a time and two; and interrupted after any step                                                    | 16,000 random programs of up to 16 steps, each in every order                                                     | actors that call actors, loops                                                             |
| [Selective waiting](waits/README.md): which alternative wins, what is taken back, which transforms run                                               | 10,617 programs of `Sleep`, `Receive`, `Choose` and `Map`, with every answer and cancel in every order                                                                    | 100,000 random ones, in one order each                                                                            | a wait for a task inside a choice, implementations of `Wait`                               |
| [Durable runs](journal/README.md#crashes-and-two-workers-checked-against-a-model): a worker lost between any two appends, two workers on one journal | 6 programs, each within limits on losses, dispatches and cancellations: 207,381 states                                                                                    | the same 6 with two workers and a loss: 3,941,514 states, of which `blood test` tries the shortest 8 of 342 parts | other programs, more than two workers, what a host does with "maybe delivered"             |
| [The journal's lock](journal/README.md#crashes-and-two-workers-checked-against-a-model)                                                              | every order of up to 6 steps of two workers on one file in memory                                                                                                         | killed processes on a real disk (`tools/test_journal_file.py`)                                                    | other file systems                                                                         |
| [The three engines](engines/README.md): the loop, `step` and machine code do the same                                                                | the shortcuts for `Int8` and `UInt8`, on every input                                                                                                                      | 1,956,266 states of single instructions, about 1.33 million programs of up to three, 4,000 longer ones            | requests and handlers as single instructions, collections                                  |
| [Lists that grow in place](growing/README.md): no other name sees it, and nothing is written past the room after a list                              | 12,150 programs: every one of three statements, or four in a `given`, out of 7 to 16, in the interpreter and in machine code                                              | 152,376 programs of one statement more, 2,000 random ones of 8 to 23                                              | paths of more than one step                                                                |
| The checker's undo table                                                                                                                             |                                                                                                                                                                           | random changes and trials, compared with a copy (`undo/table_tests.blood`)                                        |                                                                                            |

## How to trust it

- What the spec asks for is written down a second time, in a few lines that share no code with the checker or the runtime. If both had the same
  mistake, the tests couldn't see it.
- A test that finds nothing may be blind. So `*/seeded` holds small bugs, and `python3 -I tools/seeded_bugs.py` puts each one into a copy of the code
  and requires the tests to find it. That takes about a minute for each, so it isn't part of `blood test`. CI only checks that each still
  applies (`--apply`).
- Each test also says how many cases it tried, so it can't pass by trying none.

## Not tested

- What an artifact made by hand does when its program is ill typed. The decoder checks its form, and only the checker checks its types.
- That the deepest program the parser accepts fits a stack of a given size.

## Going deeper

A test that takes a seed runs seeds 0 to 7 by default. `--seeds 8:100` runs a hundred more, and each README says how many there are and what they cost.
