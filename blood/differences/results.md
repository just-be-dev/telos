# Implementations for a `Result`

Programs: `programs/result-codec.telos`. Tests: `check/results_tests.blood`.

## An implementation for a `Result` is found by the members of its error set

    error Missing(id: Int)
    effect Show<T> = show(value: T) -> String
    impl Show<Result<Int, Missing>> { show(r) => "r" }
    fn f(r: Result<Int, Missing>) -> String requires {} { Show.show(r) }

Two closed sets with the same members are one type, wherever they were written (`Store.same_row` in `check/evidence_types.blood`). So
`f` finds the implementation, and a declared requirement for a result is met in the same way. An inferred set that no signature of its group
mentions is closed before it selects an implementation.

## Implementations over constructors range over results (issue 59)

`impl<k, T, R> Codec<{ [k](T), ..R }>` also covers `Result<A, E>`, with the cases `Err` and `Ok`. The payload of `Err` is again such a
type, with a case for each error (spec §5.6.3; `check/lift_results.blood`). As JSON that is `{"Ok": 1}` and `{"Err": {"Missing": 7}}`. So `std/codec`, `std/equal` and `std/display` cover results with no change to `std/`, and
`std/protocol` describes operations that can fail.

The checker asks for the error sets a program needs and then checks again.

A label arm `[k](payload)` over a result has the same cases, `Err` and `Ok`, and one over the payload of `Err` has the errors.
A function that leaves the matched type to its callers (`fn f(value) { match value { [k](x) => ... } }`) takes no result.
