# Integers where a width is easily lost

The fixed-width integers are in spec §2.3.9. Each case here has a test, and the programs are the smallest that show it.

## An arithmetic operator in a label arm has the width of its member

    type Event = Small(UInt8) | Big(Int)
    fn double(value: Event) -> String {
        match value { [k](n) => { let twice = n + n
            "{k}({twice})" } }
    }
    fn main() { double(Big(300)) }

The checker copies the body once per member and records an operator's width by its span, which the copies share. So the copies of an
operator get spans of their own when their types differ (`MemberExpansion.separate_widths` in `check/integers.blood`), as calls in such
copies do.

Tests: `check/integers_tests.blood`, `cli/run_tests.blood`.

## An effect named like a library type hides it

    effect Int8 = from(x: Int) -> Int
    impl H for Int8 { from(x) => x + 100 }
    fn main() -> Int { Int8.from(1) given H }

This gives 101, and `List.length`, `Range.by` and `String.scalars` go the same way. The effect hides the library's name in the runtime and
in the ownership pass (`lower_member` in `runtime/lower.blood`, `Analyzer.call` in `check/capture.blood`), which otherwise would take the
request for a library function that retains nothing.

Tests: `cli/run_tests.blood`, `check/integers_tests.blood`.

## Host answers to an effect written in a machine are checked against their type

    machine Reg {
        effect = Get -> UInt8
        ...
    }
    fn get() requires Reg { Reg.Get }

The host can't answer 300, or a string, as for any other effect (`Types.of` in `runtime/host.blood`).

Test: `cli/run_tests.blood`.

## A list passed to a generic function types its later literals

    fn f(x: UInt8) { List.length([x, 10]) }

The undecided item type of the parameter `List<T>` doesn't replace the first item's as the expected type. Where a later item does not fit
the first, the message names the literal or operand and not the list item.

Test: `check/integers_tests.blood`.

## An expected type reaches a literal inside a larger argument

    fn f() -> List<UInt8>? { Some([5]) }

It reaches a literal argument of a generic function or constructor, and one inside a larger argument too.

Test: `check/integers_tests.blood`.
