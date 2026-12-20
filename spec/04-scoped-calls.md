<!-- spec-nav:start -->
[Index](README.md) · Previous: [3. Direct calls and delayed work](03-direct-calls.md) · Next: [5. Effect declarations and requirements (5.1–5.5)](05a-effect-declarations.md)
<!-- spec-nav:end -->

## 4. Scoped calls

A scoped call takes a callback as an ordinary argument. The callee controls when and how often it invokes the callback.

```telos
let doubled = List.map([1, 2], fn(x) {
    x * 2
})
let n = Counter.Next given counting_from(10)
```

The first expression calls a function with a callback and returns `[2, 4]`. The second supplies a counter for one operation and yields `10`. Only the explicit callback establishes a fresh return target (§2.2).

### 4.1 Returning and propagating results

Passing a callback adds no propagation. A fallible call returns its full outcome. Apply `!` to the answer to propagate one failure layer, or inspect it directly.

```telos
let attempt = fn() {
    Http.Get(url) <- timeout(5.seconds)
}
let outcome = retry(3, attempt)
```

Writing `retry(3, attempt)!` propagates a final failure after retries finish.

### 4.2 Resource lifetime

```telos
let header = File.open(path, fn(file) {
    file.ReadLine!
})!
validate(header)!
```

Opening failure skips the callback. Once acquired, the file is closed on every exit (§7.1). The outer `!` propagates a failure reported by the wrapper after cleanup. Validation runs outside the file scope. Move it inside the block if it needs the open file.


<!-- spec-nav:start -->
[Index](README.md) · Previous: [3. Direct calls and delayed work](03-direct-calls.md) · Next: [5. Effect declarations and requirements (5.1–5.5)](05a-effect-declarations.md)
<!-- spec-nav:end -->
