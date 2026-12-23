# Where the engine differs from Rust's

## `?` in the body of a `given`

Rust's engines leave the function without restoring the handler context of the body, so the caller's next
request goes to the installation that has just ended:

    effect Counter =
        | Next -> Int
    impl counting_from(start: Int) for Counter {
        mut current = start
        Next => {
            current = current + 1
            current
        }
    }
    fn half(n: Int) -> Int? { n % 2 == 0 ? { Some(n / 2) } ?? { None } }
    fn opt(n: Int) -> Int? requires Counter {
        let a = {
            let x = half(n)?
            x + Counter.Next
        } given counting_from(10)
        Some(a + Counter.Next)
    }
    fn main() { (opt(4), opt(3), Counter.Next) given counting_from(100) }

- Rust: `Installation of counting_from is no longer active`, at the last `Counter.Next`.
- Blood: `(Some(114), None, 102)`. `?` leaves the body as `return` does, which ends its installation and restores
  the context around it.

Test: "leaving a given body ends its installation" in `runtime/engine_tests.blood`.

## Where a limit on frames or scopes stops a run

A result never depends on it, but with `max_frames` or `max_scopes` set to a few, one engine can finish a program
that the other stops. Rust's two engines differ from each other in the same way (`fast_path.rs`,
`the_frame_limit_bounds_both_engines` and `agree_limited`), so there is no one count to match.

- Frames. A call takes one frame in both: a function that calls itself reaches 2,097,151 levels under the default limit in
  each. Where Rust falls back to its tree walker, unfinished expressions take frames too, which Blood does not have.
- Scopes. Blood counts the closures and shared variables that a run holds, Rust also the scopes of code it runs as
  a tree. Blood counts at a collection, which a low limit brings forward.

The least limit under which a program finishes, for `main` without a host, on 70 programs of the Rust tests, 30 of
`gen-state.py` (at d20b3f1) and 15 of `gen-tasks.py`, leaving out those that need more than 2,000:

| Limit | Programs | The same | Blood needs less | Blood needs more |
|---|---|---|---|---|
| frames | 113 | 78 | 34, by 11 at most | 1, by 1 |
| scopes | 115 | 88 | 24, by 6 at most | 3, by 2 at most |

Test: "a limit on scopes counts the closures a run holds" and "tail calls take no frames" in
`runtime/engine_tests.blood`.
