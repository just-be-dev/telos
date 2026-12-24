<!-- spec-nav:start -->
[Index](README.md) · Previous: [12.10–12.15 Computation rows, expansion, interface projection, operation records](12e-acceptance-rows-and-interfaces.md) · Next: [12.21–12.22 Partial application, pipelines](12g-acceptance-calls-and-pipelines.md)
<!-- spec-nav:end -->

### 12.16 Scoped implementation supply

| Case | Required outcome |
| --- | --- |
| Run `example()` in §3.4.4 | Return `((0, 1), (0, 1))`. Initialize only the winning counter on each use. |
| Compare `Counter.Next given { CountingFrom(1), CountingFrom(8) }` with the nested form in §3.4.4 | Return `8` for the list and `1` for the chain. |
| Spread a provision before and after an entry with the same key | The final occurrence wins in either order. Preserve the original provision. |
| Replace an installer whose argument logs during construction | Keep the log. Skip the replaced installer's setup and cleanup. |
| Replace a required client after spreading two consumers and the client | Both consumers share the replacement. Initialize it first and release it last. |
| Replace the only consumer requiring an external logger with a self-contained installer | Remove the installation requirement. Preserve any logger use during configuration. |
| Supply distinct generic keys, then repeat one | Retain both instantiated keys. Replace only the repeated one. |
| Fail setup of the third entry after two successful acquisitions | Skip the body and release the second acquisition before the first. |
| Form a cycle between two surviving installers | Reject the cycle after expansion. |
| Evaluate `make_logger() given config` when the function returns an installer | Supply configuration to the factory call. Install no logger. |
| Call `migrate(old, new_db)` in §3.4.3 | Read from the old connection and write to the new one. Open and close each exactly once. |
| Parse a second unparenthesized `given` after an infix installation | Reject it; use a braced provision or explicit nesting. |
| Rename both explicit parameters and both aliases consistently | Preserve implicit requirements and dispatch. |
| Check `requires source: Database` under a nested `given` | Keep `source` bound to the incoming instance. Resolve `Database` against the nested default. |
| Check `given source = db` | Reject caller-side labels. |
| Check `requires { db: Database, codec: Codec<T> }` | Resolve both effect interfaces. Reject a record type in either position. |
| Select `codec.encode(value)` and `record.encode(value)` | Dispatch the operation on the live codec and call the function field on the record. |
| Evaluate `(Counter.Next, pair() given c, Counter.Next) given CountingFrom(10) as c` | Return `(10, (11, 12), 13)` with one initialization. |
| Evaluate `((Counter.Next, Counter.Next given outer, Counter.Next) given CountingFrom(50)) given CountingFrom(10) as outer` | Return `(50, 10, 51)`. Restore the nearer default after rebinding. |
| Rebind a projected reader and request its hidden writer | Leave the writer requirement unsatisfied absent another provider. |
| Rebind a forwarding instance under a different outer default | Keep the original forwarding destination and clause environment. |
| Leave a rebinding by failure caught inside the owner | Restore the previous default. The owner remains usable and cleans up once at its own exit. |
| Export a rebound reference past its original owner | Reject the escape. |
| Use an explicit counter under `requires {}` | Track the counter use even though no implicit parameter is requested. |
| Reuse `let rng = SeededRandom(42)` in two separate `given` expressions | Evaluate configuration once. Initialize two fresh instances. |
| Evaluate `(Counter.Next given CountingFrom(1)) given CountingFrom(8)` | Initialize 8 first, then 1. Return 1 and release the inner installation first. |
| Evaluate `(Counter.Next given CountingFrom(Counter.Next)) given CountingFrom(8)` | The outer instance supplies the configuration argument once. The inner counter returns 8. |
| Evaluate `checkout(true) given Cafe` at a closed entry with no host providers | Report the remaining `Payments` parameter. |
| Evaluate `fetch() <- retry(3) given Client(config)` across three attempts | Use one client for all three attempts. |
| Return from a block on the left of `given` | Exit the enclosing function after cleanup. Do not continue after the handled expression. |
| Evaluate `pair given CountingFrom(1)` and call the returned function elsewhere | Calling the function still requires a counter. |
| Evaluate `pair() <- CountingFrom(1)` | Reject the extra closure argument. Closure pipes do not supply implementations. |
| Return a projected reader from a caller-owned store | Keep the original lifetime and restrict access to reader operations. |
| Return a method of an expired decorator over a live base | Reject the escape even if that method forwards directly. |
| Retain an installer that captures a scoped base beyond its lifetime | Reject it before any possible use of the stale evidence. |
| Fail during acquisition | Skip the body and clean up any earlier successful acquisitions. |
| Discard the path through an installed resource-backed implementation | Close the acquired resource exactly once. |

### 12.17 Implementation expressions

