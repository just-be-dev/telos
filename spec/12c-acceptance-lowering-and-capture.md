<!-- spec-nav:start -->
[Index](README.md) · Previous: [12.1–12.3 Durability, determinism, cross-target](12b-acceptance-durability-determinism-targets.md) · Next: [12.7–12.9 Implementation resolution, optionality, completion modes](12d-acceptance-resolution-and-completion.md)
<!-- spec-nav:end -->

### 12.4 Continuation IR and handler control examples

The non-tail handler resumes the body with `10` and adds one to the resumed answer (§7).

```telos
effect Choose =
    | Value -> Int

impl AddOne for Choose {
    Value, resume => {
        let answer = resume(10)
        answer + 1
    }
}

fn main() -> Int {
    (Choose.Value * 2) given AddOne
}
```

| Scenario | Expected outcome |
| --- | --- |
| Visit a loop continuation repeatedly | Accept matching block arguments. No affine handle is consumed by the back edge itself. |
| Store a static destination in an ordinary record | Reject. A label is not a value. |
| Run the non-tail handler above | The resumed body yields `20` to the clause and the complete expression yields `21`. A result of `20` skipped the rest of the clause. |
| Replace the body with `(Choose.Value) + (Choose.Value)` | Reinstall the handler after each resume. Two distinct captures yield `22` after both clauses add one. |
| Discard a continuation that owns an open resource | Run its cleanup once before the discard destination, even when cleanup suspends. |
| Merge a consumed path and a live path, then resume unconditionally | Reject the use after a possible move. |
| Lower `let r = (require_user(id))` using split result edges | Both branches preserve the original first-class result. |
| Forward a failure across a resource scope | Cleanup precedes the caller's error destination. |
| Inline a locally handled operation and erase its public row | Retain any still-required capture and suspension metadata. |
| Use an integer body, a string answer and a completion clause that formats the integer | The resumed clause receives a string once. Its own answer bypasses normal completion. |

### 12.5 Handler environments and evidence passing

These checks apply to every backend and optimization, including evidence passing and direct calls. All must preserve the source behavior of §§3.4 and 6.1.

In the nested defaults program, the outer `D` answers `1`. The clause for `C` asks the default `D` and resumes with that number. Another `D` answering `2` is installed inside the body of `C`.

```telos
effect D =
    | Read -> Int

effect C =
    | Read -> Int

impl FixedD(value: Int) for D {
    Read => value
}

impl ReadDThroughC for C {
    Read => D.Read
}

fn main() -> (Int, Int) {
    (({
        let from_clause = C.Read
        (from_clause, D.Read)
    } given FixedD(2)) given ReadDThroughC) given FixedD(1)
}
```

| Scenario | Expected outcome |
| --- | --- |
| Use one explicit argument and one default for the same interface | The references may alias or select distinct installations. |
| Return a closure that refers only to the default interface | Resolve the new default on invocation. |
| Run the nested defaults program above | The result is `(1, 2)` before and after optimization. The clause runs outside the `C` installation and sees the outer `D`. Resumption restores the inner `D`. Running the clause under the caller's current defaults would give `(2, 2)`. |
| Exit an outer operation while an inner clause owns an abandoned path | Clean the nested path exactly once. |
| Retain an operation argument borrowed from a discarded continuation | Reject the escaping borrow. |
| Share a parent prompt directly with a child | Reject the cross-fiber control transfer. |

### 12.6 Capture tracking and derived constraints

| Scenario | Expected outcome |
| --- | --- |
| Return `make_reader(db)` to the owner of `db` | Accept within that instance's lifetime. |
| Return the entire `bundle` from §6.4.1 | Reject the path through `reader` to the local database. |
| Project `bundle.count` instead | Allow the owned integer to leave the scope. |
| Invoke a capture-free cursor factory against a local default | Associate the cursor with that installation. Reject escape of the cursor. |
| Pass a borrowed capability through generic identity | Preserve its original lifetime and symbolic identity. |
| Choose between two instances at different depths | Validate against both possible roots, preserving aliases of the selected binding. |
| Store a borrow through an alias of a promoted cell | Reject when the cell can outlive the borrow. |
| Store what a callback returned, or give it to a handler or a resolver | Reject when it retains something that ends before the destination. Allow plain data. |
| Hide a cursor in a diagnostic cause | Check the retained root at the error boundary. |
| Fork a capture-free callback requiring a fiber-local default | Reject that invocation even though the closure is capture-free. |
| Compare `adder(1)` and `adder(2)` at argument 10 | Produce 11 and 12. A code-only cache key is insufficient. |
| Retain cleanup for an ephemeral handle with no future script reads | Require recovery evidence for direct snapshots. |
| Evaluate `divide(6, 0)` in §5.4 | Accept as pure and fallible. The returned result is `Err(DivisionByZero)`. |
| Compare two fresh occurrences of the same error with equal comparable payloads | Ordinary comparison sees equal results. Diagnostic access may distinguish the occurrences. |
| Inspect a trace from a function declaring no requirements | Reject unless the diagnostic requirement is safely discharged. |
| Check a function polymorphic in an unknown effect row | Withhold the purity guarantee until the row is proven empty. |
| Transfer an otherwise transferable affine value once, then reuse it at the source | Reject the second use. |
| Import an effect-free closure retaining a database outside the host's grants | Reject the import even if its invocation row is empty. |
| Replay a reconstructible intermediate with no snapshot codec | Permit replay if the host contracts hold. Require a codec to snapshot it while live. |


<!-- spec-nav:start -->
[Index](README.md) · Previous: [12.1–12.3 Durability, determinism, cross-target](12b-acceptance-durability-determinism-targets.md) · Next: [12.7–12.9 Implementation resolution, optionality, completion modes](12d-acceptance-resolution-and-completion.md)
<!-- spec-nav:end -->
