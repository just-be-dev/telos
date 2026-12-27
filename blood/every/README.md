# The search for functions that aren't for every type

A value of type `fn<A>(A) -> A` has to work for every `A` ([§5.10](../../spec/05b-generic-effects-and-rows.md#510-generic-function-types)). These
tests write small programs that pass one, and compare each with a twin where the function is declared with a type parameter and used by its name.
That part of the checker is much older. They run with the rest of `blood test`, or alone:

    blood test every                          # about 15 seconds on 4 cores
    python3 -I tools/seeded_bugs.py every     # that it finds the bugs in seeded/, about a minute each

## What is tried

11 types with 1 or 2 parameters, among them requests to an effect. 131 bodies for each, most of them wrong for most of the types, and 1 to 3 uses at
several types. The function gets to its use in 9 ways: as an argument, by name, in a `let`, a union, a record, a list and an option, from another
function, and through two of them. That's 17,700 programs. The checker has to accept those whose twin it accepts, and no others, and the interpreter
has to give what the twin gives. About 900 are accepted.

## Not covered

What only a value can do: a closure that keeps a value in a cell outside it, one that answers with what it captured, and what a function requires. A
declared function has no twin for those, so `check/generic_values_tests.blood` and the conformance cases `callables/generic-function-*` have examples.
