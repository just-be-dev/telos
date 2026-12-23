# Results: where the port departs from Rust on purpose

Programs: `programs/result-codec.telos`. Tests: `check/results_tests.blood`.

## An implementation for a `Result` is found by the members of its error set

    error Missing(id: Int)
    effect Show<T> = show(value: T) -> String
    impl Show<Result<Int, Missing>> { show(r) => "r" }
    fn f(r: Result<Int, Missing>) -> String requires {} { Show.show(r) }

Rust: "f requires Show outside its declared requirements". The implementation is accepted and never chosen, because the checker
compares error sets by where they were written. A declared requirement for a result is missed in the same way ("No declared key
matches"). Here two closed sets with the same members are one type (`Store.same_row` in `check/evidence_types.blood`). An inferred
set that no signature of its group mentions is closed before it selects an implementation.

Of the 1,138 programs of the repository this changes one, `check/corners/uncovered-error-keys.telos`: its messages name what the
implementation needs instead of the implementation.

## Implementations over constructors range over results (issue 59)

`impl<k, T, R> Codec<{ [k](T), ..R }>` also covers `Result<A, E>`, with the cases `Err` and `Ok`. The payload of `Err` is again such a
type, with a case for each error (spec §5.6.3; `check/lift_results.blood`). As JSON that is `{"Ok": 1}` and `{"Err": {"Missing": 7}}`. So `std/codec`, `std/equal` and `std/display` cover results with no change to `std/`, and
`std/protocol` describes operations that can fail. Rust refuses these programs, or leaves the requirement to the host.

The checker asks for the error sets a program needs and then checks again, so a program that Rust accepts without such a request
keeps its artifact byte for byte. `check/corners/member-no-closed-prerequisite-order.telos` is rejected by both, here with the errors
inside the derived implementation.

A label arm `[k](payload)` over a result has the same cases, `Err` and `Ok`, and one over the payload of `Err` has the errors. Rust: "A label arm needs a known tagged union or effect interface".
A function that leaves the matched type to its callers (`fn f(value) { match value { [k](x) => ... } }`) still takes no result.
