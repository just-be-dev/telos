<!-- spec-nav:start -->
[Index](README.md) · Previous: [12. Acceptance examples: base cases](12a-acceptance-basic.md) · Next: [12.4–12.6 Handler control, handler environments, capture tracking](12c-acceptance-lowering-and-capture.md)
<!-- spec-nav:end -->

### 12.1 Durable profile acceptance examples

| Recovery scenario | Expected outcome |
| --- | --- |
| Stop after committing a model reply and before approval | Reconstruct the exact text and wait without another model call. |
| Deliver a duplicate approval or one for different text | Only the first matching decision advances the wait. |
| Crash after publication and before local completion | Resolve the original command ID or suspend for reconciliation. |
| Race cancellation against two workers completing one operation | Commit a single logical winner. Reconcile any external work already sent. |
| Restart before a timer expires | Keep the absolute deadline. |
| Replay a nominal error inside a nested result | Preserve both layers and the original error identity. |
| Change generated code or the next tool input during replay | Stop before new dispatch unless explicitly migrated. |
| Hold a raw database transaction over an approval wait | Reject the unsafe lifetime. |
| Restart a run with an exhausted tool budget | Block additional dispatch. |
| Replay a scope with two racing children | Reproduce the recorded winner and cleanup obligations. |

### 12.2 Determinism and collection acceptance examples

Run the same artifact and inputs with ample memory, once collecting at every safe point and once deferring collection. Compare logical traces, including external request order and cleanup.

| Scenario | Expected outcome |
| --- | --- |
| Change hash seed or compact storage during collection iteration | Traversal and request order are identical. |
| Collect after the last file read but before validation | The file closes once on scope exit, including on validation failure. |
| Collect while a host operation owns a suspended continuation | Live captures survive. Exactly one accepted completion or cancellation wins. |
| Move a cell shared by two closures | Both closures still observe updates to the same cell. |
| Force collection between two forks | The ready queue and logical turn stay unchanged. |
| Repeat ordered timer and reply events under different collector pauses | The same branch wins the race. |
| Run once in memory and once with journaled replies | The script produces the same logical requests and result. Replay does not redispatch completed commands. |
| Evict a durable wait and restore it with a different collector | No premature cleanup. The wait resumes at most once. |
| Exhaust worker memory during replay | Preserve committed history. No synthetic script error or duplicate command. |

### 12.3 Cross-target acceptance examples

| Scenario | Expected outcome |
| --- | --- |
| Embed the native runtime in a host with no Wasm engine installed | Load and run a script, suspend on a host effect and resume successfully. |
| Execute the same program in the reference interpreter and a directly compiled Wasm module | Match the logical trace under identical host inputs. |
| Capture a one-shot continuation inside a function with no outstanding effects | Resume once, preserve handler state and reject a second resumption. |
| Ask the host for `Store<Int>` and `Store<String>` in one entry | Tell the host which instance asks. Refuse an answer of the other one's type. |
| Park on a host request, return from Wasm and complete later | Continue at the saved point without repeating the request. |
| Collect while an object is reachable only through a live Wasm local | Preserve the object across the allocation safe point. |
| Cancel a parked child while a resource scope is active | Drain the child and release the resource once. |


<!-- spec-nav:start -->
[Index](README.md) · Previous: [12. Acceptance examples: base cases](12a-acceptance-basic.md) · Next: [12.4–12.6 Handler control, handler environments, capture tracking](12c-acceptance-lowering-and-capture.md)
<!-- spec-nav:end -->
