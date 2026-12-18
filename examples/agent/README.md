# A generic agent in Telos

The agent owns the transcript, model calls, tool dispatch, turn budget and termination.
The Node host supplies the provider, filesystem, processes, local document search
and calendar. The included provider is scripted. Everything runs offline.

## Run

From this directory on Linux or macOS with Node 22.12+ and the repository's
`artifacts/telos.wasm`:

```sh
node demo.mjs
node demo.mjs --ask
node --test agent.test.mjs
node demo.mjs schema coding
node demo.mjs source coding
```

No install, build, API key or network access is needed. In the first demo the
shell request is denied by default. In the interactive version, enter y to
let the host list the temporary directory. The other examples read a local
document collection, schedule a meeting in memory and delegate a lookup to
a separate agent. Each demo replays its journal with no handlers or provider.

## How it works

Start with [agent.telos](agent.telos). The two type arguments are the set of
possible requests and the set of possible answers. The Telos checker infers
them from the installed implementation of Invoke. Model.Generate returns a
typed Response. On Call the loop executes Invoke.Perform and adds both halves
of the exchange to its history. The final Answer terminates the loop.

[generate.mjs](generate.mjs) checks a probe with a declared requirement and
reads its v1 host contract. The contract supplies argument names, type
information, includes and the operation list. The generator creates two
closed sums and a Telos implementation mapping each request to the
corresponding operation and answer constructor. It then **checks the whole
generated program**. A tool with an implementation written in Telos never
has to cross the host boundary. Inherited operations use their declaring
interfaces so local handlers like supervised() intercept them.

This is compile-time specialization using existing Telos syntax. The earlier
design's agent<Coding>(prompt) becomes a build with effect 'Coding' and a
call to run_agent(prompt, turns). There is no compiler fork or general
existential Request<F> primitive. The request/answer pairing is enforced by
the generated clauses and checked again when encoding observations. The
two sums alone do not prove that an arbitrary hand-written Invoke pairs
them correctly.

[host.mjs](host.mjs) steps a fresh Wasm instance per run. Only the selected
tool interface is offered to the model. Model, Approval, Process and the
dispatch mechanism are outside the tool list. [wire.mjs](wire.mjs) derives
schemas and validates external values. [vm.mjs](vm.mjs) is a minimal bridge
to the official Wasm ABI. The core imports the bundled std/list.

## Add a toolset

Save this sample as math.mjs alongside the demo and run it with Node.

```js
import { build } from './generate.mjs'
import { run, scripted } from './host.mjs'

const math = build({
  source: `
effect Math =
    | Double(n: Int) -> Int

impl local() for Math {
    Double(n) => n + n
}
`,
  effect: 'Math',
  given: 'local()',
  descriptions: { Double: 'Double a safe integer.' }
})

const provider = scripted(
  { id: 'one', name: 'Double', args: { n: 21 } },
  ({ messages }) => ({ answer: String(messages.at(-1).result) })
)
console.log(await run(math, { prompt: 'Double 21', provider }))
```

For host-backed tools, omit the impl and given, then pass
`handlers: { Math: { Double: n => n + n } }` to run. A host function may
return a promise. See [environments.mjs](environments.mjs) for scoped
approval, asynchronous IO and delegation. The source, selected handler
expression and host implementations must be trusted. Never interpolate
provider or user text into them. The prompt is a VM argument.

## Provider protocol

Supply an async function receiving a JSON string and an options object with
an optional AbortSignal. It returns a JSON string containing exactly one
of the following shapes per turn.

```json
{"id":"r1","name":"Read","args":{"path":"note.txt"}}
```

```json
{"answer":"The note describes scoped handlers."}
```

The input contains tools (name, description, parameters, returns) and
messages. Messages start with a user role and content. Every completed
call contributes an assistant message with id, name and args followed by a
tool message with the same id and name plus result. IDs must be unique
within a run. Arguments are named, with arg0, arg1 etc. for unnamed
positions. Unknown operations, invalid types and extra keys fail before
dispatch. The provider never receives Wasm resume tokens.

The wire format supports strings, booleans, safe integers, finite floats,
Unit (null), lists, tuples (arrays) and closed nonrecursive nongeneric
sum types ({tag, fields}). Tool interfaces must be concrete. Unsupported
types such as records, callbacks and polymorphic tools fail at build time.
Use sum constructors for recoverable tool outcomes, as in research.telos.
Host exceptions and protocol violations terminate the run. The default
20 turns include the final answer. Exhaustion returns {error:'TurnLimit'}.
A separate VM instruction cap guards each step. Cancellation is cooperative
between steps and while a provider honors the signal.

## Replay and boundaries

Pass a fresh array as journal when recording. To replay, supply that same
array or its JSON round trip, the same prompt, program and budget, and
replay:true. Replay checks every request in order, supplies recorded answers
and rejects missing or unused entries. Treat journals as trusted, sensitive
data. They include prompts, tool arguments, contents and model output.
This is full-run replay, without crash recovery or exactly-once external IO.
Delegation records the child's final result at the parent boundary.

The workspace demo creates and deletes a private temporary directory.
Only flat file names are accepted. Commands are individually approved and
restricted to /bin/ls and /bin/pwd with no arguments or shell interpolation.
The local index and calendar last for the lifetime of their handlers.
These examples are not an OS sandbox for untrusted programs.
