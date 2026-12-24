<!-- spec-nav:start -->
[Index](README.md) · Previous: [12.21–12.22 Partial application, pipelines](12g-acceptance-calls-and-pipelines.md) · Next: [12.25–12.28 Operation constructors, direct calls, machines, alias patterns](12i-acceptance-patterns-machines-aliases.md)
<!-- spec-nav:end -->

### 12.23 Scoped actors

| Case | Required outcome |
| --- | --- |
| Run §9.4 with two joined increments | Return 2. Distinct installations have independent state. |
| Bind the installer before starting the actor | Evaluate configuration once. Create the private cell on the owner during setup. |
| Capture a parent cell in the installer or smuggle it through a request closure | Reject the fiber-local dependency. |
| Fork into a scope that outlives the actor | Reject capture of the scoped forwarding capability. |
| Suspend the first clause while two more callers submit | Admit neither until completion, then serve in submission order. |
| Return a declared error and handle it at the call site | Preserve the full reply and allow another call. |
| Cancel a queued caller, then separately cancel a caller after acceptance | Skip the first operation. Abandon the second reply without retrying the operation. |
| Fail setup or terminate the owner with a defect | Skip the body on setup failure. Release waiters on a defect. Run applicable cleanup once. |
| Call from owner A to B and synchronously back to A | Diagnose the direct wait cycle before blocking the second owner. |
| Keep a reply and call it in the clause of the next request | Serve the next request while the first caller waits. Answer both. |
| Call the same reply twice | Answer the caller with the first value. The second call gives `false`. |
| Cancel a caller whose reply is kept, then call the reply | Cancel at once. The reply gives `false`, and the value can go to the next caller. |
| Cancel a caller in the same turn, after its reply was called | The reply gave `true`. Drop the value with the caller. |
| Cancel a caller and let the same task call the actor again | The first reply gives `false` and never answers the second call. |
| Call the reply and go on in the clause | Make the caller ready at once. Finish the clause before the next call. |
| Run an implementation that keeps a reply with `given` | Reject the installation. Name `actor` in the diagnostic. |
| Run an implementation that names a continuation with `actor` | Reject the installation. Say how an actor answers. |
| Fail in a clause that names its reply, or drop the reply with `_` | Reject. |
| Return a reply, pass it to another effect or keep it in a parent's state | Reject the escape. |
| Leave the actor while a task of an outer scope still waits for a reply | Cancel that caller after a failed or early exit. Otherwise end with a defect that names the operation. |
| Never call a reply while nothing else can run | End with a defect that names the call. |

### 12.24 Selective waiting

| Case | Required outcome |
| --- | --- |
| Bind `next(incoming)` without a provider | Construct a description. Register nothing until invocation. |
| Supply a closure with two sequential waits to `Wait.Choose` | Reject the ordinary function even if its only requirement is `Wait`. |
| Pass a withdrawal request directly to `Wait.Choose` | Reject the interface mismatch. |
| Invoke the same reusable choice twice | Allocate independent decisions. A late notification for the first cannot settle the second. |
| Offer two ready receives under nested choices | Select the first eligible leaf in list order. Consume only its item and run only its mappings. |
| Match a send and receive belonging to the same choice | Keep both pending until an independent partner arrives or cancellation wins. |
| Race two compatible choices against a timeout | Commit both rendezvous participants together or leave the unmatched partner eligible. |
| Resolve between registration and parking | Deliver once without sleeping indefinitely or enqueuing the caller twice. |
| Cancel before and after a committed transfer | Withdraw before commitment. Preserve a completed transfer after commitment. |
| Time out while observing an actor call | Leave the call and its task accounting intact. |
| Settle the current decision during registration | Continue the current turn without also adding the caller to the ready queue. |
| Attempt to retain transition authority or invoke a user transform during registration | Reject the provider. Run winning transforms after publication. |
| Abort registration after staging a rendezvous | Publish neither settlement nor wakeup. The original waiter remains eligible. |
| Invoke an empty choice and cancel it | Suspend without polling, then unwind once. |


<!-- spec-nav:start -->
[Index](README.md) · Previous: [12.21–12.22 Partial application, pipelines](12g-acceptance-calls-and-pipelines.md) · Next: [12.25–12.28 Operation constructors, direct calls, machines, alias patterns](12i-acceptance-patterns-machines-aliases.md)
<!-- spec-nav:end -->
