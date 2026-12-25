# Integers: where the port departs from Rust on purpose

Bugs of the Rust implementation at `1d77ff5` found while porting the fixed-width integers (spec §2.3.9), corrected here. Each
has a test; the programs below are the smallest that show it.

## An arithmetic operator in a label arm has one width for all members

    type Event = Small(UInt8) | Big(Int)
    fn double(value: Event) -> String {
        match value { [k](n) => { let twice = n + n
            "{k}({twice})" } }
    }
    fn main() { double(Big(300)) }

Rust: `integer-overflow`, "The result 600 does not fit UInt8". The checker copies the body once per member and records an operator's
width by its span, which the copies share, so the width checked last applies to all of them. Here the copies of an operator get spans
of their own when their types differ (`MemberExpansion.separate_widths` in `check/integers.blood`), as calls in such copies already
have. The artifact then differs from Rust's, and the Rust runtime runs it correctly too. When all copies have one type the bytes are Rust's.

Tests: `check/integers_tests.blood`, `cli/run_tests.blood`.

## An effect named like a library type is taken for it

    effect Int8 = from(x: Int) -> Int
    impl H for Int8 { from(x) => x + 100 }
    fn main() -> Int { Int8.from(1) given H }

Rust: `1`, because the runtime turns `Int8.from` into the conversion, although the checker resolved it to the effect. `List.length`,
`Range.by` and `String.scalars` have the same fault; `Effect` and `Task` are handled. The ownership pass also takes a request of
such an effect for a library function that retains nothing, so a closure over a `mut` binding escapes through it unreported. Here a declared
effect hides the library's name in both places (`lower_member` in `runtime/lower.blood`, `Analyzer.call` in `check/capture.blood`).

Tests: `cli/run_tests.blood`, `check/integers_tests.blood`.

## Host answers to an effect written in a machine are not checked against their type

    machine Reg {
        effect = Get -> UInt8
        ...
    }
    fn get() requires Reg { Reg.Get }

Rust: the host may answer 300, or a string. telos-embed follows declarations only for an `effect` declaration, and the runtime's
own check knows no fixed-width type, no `BigInt` and nothing inside options, results and unions. Here such an effect is checked like any other
(`Types.of` in `runtime/host.blood`).

Test: `cli/run_tests.blood`.

## A list passed to a generic function does not type its later literals

    fn f(x: UInt8) { List.length([x, 10]) }

Rust: "List item: expected UInt8, found Int", while `let xs = [x, 10]` is accepted. The undecided item type of the parameter `List<T>`
replaces the first item's as the expected type. Here an undecided one is ignored. Where
a later item does not fit the first, the message then names the literal or operand instead of the list item.

Test: `check/integers_tests.blood`.

## An expected type reaches a literal inside a larger argument

    fn f() -> List<UInt8>? { Some([5]) }

Rust: "expected UInt8, found Int". The expected type reaches a literal argument of a generic function or constructor, not a literal
inside a larger argument. Here it reaches both.

Test: `check/integers_tests.blood`.
