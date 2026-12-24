<!-- spec-nav:start -->
[Index](README.md) · Previous: [9. Structured concurrency and cleanup](09-concurrency.md) · Next: [10. Embedding contract (10.7)](10b-lowering-and-ssa.md)
<!-- spec-nav:end -->

## 10. Embedding contract

**Core.** A host embeds a small runtime, supplies typed capabilities and controls execution. A script can run against different hosts by changing the installed handlers. The language should remain usable with a minimal standard library.

**Proposed host responsibilities**

| Phase | Contract |
| --- | --- |
| Load | Register typed native operations and opaque types. Check module and entry-point signatures. |
| Start | Validate remaining requirements against available handlers. Reject missing capabilities before executing script code. |
| Run | Drive ready tasks until completion, suspension or an execution limit. |
| Suspend | Retain a one-shot token for outstanding native work. Allow the host event loop to regain control. |
| Complete | Validate the returned value and consume the token once. Reject duplicate or stale completions. |
| Shut down | Cancel outstanding work, finish cleanup and release native handles. |

**Core.** At a fallible entry point, decode the outer result once. An inner result carried by `Ok` remains successful data. The host boundary distinguishes normal completion, declared failure, cancellation and defect. Native implementations must preserve declared error identities and validate payloads in both directions. An undeclared failure tag or malformed payload is a contract violation. It cannot be delivered as a valid expected error.

The host supplies access to files, networking, time and other external operations explicitly. Native bindings are trusted to honor their signatures and capability boundaries. Type checking alone cannot enforce memory budgets or prevent a native function from blocking.

**Proposed.** Integers cross the boundary exactly. A host value for a fixed-width type (§2.3.9) must be an integer within its range. Otherwise it is a malformed payload, refused before any script code runs with it, and the report names the position, the type and the value. A binding maps each integer type to a host type that holds all its values:

| Telos | Rust | JavaScript |
| --- | --- | --- |
| `Int8` to `Int32`, `UInt8` to `UInt32` | `i8` to `i32`, `u8` to `u32` | `number` |
| `Int64`, `UInt64` | `i64`, `u64` | `bigint` |
| `Int` | An unbounded integer type | `bigint` |

**Proposed: tracing belongs to the host.** A host can ask to be told of a run: the start and the end of each effect operation, whichever handler answers it, and of each forked task, with the operation or task each is part of. A program is not written for it, and its requirements, results and requests are the same whether it is traced or not.

1. An operation lasts from its request until its performer gets the answer, and includes what its clause does until then. If the performer never gets one, it lasts as long as the clause and ends as abandoned.
2. Operations and tasks are numbered in the order the program requests and forks them, so a replay (§10.1) numbers them alike. A replayed operation is not new work, and a host must not report it as such.
3. Arguments, answers and error payloads are reported only on the host's request. Names of effects, operations, implementations and errors always are.
4. The runtime reads no clock. It returns control to the host when there is something to tell, and the host decides what time it is.

The VM provides garbage collection subject to §2.5. A C ABI, bytecode interpretation and separate compiler/runtime builds are implementation candidates. The language does not specify a VM layout, implementation language or binary format.

Native code retaining a scoped handle must keep its owning scope live through an authorized suspension or release the handle before scope exit. The host must reject stale handles. The concrete token representation remains open.

### 10.1 Optional host durability

**Core.** The host owns persistence, recovery and external dispatch policy. All hosts use the same deterministic semantics (§2.4). A minimal host can execute an entry point with no persistent storage. A durable host may use a journal, snapshots or both without changing source syntax, type signatures or scope semantics. Eligibility depends on the selected bindings. No script can assume persistence solely from its effect row.

**Proposed reference host.** A host can opt an entry point into durable execution. A durable run can survive process loss, wait for external input and resume on another worker with the same logical history. Ordinary embedded runs retain the small in-memory runtime. No new source keyword is required. The host selects the profile and validates its bindings before starting.

Use deterministic replay from a committed event history as the first recovery mechanism. Pin the compiled implementation graph with the program version, including canonical choices and their prerequisites (§5.6). The host retains the immutable program artifact, input and history. On recovery it executes the same program again, returning recorded observations at the same logical operations until it reaches new work. Local variables, closures, handler installations and suspended control flow are reconstructed by execution. Raw VM stack serialization is optional. A process-local one-shot token from §10 is never a durable resume key.

```telos
error ModelError(reason: String)
error PublishError(reason: String)

effect Model =
    | Draft(topic: String) -> Result<String, ModelError>

effect Approval =
    | Wait(text: String) -> Bool

effect Reports =
    | Publish(text: String) -> Result<String, PublishError>

fn publish_report(topic: String)
    -> Result<String?, ModelError | PublishError> requires { Model, Approval, Reports }
{
    let text = Model.Draft(topic)!
    Approval.Wait(text) ? {
        let url = Reports.Publish(text)!
        Some(url)
    } ?? {
        None
    }
}
```

