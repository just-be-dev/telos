// Runs a small Telos example and reports which of its expressions were evaluated, in
// what order and to what value. The reader sees the plain source; the runtime gets the
// same source with each marked expression wrapped in a probe that performs a host
// request. An expression that never runs never asks, so nothing here predicts an
// outcome. No DOM and no worker: the page and the tests supply `run`.
import { Effect, Schema } from "effect";
import type { Outcome } from "../../repl/engine.ts";

export const InputSchema = Schema.Struct({
  /** The name written `$name` in the example. */
  name: Schema.String,
  /** The Telos source the reader picks from; the example starts with the first. */
  values: Schema.NonEmptyArray(Schema.String),
});

/**
 * An example to step through. In `code`, `‹...›` marks an expression to watch (marks
 * do not nest), or a whole `pattern => result` arm to see whether it was chosen, and
 * `$name` stands for an input. A blank line separates what is
 * submitted one after the other: definitions first, then an expression.
 */
export const ExampleSchema = Schema.Struct({
  code: Schema.String,
  inputs: Schema.Array(InputSchema),
});
export type Example = typeof ExampleSchema.Type;

export type Values = Readonly<Record<string, string>>;

export const TraceSchema = Schema.Struct({
  /** Watched expressions in the order they were evaluated, by position in the source. */
  steps: Schema.Array(Schema.Struct({ mark: Schema.Finite, value: Schema.String })),
  ok: Schema.Boolean,
  /** The example's value, or the error message when `ok` is false. */
  result: Schema.String,
});
export type Trace = typeof TraceSchema.Type;

export interface Piece {
  readonly text: string;
  /** The index of the watched expression, or null for the code around them. */
  readonly mark: number | null;
}

export const initialValues = (example: Example): Values =>
  Object.fromEntries(example.inputs.map(({ name, values }) => [name, values[0]]));

const fill = (code: string, values: Values) =>
  code.replace(/\$([a-z_]\w*)/g, (whole, name: string) => values[name] ?? whole);

/** The source in reading order, split at the watched expressions. */
export const pieces = (example: Example, values: Values): ReadonlyArray<Piece> =>
  fill(example.code, values)
    .split(/[‹›]/)
    .map((text, i) => ({ text, mark: i % 2 === 1 ? (i - 1) / 2 : null }));

/** The source as the reader sees it. */
export const sourceOf = (example: Example, values: Values) =>
  pieces(example, values)
    .map(({ text }) => text)
    .join("");

const PROBE = `effect Trace<T> =
    | Saw(Int, T) -> Unit

fn saw<T>(mark: Int, value: T) -> T {
    Trace<T>.Saw(mark, value)
    value
}`;

/** Whether a watched piece is a whole match arm rather than an expression. */
export const isArm = (text: string) => text.includes(" => ");

const probe = ({ text, mark }: Piece) => {
  if (mark === null) return text;
  // `saw(0, return x)` would leave before it reports, so watch what is returned.
  // Of an arm, watch the result: it is evaluated exactly when the arm is chosen.
  const [, before = "", value = text] = text.match(/^(return |.*? => )(.*)$/s) ?? [];
  return `${before}saw(${mark}, ${value})`;
};

const ARM = /^(\s*)(.+?) \?> (saw\(.*\)) => .*$/;

/**
 * Pattern guards must be pure, so a probe cannot sit inside one. Each guard is instead
 * evaluated by a match of its own just before the real one: the earlier arms are kept,
 * so it is reached exactly when the real guard is.
 */
const watchGuards = (code: string) => {
  const out: Array<string> = [];
  let match: { readonly at: number; readonly head: string; readonly arms: Array<string> } | null =
    null;
  const unwatched = (guard: string) => guard.replace(/^saw\(\d+, (.*)\)$/, "$1");
  for (const line of code.split("\n")) {
    if (/^\s*match .+ \{$/.test(line)) match = { at: out.length, head: line, arms: [] };
    const arm = line.match(ARM);
    if (match === null || arm === null) {
      out.push(line);
      if (match !== null && line.includes(" => ")) {
        match.arms.push(line.replace(/ => .*$/, " => ()"));
      }
      continue;
    }
    const [, indent = "", pattern = "", guard = ""] = arm;
    const before = [
      match.head,
      ...match.arms,
      `${indent}${pattern} => {\n let _ = ${guard}\n}`,
      `${indent}_ => ()`,
      "}",
    ];
    out.splice(match.at, 0, ...before);
    match = { ...match, at: match.at + before.length };
    match.arms.push(`${indent}${pattern} ?> ${unwatched(guard)} => ()`);
    out.push(line.replace(guard, unwatched(guard)));
  }
  return out.join("\n");
};

const submissions = (code: string) => code.split("\n\n");

/** The inputs that run the example with its watched expressions reporting. */
const instrumented = (example: Example, values: Values): ReadonlyArray<string> => [
  PROBE,
  ...submissions(watchGuards(pieces(example, values).map(probe).join(""))),
];

export type Step =
  | { readonly type: "submit"; readonly input: string }
  | { readonly type: "answer"; readonly text: string };

const failed = (result: string): Trace => ({ steps: [], ok: false, result });

/** Evaluate the example, answering each probe as it reports. */
export const trace = Effect.fn("Tour.trace")(function* <E, R>(
  example: Example,
  values: Values,
  run: (step: Step) => Effect.Effect<Outcome, E, R>,
) {
  const steps: Array<Trace["steps"][number]> = [];
  let result = "";
  for (const input of instrumented(example, values)) {
    let out = yield* run({ type: "submit", input });
    while (out.type === "request" && out.effect.startsWith("Trace") && out.op === "Saw") {
      const [mark = "", value = ""] = out.args;
      steps.push({ mark: Number(mark), value });
      out = yield* run({ type: "answer", text: "()" });
    }
    switch (out.type) {
      case "defined":
        break;
      case "value":
        result = out.text;
        break;
      case "error":
        return failed(out.error.message);
      default:
        return failed(`Unexpected ${out.type}`);
    }
  }
  return { steps, ok: true, result } satisfies Trace;
});
