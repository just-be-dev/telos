# The search for wrong error sets

A type parameter of a function can stand for errors, as `E` does in `fn f<A, E>(r: Result<A, Slow | E>) -> Result<A, E>`. These tests write
every small function of that kind and call it in every way, and compare what the checker says with a few lines of set arithmetic. They run
with the rest of `blood test`, or alone:

    blood test errors                          # everything here, about 20 seconds on 4 cores
    python3 -I tools/seeded_bugs.py errors     # that it finds the bugs in seeded/, about a minute each

## What is tried

Each function takes two results, or two callbacks that give them, and has two error parameters. Its signature has three error sets, each of
them any of `Gone`, `E` and `F` together: 512 signatures. It has one of 7 bodies, which propagate the errors, catch one or all of them, do so in
a closure or pass them on to another generic function.

| What | How many |
|---|---|
| functions that have to be accepted | 1,842 |
| functions whose signature leaves out an error, which have to be refused | 4,238 |
| calls whose type has to list exactly the errors that the arguments bring | 18,928, each directly and through a function without a signature |
| calls with an error that no parameter can take, which have to be refused | 10,544 |

A `match` on a call that leaves out an error it can really have has to be refused, and so does one that binds the rest of the errors to a
name, unless the type of that rest has them all.

## How it decides

`raised` says what a body fails with, and `chosen` which errors a call has for `E` and `F`. Neither shares anything with the checker. An error
that is passed for `Gone | E` and isn't `Gone` belongs to `E`. For `E | F` it belongs to both, which is more than needed and never too little.

## Not covered

Sets inside other types, a parameter of a callback that takes a result, functions that call themselves, and errors with fields.
`check/results_tests.blood` has examples of some of them.