| Case | Required outcome |
| --- | --- |
| Bind an implementation expression without invoking it | Capture lexical inputs. Run no setup and install no default. |
| Evaluate `sample_counts` in §6.1.5 | Return `((11, 12), 11)` with two fresh installations. |
| Move the counter's mutable binding outside the expression | Subject to escaping state rules, return `((11, 12), 13)` when both invocations share the same cell. |
| Choose between a console logger and a silent logger at runtime | Run only the selected setup. Retain the possible console requirement at installation. |
| Return an installer borrowing a file acquired inside the factory | Reject the escape. Acquisition inside the installer instead encloses the handled expression. |
| Compare `given` expressions with and without an explicit receiver | Both select the same default and preserve the answer. |
| Put an implementation expression in a module-level initializer | Do not register a canonical implementation. |
| Use a factory taking one configuration argument as `make_logger(debug, fn { ... })` | Diagnose the extra callback argument. Never automatically call the returned installer. |
| Declare `impl MockDirectory for Directory` and use it as `given MockDirectory` or `given MockDirectory()` | Accept both with the same meaning. |
| Evaluate `roll() given SeededRandom` | Reject. The seed is missing. |
| Declare `impl counting() for Counter` and use it as `given counting()` | Accept. A formatter writes `impl Counting for Counter` and `given Counting`. |
| Declare `impl counter() for Counter` and use it as `given counter()` | Accept. A formatter keeps the name, because `Counter` is the effect. |
| Import a module that declares `pub impl Counting for Counter` and write `given counters.counting()`, or the other way round | Accept both as the same implementation. |
| Declare `impl Counter for Counter` | Reject the second declaration of `Counter`. |
| Declare `impl Counting { … }` without an effect named `Counting` | Reject. Suggest `impl Counting for Effect`. |
| Evaluate `Visits.Count given { Logged<Visits>, Printed }` | Read `Logged<Visits>` as an implementation without parameters, not as comparisons. |

### 12.18 Parameterized implementation expressions

| Case | Required outcome |
| --- | --- |
| Evaluate `sample_pair` twice | Both invocations yield `(11, 12)` with distinct scoped identities. |
| Use a parameterized installer with effectful arguments | Evaluate the arguments once in order before setup. Evaluate the handled expression after setup. |
| Invoke the two zero-parameter expression spellings | Produce equivalent deferred installers and no canonical registration. |
| Invoke `make_logger_for` once and its result with two different prefixes | Keep the captured environment and bind a new prefix per installation. |
| Instantiate `fixed_source` at integer and string types | Infer independent types when generalization is permitted. Reject a value that cannot be returned repeatedly. |
| Omit a required configuration argument when supplying an implementation with `given` | Diagnose the missing argument. |

### 12.19 Testing contracts

| Case | Required outcome |
| --- | --- |
| Call `model()` or `send` on a Scene | Reject at type checking. |
| Disconnect the increment action but leave the button visible | Story can pass. Scene reports the ignored click unless explicitly acknowledged. |
| Keep a reset pending and leave the Story | Fail at scope exit even if every assertion passed. |
| Resolve the same invocation twice | Reject the second settlement even if an identical request is pending. |
| Advance virtual time 999 ms then 1 ms | Show the incremented count first and zero after the deadline. |
| Unmount while a timer is pending | Cancel and join its task. No delivery reaches a replacement instance. |
| Fail an assertion with an unmet mock expectation | Report the assertion first and still perform cleanup. |
| Explore two orders of external completion | Replay the failing order without performing the external writes again. |
| Exhaust the state budget before the depth bound | Report incomplete coverage. |

### 12.20 Operation descriptions

| Case | Required outcome |
| --- | --- |
| Construct `Effect<Directory>.Find(next_id())` | Run `next_id` once. Perform no lookup. Retain the optional result inside the error result. |
| Execute a reusable description under two different defaults | Each execution uses its own selected implementation. |
| Supply only `Reader` for a request constructed through `Storage` | Reject the missing requirement. |
| Return `Ok(None)` in the count branch of `empty_answer` | Reject under the refined answer type. |
| Queue a description containing a shorter-lived borrow | Reject if the queue can outlive the owner. |
| Resolve one of two identical delays with `()` | Deliver one mapped message. Leave the other invocation pending. |
| Resolve that delay with `Reset` | Reject the message as an answer to a unit operation. |
| Replay a request with an incompatible outcome codec | Reject before supplying an answer. |


<!-- spec-nav:start -->
[Index](README.md) · Previous: [12.10–12.15 Computation rows, expansion, interface projection, operation records](12e-acceptance-rows-and-interfaces.md) · Next: [12.21–12.22 Partial application, pipelines](12g-acceptance-calls-and-pipelines.md)
<!-- spec-nav:end -->
