<!-- spec-nav:start -->
[Index](README.md) · Previous: [12.25–12.28 Operation constructors, direct calls, state machines, alias patterns](12i-acceptance-patterns-machines-aliases.md) · Next: [12.30 Integer types](12k-acceptance-integers.md)
<!-- spec-nav:end -->

### 12.29 Modules and dynamic loading

Use the modules and contracts of §§11.5–11.6. The following fixture exercises the
effect without filesystem access or a native loader.

```telos
impl Fixture for Module<Plugin> {
    Load("echo") => { name: "echo", transform: fn(s) {
        s
    } }
    Load(path) => LoadError(path, "missing")
}

fn check() {
    apply("echo", "hello") given Fixture
}
```

| Case | Expected behavior |
| --- | --- |
| Call the static counter example twice | Each call returns `(10, 11)`. No setup occurs at import. |
| Re-export `Counter` and import it under another qualifier | One installation satisfies requests through both paths. |
| Import a private member, collide two local names, form a cycle or use a wildcard | Reject during static checking. |
| Import `https://example.com/geo.telos?v=2` as `geo`, or `"my shapes/circle"` | Ask the host for that exact text. |
| Import `geo@1.2` or `web/match` without `as` or a list | Reject, and ask for an `as`. |
| `import std`, then `std.list.map` and `std.json.Json` | The same functions and types as through `import std/list` and `import std/json`. No other standard module is loaded. |
| Construct or destructure another module's opaque `UserId` | Reject. Passing a value from its public factory succeeds. |
| Bind an installer expression at module scope, then try a top-level database call or mutable cell | Accept the installer only. It registers no canonical implementation. |
| Write `let gate = Machine<Gate>(Locked) fn(state, request) { ... }` at module scope, and install `gate` twice | Accept it. Each `given` starts in `Locked`. |
| Write `let a = [b, 2]` above `let b = 1` at module scope | Accept it: `a` is `[1, 2]`. |
| Write `let a = b` and `let b = a`, or `let a = [a]`, at module scope | Reject the cycle, naming the way round it. |
| Write `let a = f()`, `1 + 2`, `"{b}"`, `[..b]`, `b.x`, `{ 1 }` or `Clock.Now` at module scope | Reject it at the first part to work out, and say to write a function. |
| Write `mut a = 1` or `let (a, b) = (1, 2)` at module scope | Reject it. |
| Use `let none = None` as an `Option<Int>` and as an `Option<String>` | Accept both. |
| Import a `pub let`, and one that isn't `pub` | Accept the first. Reject the second as private. |
| Reverse imports of overlapping canonical implementations | Reject both orders under §5.6. |
| Import a module with a canonical implementation whose effect and type both belong to other modules | Reject the declaration (§5.6.3), also behind another import. A named one is accepted. |
| Declare a canonical `Clock` in the main file beside the one in `clock` | The main file's answers in every module, also inside a function that declares `requires {}`. Compiled programs and recorded runs keep it. |
| Declare a canonical `Show<Int>` in the main file beside the one in `show` | Reject the main file's. |
| Declare `Equal<Ticket>` in the main file for an opaque `Ticket` whose module has none (§2.3.11) | Every `==` on a `Ticket` asks it, in `Ticket`'s module too. |
| Add an `Equal<Ticket>` to `Ticket`'s module as well | Reject the main file's, naming the module and saying to delete the main file's. |
| Declare `Equal<Point>` in the main file for a transparent `Point(Int, Int)` | Reject it: `Point` has the one derived from its shape. |
| Require `Host` in that `Clock` when an imported function that uses `Clock` declares `requires {}` | Reject it at the main file's declaration. |
| Import a module that replaces `Clock` | Reject the import's implementation. Run as the main file, the module is accepted. |
| Call `count([1, 2])` without importing `std/iterate`, then with `import std/iterate {count}` | Reject the first as an unknown name. Return `2` for the second. |
| `for (i, x) in enumerate(take(Naturals, 2))` with `std/iterate` imported and an infinite user source `Naturals` | Visit `(0, 0)` and `(1, 1)`; request no item of `Naturals` past the second. |
| Pass a function that requires `Counter` to `std/iterate`'s `map` | Store the function without requiring `Counter`. Require `Counter` at traversal, and reject a pure consumer that supplies no handler. |
| Evaluate `check()` and then `apply("absent", "hello") given Fixture` | Return `Ok("hello")` and `Err(LoadError("absent", "missing"))`. Neither call needs a host loader. |
| Call `apply` at a closed entry with no loader | Report the missing `Module<Plugin>` even for a literal path. |
| Load a record with extra exports, then one missing `transform` | Project the first. Return a load error for the second before invoking any plugin code. |
| Supply a transform requiring network access or retaining a forbidden handle | Reject the load even if the field names match. |
| Load an installer for an unrelated effect also named `Counter` | Fail the nominal identity check. |
| Run `sample` with a logging installer | Fail the original contract. With the wider contract in §11.6, require a logger at installation. |
| Load a plugin with private canonical choices | Preserve caller selections before and after loading. Reject conflicting shared evidence. |
| Replace a plugin at its path between recording and replay | Recover the pinned version or stop recovery. A recorded missing-module failure stays a failure. |

<!-- spec-nav:start -->
[Index](README.md) · Previous: [12.25–12.28 Operation constructors, direct calls, state machines, alias patterns](12i-acceptance-patterns-machines-aliases.md) · Next: [12.30 Integer types](12k-acceptance-integers.md)
<!-- spec-nav:end -->
