<!-- spec-nav:start -->
[Index](README.md) · Previous: [10. Embedding contract](10a-embedding-contract.md) · Next: [11.5–11.6 Modules and dynamic loading](11b-modules.md)
<!-- spec-nav:end -->

## 11. Library and DSL boundary

**Core.** Ordinary functions, closures and handlers provide the initial tools for embedded DSLs. Custom grammars are deferred.

```telos
fn settings() {
    window("Settings", fn {
        column(fn {
            text("Preferences")
            button("Save", fn {
                save()
            })
        })
    })
}
```

Here `window` and `column` decide when to invoke their body. `button` receives a callback that may run later. If the callback requires an effect, its invoker must provide that effect. A stored callback cannot retain a borrowed resource past its scope.

Candidate libraries include schedules, retries, timeouts, tracing, queues, streams and dependency composition. None requires a dedicated keyword in this draft.

### 11.1 Testing with scoped implementations

**Core library design.** A test is an ordinary function or closure. The runner supplies an isolated scope and installs implementations through scoped calls. A mock is a scoped `impl` that answers operations and checks expectations. The same scoping, effect selection, typed errors, cancellation and capture rules apply in tests and production. No testing keyword or global replacement of module bindings is needed.

**Core.** In an isolated test, every externally observable request and output within the harness contract must be accounted for. Unexpected operations on a strict mock fail at the call. An unmet expectation fails at scope exit. Expected errors remain typed results. Unexpected failures, including child failures during teardown, fail the test. Run cleanup even after a failed assertion and preserve the original failure as primary. Record the triggering step and outstanding obligations where possible.

The bundled `std/test` is a runner with assertions and snapshots. `std/property` draws a test's inputs from a seed, shrinks a failing input to a small one, and reports a search that discarded too many inputs as inconclusive.


<!-- spec-nav:start -->
[Index](README.md) · Previous: [10. Embedding contract](10a-embedding-contract.md) · Next: [11.5–11.6 Modules and dynamic loading](11b-modules.md)
<!-- spec-nav:end -->
