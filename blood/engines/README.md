# The search for differences between the three engines

Three engines run Telos's register code (`runtime/bytecode.blood`): `fast`, the interpreter's loop, `step`, which gets what `fast` leaves,
and the machine code of `jit/`. These tests compare them on single instructions and on tiny programs. They're part of `blood test`, or run alone:

    blood test engines                          # about 10 s on 4 cores
    python3 -I tools/seeded_bugs.py engines     # that it finds the bugs in seeded/, about a minute each

`cli/jitcheck.blood` does the same for whole programs with random arguments.

## What is checked

1. **Arithmetic** (`exact.blood`). When a shortcut of `fast` for small integers says that it did the work, the result is the exact one of spec
   §2.3.9 and a small word. It never takes a word that isn't a small integer. The exact side knows only the spec and uses integers that trap
   or grow.
2. **Every instruction alone** (`states.blood`). The three engines give the same registers, the same objects, the same value or error, the
   same defect at the same place, and count the same steps.
3. **What `fast` leaves**. It leaves an instruction with nothing of it done, whether to `step`, for more heap, for a step or for a frame,
   and the room that it asks for is enough. Each of the 256 numbers is an instruction that `fast` or `step` knows, or that neither does.
   `for_fast` in `step.blood` names exactly those that `step` lacks, and `fast` never leaves one of them.
4. **Tiny programs** (`chains.blood`). Machine code uses what it learnt from one instruction in the next. So it's compared with the
   interpreter on every program of up to three instructions, with jumps to every place, paused after a few steps.

## How it decides

`step` alone isn't an engine: it lacks 23 instructions, and has twelve more only for the operands that `fast` refuses. `slow.blood` adds
those, written from the comments in `bytecode.blood`. Its first test runs 60 whole programs that way and compares them with the
interpreter, steps included. Two machines are compared by `rt.difference` (`jit/compare.blood`). After each instruction comes one that may read any
register, so no register escapes the comparison.

`instructions.telos` has every instruction that a verified program can hold. Each becomes a unit of its own, and its registers
get values of every kind: small and big integers at the edges, texts, lists and records with and without an edit token, errors,
functions, and what has the wrong type.

## What is tried

| Test | Tried |
|---|---|
| operators, both operands next to 0 or a power of two | 343,396 pairs |
| functions of `Int8` and `UInt8` | all values: 131,072 pairs, and 73 counts for a shift |
| functions of the other types | the same edges, all counts from -3 to 69 |
| each instruction | 588 cases, 978,484 states |
| each program of one or two instructions, out of 60 with their jumps | 13,272, from 20 to 80 states of 576 |
| each program of three | 1,317,006, from 20 states |
| programs of 4 to 9 instructions | 4,000 random ones |

`blood test` runs a 16th of the states and a 128th of the programs of three instructions. The rest take more seeds:

    BLOOD_TEST_TIMEOUT_MS=600000 blood test engines -k "three engines" --seeds 0:128 --release
    BLOOD_TEST_TIMEOUT_MS=600000 blood test engines -k "three instructions" --seeds 0:1024 --release
    BLOOD_TEST_TIMEOUT_MS=600000 blood test engines -k "longer programs" --seeds 0:2000 --release

A smaller set of these passed on 24 December 2026, in about 1, 5 and 7 minutes, and the first once more on 30 December 2026.

Only the row of `Int8` and `UInt8` covers all inputs. For 64 bits this is a search, not a proof: Blood 0.0.20 has no prover for all inputs of a function.

## Not tried

- Instructions that need more than registers around them (requests, handlers, `given`, resumptions) are compared only in whole programs.
- A clause or the body of a `given` as the frame of a single instruction.
- A collection in the middle, and arm64 on a computer that isn't one. There, and where no machine code can run, these tests compare the interpreter with itself.
- An operand that the compiler rules out, such as a box where a box has to be.

## Found

- Machine code compared two `error` values as constants, where reading one has to fail (§8.1).
- Machine code left a pattern with a field past the sixth to `step`, which looked for another name. The program ended with a defect.
- A jump back after a comparison of texts paused a run in the interpreter, and not in machine code.
- A function that failed in the place of a `given`'s body counted two steps too many in machine code, so a run in slices paused earlier.

All four are fixed, with a test in `cli/jitcheck_tests.blood`.
