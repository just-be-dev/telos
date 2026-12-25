// The REPL page's model and what becomes of it when a program runs, asks and ends. Page.ts sends
// the steps to the worker and shows the model; nothing here knows the DOM or the UI library.
import { Schema } from "effect";
import { EXAMPLES, type Example } from "./examples.ts";
import { DefinitionSchema, OutcomeSchema, type Reply, RequestSchema } from "./schema.ts";

type Outcome = typeof OutcomeSchema.Type;

const EntryOut = Schema.Union([
  Schema.TaggedStruct("Running", {}),
  Schema.TaggedStruct("Done", { outcome: OutcomeSchema }),
  Schema.TaggedStruct("Asking", {
    request: RequestSchema,
    answer: Schema.String,
    error: Schema.NullOr(Schema.String),
    /** A reply is on its way to the worker, which takes no other before its outcome. */
    sent: Schema.Boolean,
  }),
  Schema.TaggedStruct("Divider", { text: Schema.String }),
]);
type EntryOut = typeof EntryOut.Type;

const Entry = Schema.Struct({ id: Schema.Finite, input: Schema.String, out: EntryOut });
export type Entry = typeof Entry.Type;

const Queued = Schema.Struct({ exampleId: Schema.String, index: Schema.Finite });

export const Model = Schema.Struct({
  entries: Schema.Array(Entry),
  defs: Schema.Array(DefinitionSchema),
  nextId: Schema.Finite,
  current: Schema.NullOr(Schema.Finite),
  status: Schema.String,
  timeoutMs: Schema.Finite,
  text: Schema.String,
  rev: Schema.Finite,
  focus: Schema.Finite,
  scroll: Schema.Finite,
  history: Schema.Array(Schema.String),
  historyPos: Schema.Finite,
  draft: Schema.String,
  queued: Schema.NullOr(Queued),
  fromTour: Schema.Boolean,
});
export type Model = typeof Model.Type;

/** The page as it opens; `source` is a program from the tour. */
export const opened = (source: string | null): Model => ({
  entries: [],
  defs: [],
  nextId: 1,
  current: null,
  status: source === null ? "" : "From the tour. Review the code, then press Run.",
  timeoutMs: 5000,
  fromTour: source !== null,
  text: source ?? "1 + 2 * 3",
  rev: 0,
  focus: 0,
  scroll: 0,
  history: [],
  historyPos: 0,
  draft: "",
  queued: null,
});

export const setEditor = (model: Model, text: string): Model => ({
  ...model,
  text,
  rev: model.rev + 1,
  focus: model.focus + 1,
});

export const withEntries = (model: Model, entries: ReadonlyArray<Entry>): Model => ({
  ...model,
  entries,
  scroll: model.scroll + 1,
});

export const setOut = (model: Model, id: number, out: EntryOut): Model =>
  withEntries(
    model,
    model.entries.map((entry) => (entry.id === id ? { ...entry, out } : entry)),
  );

export const findExample = (id: string): Example | undefined => EXAMPLES.find((e) => e.id === id);

export const loadExample = (model: Model, example: Example, index: number): Model => ({
  ...setEditor(model, example.steps[index] ?? ""),
  fromTour: false,
  queued: index + 1 < example.steps.length ? { exampleId: example.id, index: index + 1 } : null,
  status: `${example.title}: step ${index + 1} of ${example.steps.length}. Edit it if you like, then run it.`,
});

/** The entry that asks; none while a reply is on its way, as the worker would take both. */
export const asking = (model: Model) => {
  const entry = model.entries.find((e) => e.id === model.current);
  return entry?.out._tag === "Asking" && !entry.out.sent
    ? { id: entry.id, out: entry.out }
    : undefined;
};

/** `model` once the entry's reply was sent. */
export const replied = (
  model: Model,
  { id, out }: NonNullable<ReturnType<typeof asking>>,
): Model => ({
  ...setOut(model, id, { ...out, error: null, sent: true }),
  status: "running…",
});

/**
 * End the running entry with `outcome`; on success clear the editor and advance an example,
 * unless the editor has something else by now.
 */
export const finish = (model: Model, outcome: Outcome): Model => {
  if (model.current === null) return model;
  const ran = model.entries.find((entry) => entry.id === model.current)?.input;
  const queuedExample = model.queued === null ? undefined : findExample(model.queued.exampleId);
  const done = {
    ...setOut(model, model.current, { _tag: "Done", outcome }),
    current: null,
    status: "",
  };
  const succeeded = outcome.type !== "error" || queuedExample?.expectsErrors === true;
  if (!succeeded || model.text !== ran) return { ...done, focus: done.focus + 1 };
  const cleared = setEditor(done, "");
  if (model.fromTour) {
    const next = { ...cleared, fromTour: false };
    return outcome.type === "defined" && outcome.names.includes("main")
      ? setEditor(next, "main()")
      : next;
  }
  if (cleared.queued !== null && queuedExample !== undefined) {
    return loadExample(cleared, queuedExample, cleared.queued.index);
  }
  return cleared;
};

/** The editor's text runs, as the entry `current`. */
export const started = (model: Model): Model => {
  const history = [...model.history, model.text];
  return withEntries(
    {
      ...model,
      history,
      historyPos: history.length,
      nextId: model.nextId + 1,
      current: model.nextId,
      status: "running…",
    },
    [...model.entries, { id: model.nextId, input: model.text, out: { _tag: "Running" } }],
  );
};

/** The worker's reply to the running entry's last step. Without an end, the entry asks. */
export const completed = (model: Model, id: number, reply: Reply): Model => {
  const { outcome, defs, pending } = reply;
  const next = { ...model, defs };
  const waiting = { status: "waiting for your answer…" };
  if (outcome.type === "request") {
    const out = { _tag: "Asking", request: outcome, answer: "", error: null, sent: false } as const;
    return { ...setOut(next, id, out), ...waiting };
  }
  const entry = model.entries.find((e) => e.id === id);
  if (outcome.type === "error" && pending && entry?.out._tag === "Asking") {
    // A malformed answer: keep the prompt open.
    const out = { ...entry.out, error: outcome.error.message, sent: false };
    return { ...setOut(next, id, out), ...waiting };
  }
  return finish(next, outcome);
};

/** An empty transcript, but for the entry that runs. */
export const cleared = (model: Model): Model => ({
  ...withEntries(
    model,
    model.entries.filter((entry) => entry.id === model.current),
  ),
  focus: model.focus + 1,
});
