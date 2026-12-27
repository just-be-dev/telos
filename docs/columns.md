# Functions over columns

For a host written in Blood that has thousands of things and wants a Telos function to run on each of them in every frame, like a
game's engine. The host keeps the data, a column for each field, and the script says what the fields are.

[`telos bind --target blood`](telos-bind.md#blood) is the other way to call Telos from Blood. Its structs are generated when the
host is built. Here the host learns the types when it loads the script, so a script can change them without a new build.

```telos
type Position = { x: Float, y: Float }

type Velocity = { x: Float, y: Float }

pub fn drift(p: Position, v: Velocity, dt: Float) -> Position {
    { x: p.x + v.x * dt, y: p.y + v.y * dt }
}
```

```blood
let files = watch.Files.new()
let script = columns.Script.open("rules.telos", mut files)?
let things = script.table(["Position", "Velocity"])
...
script.run(script.function("drift")?, mut things, [.Float(0.016)])?
let xs = things.columns[things.find("Position", "x")?].floats
```

`run` replaces the `Position` of every row with what `drift` gives for it. `files` has what was read, for a host that watches it.
[`bound.Live`](embedding.md#blood) does that for you.

## What runs

A function runs on rows if it needs no effects, and each parameter is either a record type with a name or a `Float`, `Int` or
`Bool` that is the same for every row. It gives one such record or a tuple of them, with the types written down. The fields of
the records are `Float`, `Int`, `Bool` or records of those: `at: Spot` is the columns `at.x` and `at.y`. `Script.others` says why
each of the remaining functions doesn't fit.

A parameter can also be a record of such records, written in place: `other: { h: Health, at: Position }`. That is a second set of
columns, for a host that runs a function on pairs. For the function `infect` they belong to the shape `infect.other` and are called
`h.hp` and `at.x`. `Function.params` says which record type each comes from.

A function without rows makes one: `Script.make` gives a table with a single row, and `Table.push_from` adds it to another. `Script.make_each` takes many lists
of arguments and gives a row for each.

| Telos   | Column                          |
| ------- | ------------------------------- |
| `Float` | `floats`                        |
| `Bool`  | `floats`, 0.0 or 1.0            |
| `Int`   | `ints`, `i64`. More is an error |

## Asking the host for something

A function can need effects whose operations take only `Float`, `Int` and `Bool` and have no answer:

```telos
effect World =
    | Spark(x: Float, y: Float) -> ()
    | Despawn -> ()

pub fn die(p: Position, h: Health) -> () requires World {
    match {
        h.hp <= 0.0 => {
            World.Spark(p.x, p.y)
            World.Despawn
        }
        _ => ()
    }
}
```

What it asks for is only noted. `compute` gives the notes beside the new values, row by row, and the host decides what they mean:

```blood
let w = script.compute(script.function("die")?, mut things, [])?
for r in w.asked.requests { do_it(script.operations[r.operation].name, r.row, w.asked.arguments(r)) }
```

If the function fails for any row there are no notes at all. `run` refuses a function that asks, since nobody would hear it. An
operation that has an answer can't wait until later, so a function that needs one doesn't run on rows. One row can ask for
10,000 things at most.

## Asking about one row

A function that takes what these take and gives something else, like a text or a list, can't run on rows. The host can call it for one
row, to show what it says. `Script.readers` has those functions, each with what it takes and the type that it gives:

```telos
pub fn about(h: Health) -> String {
    "{h.hp} left"
}
```

```blood
let said = script.read(script.reader("about")?, things, row, [])?
```

The value is an `embed.HostValue`, here a `String`. A function that needs an effect isn't among them. `Script.others` has them too, since
it's the list of what can't run on rows. If a call fails, you get the row and the place in the script, as below.

## The outcome is that of a call

Running a function over columns gives exactly what calling it for each row gives. If a call would fail, `run` fails with that row and
the place in the script (`rate, row 600: rules.telos:21:25: error[division-by-zero]: ...`), and the table stays as it was. A row
may take a million steps, so a loop that never ends fails too. `Script.limit_memory(bytes)` holds each row's call to that much memory
([a memory limit](embedding.md#a-memory-limit)); without it there's no limit.

`compute` does the same without replacing anything yet, for a host that wants a function to work on several tables or on none.
`Table.keep` then replaces the values.

## Another version of the script

When the author saves a change, `Table.adopt` gives a table the columns that its shapes have in the new script. The rows stay:

```blood
for c in things.adopt(mut script, mut next) { tell(c.message()) }
script = move next
```

| In the new script                | What happens to the table                                                                                                              |
| -------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------- |
| The field is the same            | It keeps its values.                                                                                                                   |
| It's gone, or its type is        | Its column is put aside. It comes back with the values it had if the field does.                                                       |
| It's new                         | Every row starts with what the script says: a function without parameters that gives a `Health` has its fields. Without one it's zero. |
| It was an `Int` and is a `Float` | It keeps its numbers.                                                                                                                  |
| Any other change of its type     | It starts over, like a new one. The old values are put aside.                                                                          |

What `adopt` gives back says what changed, for the author. Columns that are put aside get the same rows as the others, as long as
the host adds and drops rows with `push_from`, `append` and `drop_row`. Keep what `compute` gave before you call it.

## Speed

A function that only computes is turned into instructions that each do 256 rows, with no call at all: arithmetic, comparisons, `match` on
numbers and truth values, `mut` variables, records, what it asks the host for, and calls of other such functions, all of `std/float`
included. Anything else, like a loop or a list, is a call for each row. `Function.calls` says why (`it has a loop`), so a host can tell
the author.

Nanoseconds for one row, on one core of a cloud machine:

|                                               | 10,000 rows | 1,000,000 rows |
| --------------------------------------------- | ----------: | -------------: |
| `drift` above                                 |         3.1 |            7.1 |
| The same with a `match`, turning at the edges |         6.9 |            7.5 |
| A countdown of two `Int`s                     |         3.6 |            5.7 |
| A loop, so a call for each row                |         396 |            391 |

This makes no machine code while it runs, so it needs nothing from the system.

A Telos `Float` is always finite and an `Int` has no largest value. The instructions don't check that for each number. They notice that
it may have happened somewhere in the 256 rows, and then those rows are called one by one, which decides.

## Limits

- `Int32` and the other fixed-width types, text, lists and types with several cases can't be in a column.
- A script holds one machine, so two threads can't run functions of the same `Script`.
