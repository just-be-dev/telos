# The search for `match` bugs

These tests ask the checker and the runtime about tens of thousands of small `match` expressions, and compare every answer with
what the spec says the `match` means. They run with the rest of `blood test`, or alone:

    blood test matches                          # everything here, about 90 seconds on 4 cores
    blood test matches -k random --seeds 8:100  # more random ones
    python3 -I tools/seeded_bugs.py matches     # that it finds the bugs in seeded/, about a minute each

They use Blood's own [`verify`](https://github.com/anomalyco/blood/tree/v0.0.20/pkg/verify) package, which tries every state of a
model or random input, and needs no solver. A clean run means that no bug showed within the limits below. It isn't a proof about
every `match`.

## What is checked

For a `match` on a value of a written type (`closed.blood`):

1. A verified `match` takes every value. If one gets through, that's a soundness bug.
2. `non-exhaustive` is reported exactly when the arms without a guard leave a value out (spec §2.3.4), and `unreachable` for the
   first arm that earlier arms without a guard shadow.
3. The runtime runs the arm that the spec says, for every value tried, and each arm alone takes the values it should.

For a `match` on a result whose errors are inferred (`open.blood`), the program is refused when a caller can pass an error that no
arm takes, and accepted when everything is covered. The value gets there in six ways: directly, through a function, in a tuple,
in a closure, after it met a known error, and through a recursive function.

## How it decides

`meaning.blood` says what a pattern matches in a few lines, and shares nothing with the checker or the runtime. It doesn't need a
solver, because a pattern can only compare an `Int` with constants and a `String` with literals, and looks a fixed number of
constructors deep and a fixed number of items into a list from each end. One value from each gap between the constants, one string that
no pattern names, one value past that depth and the lists up to the longest that any pattern tells apart stand for all the others. `meaning_tests.blood` compares that with many more values.

## What is tried

| Test | Matches |
|---|---|
| `closed_tests.blood` | every list of up to 3 or 4 arms over 17 small types: 18,985; and of up to 1, 2 or 4 arms over 4 types with lists in them: 6,821 |
| `closed_tests.blood` | 24,180 more on `List<List<Unit>>`, a 64th for each seed |
| `open_tests.blood` | every list of up to 3 arms (matched directly) or 2 (the other ways), for each set of errors a caller declares: 8,883 |
| `drawn_tests.blood` | 800 random ones of each kind, with up to 8 arms, alternatives, `as` and guards |

`closed_tests.blood` and `open_tests.blood` go through the lists shortest first, so the first bug they report is a short one. The
random ones are made smaller before they're reported, with a token that runs the same one again.

Records, effect operations in patterns and guards that perform effects aren't tried.

## Known

- When a result meets a known error before the match (`let s = c ? { r } ?? { Err(A) }`), a catch-all after `Err(A)` is called
  unreachable, though a caller may pass other errors. That's too strict, never unsound. The last test in `drawn_tests.blood` fails
  once it's fixed.
- The checker says that it leaves out patterns naming errors of a result inside a result, so those aren't compared.

## Seeded bugs

Each patch in `seeded/` puts one small bug into the checker or the runtime, and `tools/seeded_bugs.py` requires the tests to find it.
To add one, save the `git diff` of a small change as `seeded/mN-NAME.patch`, with `Found as: ` and what the tests say of it as its first line.
