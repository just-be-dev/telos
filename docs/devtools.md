# Devtools for a host

See every run of every Telos program in your app while you develop it: its operations, what answered each
of them, with what, and how long that took. Any run can be saved and gone through in
[`telos debug`](debugging.md), forward and back, without the app.

![A run that waits for an approval, with the operations before it on a timeline](screenshots/devtools.png)

The app needs no change.

## In a server or a script

```sh
bun --preload telos-js/devtools/register app.ts
node --import telos-js/devtools/register app.js
```

It prints where the page is, `http://localhost:4770/` or the next port that is free. The page follows the app
while it runs. Only this computer can open it.

| Variable              |                                                                               |
| --------------------- | ----------------------------------------------------------------------------- |
| `TELOS_DEVTOOLS_PORT` | another port to start from                                                    |
| `TELOS_DEVTOOLS_SAVE` | a folder that gets the recording of every run, for a script that ends at once |

A folder keeps the recordings that are there. A run gets the next free number in its file's name.

To start it from code, `await devtools({ port, save })` from `telos-js/devtools/node` before the app loads its
programs. It gives back the `url`, the `recorder` and `stop`.

## In a page

Import it first, in development only. A bundler leaves it out of the build then:

```ts
if (import.meta.env.DEV) await import("telos-js/devtools/browser");
```

A button in the corner opens the devtools over the app.

## What it shows

- A line for each operation and each task, under the one it happened in, with its arguments and its result.
  Blue ones the host answers, the others an `impl` of the program.
- What a run that goes on waits for, since when and in which task.
- For a run that failed, the diagnostic with the calls that led there.

"Only what the host answers" hides the rest, and the search looks at names and values. The last 100 runs are
kept, and the first 5000 operations of each.

It works for programs from source, from an artifact and [compiled to JavaScript](compiled-js.md). An app that
[traces its runs](tracing.md) goes on doing so, and its tracer hears exactly what it did before.

## Going through a run again

"Save for telos debug" saves a recording. Then:

```sh
telos debug --replay total-3.telos-run.json
```

A run does the same thing whenever the host answers the same, in the same order. So the recording holds the
program, what the run was started with and the answers, and the debugger can go to any point of it. It asks
nothing of the host: a payment in the recorded run isn't made again.

Name a file to run your edited program with the recorded answers. This shows whether a fix works:

```sh
telos debug --replay total-3.telos-run.json shop.telos
```

If the program asks for something else than it did, the debugger says so and stops there. Type an answer to go
on.

A recording has the arguments and answers of the run in it, and the source. Look at what is in there before you
send it to someone.

## Recordings

A recording is JSON. Values are written as in [docs/wasm-protocol.md](wasm-protocol.md).

| Field          |                                                                                                                                                                                   |
| -------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `format`       | `"telos.recording"`                                                                                                                                                               |
| `version`      | `1`                                                                                                                                                                               |
| `entry`        | the function that was called                                                                                                                                                      |
| `args`         | its arguments                                                                                                                                                                     |
| `capabilities` | the effects that the host granted                                                                                                                                                 |
| `limits`       | as given to the run, if it was                                                                                                                                                    |
| `deliveries`   | what the host did each time the run waited, in order: `{answers: [{request, op, answer}]}` for answers that came together, or `{cancel: request, failed}`. Requests count from 0. |
| `modules`      | `{entry, imports: [[importer, specifier, id]], sources: [{id, origin, text}]}`. Not there for a program loaded from an artifact or compiled to JavaScript: name its file.         |

The `Recorder` in `telos-js/devtools` makes them, for a test or a tool of your own:

```ts
const recorder = new Recorder().start();
await app();
recorder.stop();
const last = recorder.runs.at(-1);
if (last?.status === "failed") await save(recorder.recording(last.id));
```

## What it costs

Without devtools, one look at a global when a program is loaded and when a run starts. With them, each run is
traced with values ([what that costs](tracing.md#what-it-costs)), and its answers and the timeline are kept.
