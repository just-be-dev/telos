# One agent loop, four tool interfaces

[agent.telos](agent.telos) runs the conversation. Each demo imports that module
and supplies a tool interface. A scripted provider makes decisions from the
catalog and history, so the demos run offline without API keys.

## Run

Use Node 24 from the repository root. If you need the Wasm module, run
`node scripts/ensure-wasm.ts` to fetch a matching release or
`mise run build:wasm` to build locally. Set `TELOS_WASM` to select a specific
build. The example uses only Node built-ins and the repository's Wasm loader.

```sh
node examples/agent/demo.mjs
node --test examples/agent/agent.test.mjs
```

Each demo records a journal, replays it without a provider or handlers, and
checks that the two results agree.

| Entry | What to look for |
| --- | --- |
| [Coding](coding.telos) | Write, search and read a note in a temporary directory. The directory listing is denied by default. Run `node examples/agent/demo.mjs --ask` to approve it interactively. |
| [Research](research.telos) | Look up a document and use the returned ID for a second call. |
| [Calendar](calendar.telos) | Schedule a meeting, read back a list of meetings and count them. The three operations have different answer types. |
| [Delegation](team.telos) | Ask a specialist to run the same loop with a fresh conversation, a separate turn budget and read-only research tools. |

## Follow a turn

The Node host links an entry, the shared agent module and the standard library
once. The checked host contract identifies external capabilities and their
answer types. All tool discovery and dispatch happen in Telos.

For example, the research entry selects its protocol once.

```telos
fn run_agent(prompt: String, turns: Int) {
    let parse: Parser<Research> = Protocol.request
    agent(prompt, turns, parse)
}
```

1. The `Parser<Research>` alias fixes the request type to `Effect<Research>`.
   Inside the loop, `let read_catalog: Catalog<F> = Protocol.catalog` selects
   the same interface. The agent reads the catalog once at depth 8. The
   checker infers the requirements for dispatch and each answer codec.
2. Each turn spends one unit of budget before calling `Model.Generate`.
   The host sends the provider JSON containing `messages` and `tools`.
   Tools carry the [standard library schemas](../../std/README.md#stdprotocol).
3. The provider returns a final answer such as `{"answer":"done"}` or a call
   such as `{"id":"1","name":"Read","args":{"path":"note.txt"}}`.
   The host checks the envelope and converts arguments to `std/json.Json`.
   Telos rejects reused IDs and calls `p.request(name, args)` to validate the
   operation and its arguments before any tool runs.
4. `perform_encoded(request)` dispatches under the current implementation and
   encodes the particular answer. The loop appends the assistant call followed
   by its observation, linked by ID. An answer on the final turn succeeds.
   A tool call on that turn runs, then the loop returns `TurnLimit`.

In the coding demo, `Coding` includes `Workspace` and `Shell`. A request through
`Coding` needs that full interface. The scoped `supervised()` implementation
forwards workspace methods and checks `Approval.Ask` before invoking
`Process.Run`. The provider sees neither capability. The host restricts file
names to basenames and executes only `ls` or `pwd` directly, even after approval.

## Add a tool

Add an operation to the interface and implement it in the corresponding
Telos implementation or external handler. For example, the Math fixture in
[agent.test.mjs](agent.test.mjs) adds `Positive(value: Int) -> Bool` alongside
`Double(Int) -> Int`. The derived catalog includes both. Their arguments use
`value` and `arg0` respectively. The loop and provider adapter stay unchanged.

The example's [host adapter](wire.mjs) handles the external answer shapes
used here, including lists and named unions. New external value shapes may
need a VM adapter. The provider uses the standard codec's externally tagged
JSON, such as `{"Meeting":["2027-01-08","Design review"]}`. The demo uses
JavaScript JSON parsing, so integers must be safe JS integers, integral
numbers become integers, and duplicate object keys collapse during parsing.

## Replay

Pass an empty `journal` array to `run` to record each suspension and answer.
Pass the same prompt and journal with `replay: true` to run again. Each request
must match the next entry exactly. Missing, changed and unused entries fail.
The parent records a delegated call's result, so replay never launches a child.
Journals contain prompts, arguments and results. Treat them as trusted, private
inputs. This example records completed exchanges in memory and provides no
crash recovery for an in-flight external action.
