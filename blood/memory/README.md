# The search for runs that a memory limit ends wrongly

A host can say how much memory a run may use ([docs](../../docs/embedding.md#a-memory-limit), `runtime/limit.blood`). These tests run small
programs with limits just above, at and below what each needs, in the interpreter and in machine code. They run with the rest of
`blood test`, or alone:

    blood test memory --release                     # about 20 s on 4 cores
    blood test memory --release --seeds 0:128       # every program
    python3 -I tools/seeded_bugs.py memory          # that it finds the bugs in seeded/, about a minute each

## What is checked

1. **A run that fits isn't ended.** With a limit of at least what the program needs, it gives the same value as without one.
2. **A run that doesn't fit is.** What a run has in use never gets past its limit and the eighth on top that garbage may take.
3. **The process stays near the limit.** What the machine really has, both halves of its heap and every text and integer, is at most
   three times that at every pause. What it's charged for is never past the limit and that eighth.
4. **A pause is invisible.** Paused after every 97 steps, a program ends or doesn't, and collects as often, as without a pause.
5. **The machine is as good as before.** After all that, the program gives its value again in the same machine.

## How it decides

What a program needs comes from running it another way: a collection before every step, no room for lists to grow in, and nothing
over the limit for garbage. The least limit that lets it finish like that, to within 2 KiB, is what it needs. What it has in use is
counted after each of those collections, without a limit. That's the same machine, so a kind of value that is never charged would
escape 1 and 2. The third check, which adds up the real vectors and tasks, is there for that.

`language.blood` has two kinds of program, each with three statements that run three times:

- **values**: 15 statements that double, map, fill, copy, grow and drop lists, texts and big integers, and print them.
- **control**: 11 with recursion, closures that hold closures, tasks, tasks in tasks, an implementation with a growing state, and errors that carry
  texts.

`attacks_tests.blood` has programs that take all they can get, each in its own way: a text that doubles, a list of 16 million items at once,
endless recursion, ten million tasks, a value of sixty words that is `2^60` when it's printed. All end at 100 kB and at 4 MB.
`embed/limit_tests.blood` has what the host sees, and `runtime/limit_tests.blood` holds what tables are charged against their real size.

## Not checked

- Other programs. A new builtin that makes something large and doesn't ask first gets past all of this.
- Memory that the allocator keeps, or can't use between two vectors.
- How long a run takes to reach its limit.
