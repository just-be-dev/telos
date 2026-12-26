# The search for lists that change under another name

`xs = [..xs, x]` puts `x` into the list that `xs` already has, where nothing else refers to it. Lists are values (spec §5.3.1), so nobody may see that.
These tests run thousands of tiny programs that grow lists and let other names have them, in the interpreter and in machine code, and compare each with
what it means when every list is copied. They run with the rest of `blood test`, or alone:

    blood test growing                          # about 40 s on 4 cores
    python3 -I tools/seeded_bugs.py growing     # that it finds the bugs in seeded/, about a minute each

## What is checked

1. **The value.** No name sees a change made through another. That covers the new items reading, handing out or changing the same binding
   (`a = [..a, { a[0] = 7  8 }]`).
2. **The heap** (`heap_fault`). After a program the heap is still a row of whole objects, room to grow stands only right after a list, and everything
   that the value refers to is such an object. Writing past the room would break the row, since the next object's header would be gone.
3. **The cost.** Adding 20,000 items one by one to a binding, a record's field, a closure's binding and a list in a list takes at most 20 words
   of heap for each. Copying would take 10,000. A collection keeps half of the room, so growing through many of them stays as cheap, and lists
   that are let go don't pile up. Neither a call that is over nor a task that waited keeps one alive.
4. **The limit.** A list never gets room past the run's `max_list_items`, so taking the room can't get around the limit.

Every fourth program also runs in machine code with a pause every 5 steps, in the interpreter with a pause and a collection after every step, and written so
that no list grows in its place.

## How it decides

`language.blood` has five kinds of program: a binding and another that takes its list, lists in a list, a list in a record, a binding that closures
change, and a binding of the function around the body of a `given`. Each has 7 to 16 statements. Beside the text of a statement stands what it does to plain
Blood vectors, which copies every list whole. That's the spec's meaning, and it shares no code with the runtime.

## What is tried

| Test | Tried |
|---|---|
| every program of three statements, or four in a `given` | 12,150 |
| every program of one more | 152,376, a 200th for each seed from 8 on |
| programs of 8 to 23 statements | 250 random ones for each seed |

A program's shorter forms are the starts of the longer ones, so they aren't counted. `blood test` runs the first row and 2,000 of the last. The rest take more seeds:

    BLOOD_TEST_TIMEOUT_MS=600000 blood test growing --seeds 8:200 --release

## Not tried

- Lists of anything but `Int` and lists of `Int`. The machine moves words and never looks at what they are.
- A path with more than one step (`a.b[0].c = [..a.b[0].c, x]`): ordinary tests in `runtime/engine_tests.blood` have some.
- Tasks. A `mut` binding can't be shared by two of them.
- arm64 on a computer that isn't one. The tests whose names say "machine code" run on arm64 in CI.

## Seeded bugs

Each patch in `seeded/` puts one small bug into the runtime, the compiler or the machine code, as in [`matches`](../matches/README.md#seeded-bugs).
