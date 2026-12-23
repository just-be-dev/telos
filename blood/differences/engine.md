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
