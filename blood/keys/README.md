# The search for mixed up type arguments

A program can have several installations of one generic effect at once, such as `Place<Int>` and `Place<String>`. The runtime knows only names, so
the checker has to route every request to the right one. These tests write small programs that need both, and compare each with a twin that has
two effects without parameters, `PlaceInt` and `PlaceText`. There the name alone says who answers. They run with the rest of `blood test`, or
alone:

    blood test keys                          # about 40 seconds on 4 cores
    python3 -I tools/seeded_bugs.py keys     # that it finds the bugs in seeded/, about a minute each

## What is tried

Every nest of up to three installations out of 13 around one of 5 bodies, inside a `Place<Int>` and a `Place<String>` in either order: 11,900
programs. The checker has to accept each of them, and the interpreter has to give what the twin gives.

The installations are the two places, implementations that need one or both of them, with a `requires` clause and without, generic ones, one
that asks in its setup, one that asks in its setup and in its clause and adds that up, one without a name, and some that keep a callback. The
bodies ask directly, in a closure that a function made, and in functions with and without a clause.

## Not covered

Provision lists, `actor`, forwarding, completion clauses, canonical implementations and the other engines. Random programs with all of those
were compared in the same way when this was written, 60,000 of them, and a tenth also as machine code and as JavaScript. They aren't kept here.
The recorded programs of `golden/` have examples of each.
