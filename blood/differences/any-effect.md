# One implementation for any effect: a form Rust did not have

Program: `programs/every-effect.telos`. Tests: `check/any_effect_tests.blood`, `syntax/any_effect_tests.blood`. Spec: §5.6.8.

    impl logged<F>() for F requires { Log, F } {
        [k](args) => {
            Log.say(k)
            Effect.perform(Effect<F>.[k](args))
        }
    }
    fn f() { Visits.Count given logged<Visits>() }

Rust refused both parts: the clause with a syntax error, since `[k]` starts a list, and the use as a comparison of `logged` with `Visits`.

`std/trace` and `std/cache` use the form. `std/remote` has `send` and `receive` and no `remote<F>()`. It could not while Rust still checked `std/`;
nothing stops it now.

## How it works

The parser keeps the clause as an ordinary one whose operation is spelled `[k]`, and `logged<Visits>` as a type path whose name is a value. No
node was added to the tree or the artifact.

`check/lift_any_effect.blood` runs before member rows are expanded. It takes such implementations out of the program. For each effect a use
names it adds a copy called `logged<Visits>`, with one ordinary clause for each operation. The checker, the artifact and the runtime see only
those copies, so nothing after this step knows of the form, and a program without it is untouched.

## Not covered

- A function's own effect parameter in the brackets: "its clauses are made from the operations, and those of the type parameter F are not
  known here".
- An implementation that is never used is not checked beyond its shape, like a structural implementation with no members to range over.
- Passing the requests of an effect with type arguments on to an outer implementation, as in `logged<Reader<String>>()`. That is a limit of every
  implementation today, written out or not: "this prototype routes the evidence of a generic effect only to functions and canonical
  implementations". `remote<Reader<String>>()` works, since it performs only `Wire`.
