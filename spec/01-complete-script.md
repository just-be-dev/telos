<!-- spec-nav:start -->
[Index](README.md) · Previous: [Front matter, title and conventions](00-introduction.md) · Next: [2. Values, blocks, and types](02-values-blocks-types.md)
<!-- spec-nav:end -->

## 1. A complete script

```telos
effect Counter =
    | Next -> Int

impl CountingFrom(start: Int) for Counter {
    mut current = start

    Next => {
        let value = current
        current = current + 1
        value
    }
}

fn pair() -> (Int, Int) {
    (Counter.Next, Counter.Next)
}

fn two_pairs() {
    (pair(), pair())
}

fn main() {
    two_pairs() given CountingFrom(10)
}
```

`main()` returns `((10, 11), (12, 13))`. Each evaluation of the nullary operation `Counter.Next` invokes the installed clause once. Both pairs share one counter. Calling `main` again creates a fresh counter.

| Function | Inferred contract |
| --- | --- |
| `pair` | `fn() -> (Int, Int) requires Counter` |
| `two_pairs` | `fn() -> ((Int, Int), (Int, Int)) requires Counter` |
| `main` | `fn() -> ((Int, Int), (Int, Int)) requires {}` |

Each call of `pair` gets the same implicit `Counter` implementation from `two_pairs`. The expression `two_pairs() given CountingFrom(10)` supplies that implementation for both calls. An earlier binding `let value = two_pairs()` would need its own counter at the binding site.

### 1.1 Checkout with interchangeable implementations

Prices are in cents. This example uses a fixed menu and a simulated wallet. No function needs an explicit requirement annotation.

```telos
effect Catalog =
    | Price(product: String) -> Int

effect Payments =
    | Charge(amount: Int) -> Bool

fn subtotal() -> Int {
    Catalog.Price("coffee") + Catalog.Price("muffin")
}

fn checkout(member: Bool) {
    let total = subtotal()
    let amount = match {
        member => total * 90 / 100
        _ => total
    }
    Payments.Charge(amount)
}

impl Cafe for Catalog {
    Price("coffee") => 500
    Price("muffin") => 300
    Price(_) => 0
}

impl Wallet(balance: Int) for Payments {
    mut remaining = balance
    Charge(amount) => {
        match {
            remaining >= amount => {
                remaining = remaining - amount
                true
            }
            _ => false
        }
    }
}

impl ExpectCharge(expected: Int) for Payments {
    Charge(amount) => amount == expected
}

fn main() {
    checkout(true) given { Cafe, Wallet(1000) }
}

fn test_member_discount() {
    checkout(true) given { Cafe, ExpectCharge(720) }
}
```

Both entry points return `true`. The compiler infers `fn() -> Int requires Catalog` for `subtotal` and `fn(Bool) -> Bool requires { Catalog, Payments }` for `checkout`. Removing the wallet leaves `Payments` unresolved in `main`. A host supplying no payments implementation must reject that entry point.


<!-- spec-nav:start -->
[Index](README.md) · Previous: [Front matter, title and conventions](00-introduction.md) · Next: [2. Values, blocks, and types](02-values-blocks-types.md)
<!-- spec-nav:end -->