Record the exact draft before exposing it for approval. Bind the approval event to the run, pending request and draft digest. On a restart after approval, replay supplies that draft and decision. The program reaches publication without asking the model or reviewer again. A denial yields `Ok(None)`. A model failure is a recorded `Err` and the postfix operator skips approval and publication.

### 10.2 Which operations are durable?

**Proposed.** Check the implementations reachable after handler selection. A signature alone cannot prove that a host binding can be replayed. A handler with no residual row still needs a deterministic implementation or a validated boundary for its observations. Classify each native operation at registration. Check dynamically supplied implementations before permitting an invocation.

| Operation class | Examples | Rule on recovery |
| --- | --- | --- |
| Deterministic computation | Arithmetic, immutable updates, isolated `mut`, pinned seeded generator | Recompute with identical semantics. |
| Recorded observation | Model output, external read, wall clock, entropy, tool result | Supply the committed value or typed error. |
| External command | Publish, send, write, provision | Reuse the recorded outcome or resolve an outstanding intent under §10.3. |
| Durable wait | Approval, signal, timer | Reattach to the logical wait or replay the accepted event. |
| Process-bound resource | Socket, open file cursor, native pointer, database transaction | Restrict to an isolated host operation or reject the binding. |

Journal the external boundary once. A script wrapper such as `retry` or `file_logger` runs again during replay, so any emitted logs or metrics must also be deduplicated or explicitly suppressed on replay. A streaming model or tool can commit a final response when the script observes only that response. If the script acts on partial chunks, record the observed chunks and their order before acting on them.

Ordinary local cells, including state owned by scoped installations, can be reconstructed within the replayed run. Pre-existing mutable host state and cross-run cells require recorded operations. Determinism covers iteration order, numeric behavior, scheduling decisions, generated identities and any other behavior visible to the program. Forbid untracked native calls. A serializable string containing the name of a live connection does not establish a recoverable connection.

### 10.3 History, dispatch and crash recovery

**Proposed.** The host supplies durable storage with atomic conditional commits. Keep a run ID, the exact program and module versions, VM semantics version, binding and codec versions, input, ordered history and terminal outcome. For generated code retain the exact generated artifact and tool schemas. Re-generating a script during recovery can produce a different program.

1. Assign each operation a stable logical ID from the run, task path and operation sequence. Record its binding, operation, version and canonical input digest. Repeated calls at one source line get separate IDs. An intentional script retry gets a fresh ID. Redelivery of one pending command keeps its original ID.
2. Commit a command intent before dispatch. Use that ID as the external idempotency key where supported. A recovering worker can find undelivered intents.
3. Commit the outcome before allowing dependent script work to proceed. Encode successes, nominal error identities and payloads, and any other observations used by the script. Preserve nested results exactly. Keep cancellation and defects distinct.
4. Accept at most one completion or cancellation for a pending operation using a conditional commit. Fence stale workers from advancing history. Persist a terminal run outcome before reporting completion.
5. On replay, compare the next logical operation, binding version and input digest with history. Stop on mismatch before dispatching new work. Never silently reinterpret existing history under a new script. Continue with the original version or an explicit validated migration.

| Last durable fact | Recovery action |
| --- | --- |
| No intent | The operation may be scheduled. |
| Intent with no recorded outcome | Check the provider by operation ID or redeliver with a still-valid deduplication key. If safety is unknown, suspend for reconciliation. |
| Completed operation | Return the recorded outcome without dispatch. |
| Waiting for an event | Reuse the same correlation ID and absolute deadline. |
| Terminal run | Return the committed outcome without restarting the program. |

A crash can occur after the provider publishes the report and before its response is committed. One-shot continuations constrain logical resumption. They cannot guarantee a remote write occurs once. Require provider deduplication for the full recovery window, transactional cooperation, or a reconciliation policy. An uncertain publication must not become an ordinary retryable `PublishError`. Cancellation cannot retract a command already delivered.

### 10.4 Scopes, scheduling and host controls

**Proposed.** Reconstruct child identities from deterministic fork order. Record the ordered inputs and logical delivery points that determine race winners, timeouts and simultaneous failures. Recompute internal scheduler decisions under the pinned rules in §9.3. Preserve sibling cancellation, joins and scope cleanup during replay. The selection of a primary failure must be reproducible.

Persist absolute deadlines and accepted signals. Replaying a delay must not restart its duration. A long wait holds no worker, open transaction or native stack. A logical resource may span a wait only with a host recovery protocol that validates its lifetime and permissions. For example, read an immutable file version in an isolated operation and carry owned bytes or a durable object ID across approval.

A crash suspends the logical run. No scope cleanup runs merely because the worker disappears. Recovery must complete or cancel the scope and journal external cleanup commands under the same dispatch rules. Use host-side leases for resources that must expire even if a run never resumes. Keep the lifetime checks in §6.3 and the fiber restrictions in §9.

For AI-generated scripts the host authorizes each new external dispatch under current policy. Reuse recorded observations only within the authorized run. Keep credentials outside history, restrict access to recorded prompts and tool data, and retain the protected payloads needed for replay. Persist quotas for tool calls, time and spend across worker restarts. Missing permissions, missing history and ambiguous writes stop progress explicitly.

**Open.** Choose the storage API, codec format, checkpoint cadence, history compaction and migration protocol. An optional checkpoint must preserve the program version, replay position, live tasks, handler identities, cells, pending operations and cleanup obligations. A durable host can begin with full replay and no checkpoints.

### 10.5 Memory across restarts

**Core.** A host may evict a suspended VM only after it has enough durable state to reconstruct the run or has explicitly abandoned recovery. Eviction releases worker memory without logically exiting the script’s scopes. Ordinary garbage collection cannot delete a journal, expire a durable wait or mark a run complete. The host retains recovery data according to its own policy.

**Proposed.** Full replay reconstructs the live object graph without logging individual allocations, collection cycles or object moves. For checkpoints, serialize the reachable logical graph at a consistent execution point. Preserve aliases, cycles, promoted cells, continuation ownership, cleanup obligations and scheduler state. Use stable checkpoint references for edges. Rebuild collector metadata and native root registrations on restore. Never persist process addresses as durable identities.

A replay worker may need more or less physical memory than the original worker. If a hard memory limit stops replay, preserve the last committed history and report a host limit. A run may resume with more capacity. Keep committed logical quotas across restarts and avoid billing replayed tool results a second time.

**Background reading.** [Microsoft Durable Task constraints](https://learn.microsoft.com/en-us/azure/durable-task/common/durable-task-code-constraints) discusses deterministic replay. [AWS on safe retries](https://aws.amazon.com/builders-library/making-retries-safe-with-idempotent-APIs/) describes request identity and deduplication.

### 10.6 Native embedding and WebAssembly targets

**Core.** The language must support both a natively embeddable runtime and direct compilation of scripts to WebAssembly. Native hosts must be able to run scripts without a WebAssembly engine or a Wasm compilation step. Every backend must preserve the language guarantees for results, generative effects, one-shot continuations, cleanup, task ordering and garbage collection. Durability remains optional and host-owned. With the same semantics version, bindings and logical inputs, all backends must agree on observable behavior (§2.4).

**Proposed deployment modes**

| Mode | Artifact | Use |
| --- | --- | --- |
| Native embedding | Native runtime library and loadable language bytecode | Run scripts inside a host process through a small native API. |
| Direct Wasm compilation | Program-specific Wasm functions linked with the required runtime support | Deploy a known workflow as an executable module. |
| Optional Wasm-hosted interpreter | A reusable Wasm build of the VM plus loadable bytecode | Run changing scripts or AI-generated programs without rebuilding the VM. |

Use a shared frontend and target-independent intermediate representation. Start with a compact register-based bytecode interpreter as the native reference implementation. Keep the direct Wasm backend independent of the bytecode format. Compiling the interpreter itself to Wasm is an optional deployment mode. Both Wasm modes should run in a browser or standalone engine with a small host adapter. Target `wasm32` with linear memory first. Require no JavaScript, WASI, engine stack switching, threads or engine-managed GC in the baseline. Add adapters or optional optimized backends separately.

**Adopted execution model.** Lower checked code to continuation-based SSA (§10.7) with explicit suspension points, stable resume labels, live values, handler boundaries and logical scheduling points. The interpreter can encode these as instructions and segment metadata. A direct backend can emit ordinary Wasm calls for proven synchronous paths and resumable blocks for the others. A dispatcher runs the next block without accumulating native calls across suspensions.

An empty public effect row alone does not establish that a function can run on an ordinary Wasm stack. A locally handled effect may capture a continuation, and an unknown callback may suspend. Analyze transitive control behavior before erasing internal effects. Use the resumable calling convention conservatively for uncertain calls. Even synchronous code must honor GC safe points and host execution limits. Use explicit frames or a bounded fallback for deep recursion.

**Proposed host interface.** A host starts a run and steps it with a logical budget. The module exposes pending requests with a typed payload and an opaque token. A host submits a completion or cancellation and steps the run again. Return to the host with no live Wasm activation required for later resumption. A parked fiber retains its execution state in module memory. A script handler may instead detach only the frames up to its delimiter. Consuming a token twice must fail. Process-local tokens and memory offsets never serve as durable operation IDs.

**Memory and portability.** Use the same tracing rules as §2.5. At each allocation safe point, expose live managed references in Wasm locals to the collector through explicit roots or equivalent metadata. Before suspension, save all live state needed for resumption. Keep native objects behind opaque handles. Specify buffer ownership and reacquire host views after possible memory growth. Persist logical program positions and versioned values for portable checkpoints. A host must validate compatibility before resuming history on a different backend.

**Open.** Compare total module size, per-program size, peak linear memory, bytes per parked fiber and host round-trip cost. Decide the exact ABI, IR encoding and runtime linking strategy after a prototype.


<!-- spec-nav:start -->
[Index](README.md) · Previous: [9. Structured concurrency and cleanup](09-concurrency.md) · Next: [10. Embedding contract (10.7)](10b-lowering-and-ssa.md)
<!-- spec-nav:end -->
