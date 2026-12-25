// The REPL page, as an Effect UI component. The interpreter runs in a worker
// behind the Interpreter service; this file is the Model, the messages and the
// view. All user text reaches the DOM as text children, never as HTML.
import { Command, Component, Head, Mount, UiSchema } from "@effect/ui";
import { Html, HtmlCommand, HtmlHead } from "@effect/ui/html";
import { Effect, Layer, Schema } from "effect";
import { AttachEditor, FollowEnd } from "./Editor.ts";
import { highlighted } from "../site/highlight.ts";
import { DrawingOut } from "./DrawingOut.ts";
import { EXAMPLES, type Example } from "./examples.ts";
import { answerPrompt } from "./hint.ts";
import {
  Interpreter,
  type Step as InterpreterStep,
  StepTimedOut,
  WorkerCrashed,
  browserLayer,
} from "./Interpreter.ts";
import {
  DefinitionSchema,
  FromWorkerSchema,
  OutcomeSchema,
  ReplErrorSchema,
  RequestSchema,
  RequestViewSchema,
} from "./schema.ts";

type Request = typeof RequestSchema.Type;
type RequestView = typeof RequestViewSchema.Type;
type Outcome = typeof OutcomeSchema.Type;
type ReplError = typeof ReplErrorSchema.Type;
type Def = typeof DefinitionSchema.Type;

// --- schemas -----------------------------------------------------------------

const EntryOut = Schema.Union([
  Schema.TaggedStruct("Running", {}),
  Schema.TaggedStruct("Done", { outcome: OutcomeSchema }),
  Schema.TaggedStruct("Asking", {
    request: RequestSchema,
    answer: Schema.String,
    error: Schema.NullOr(Schema.String),
  }),
  Schema.TaggedStruct("Divider", { text: Schema.String }),
]);
type EntryOut = typeof EntryOut.Type;

const Entry = Schema.Struct({ id: Schema.Finite, input: Schema.String, out: EntryOut });
type Entry = typeof Entry.Type;

const Queued = Schema.Struct({ exampleId: Schema.String, index: Schema.Finite });

const Step = Schema.Union([
  Schema.TaggedStruct("Submit", { input: Schema.String }),
  Schema.TaggedStruct("Answer", { text: Schema.String }),
  Schema.TaggedStruct("Choose", { index: Schema.Finite }),
  Schema.TaggedStruct("Cancel", {}),
  Schema.TaggedStruct("Abort", { message: Schema.String }),
  Schema.TaggedStruct("Reset", {}),
]);

const Message = UiSchema.TaggedEnum({
  EditorChanged: { text: Schema.String },
  RequestedRun: {},
  RequestedStop: {},
  RequestedHistory: { delta: Schema.Finite },
  ClickedReset: {},
  ClickedClear: {},
  ChangedTimeout: { value: Schema.String },
  ClickedExample: { id: Schema.String },
  ClickedDef: { name: Schema.String },
  ClickedEditAgain: { id: Schema.Finite },
  ChangedAnswer: { text: Schema.String },
  SubmittedAnswer: {},
  ClickedWaiting: { index: Schema.Finite },
  ClickedCancelAsk: {},
  CompletedStep: { id: Schema.Finite, reply: FromWorkerSchema },
  FailedStep: {
    id: Schema.Finite,
    kind: Schema.Literals(["runtime", "internal"]),
    message: Schema.String,
  },
  CompletedReset: {},
  FocusedField: {},
});

const Model = Schema.Struct({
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
type Model = typeof Model.Type;

const Def = Html.component({ name: "Repl", model: Model, message: Message });

// --- the interpreter as a command -------------------------------------------

/** One step against the worker. "switch": a new step (Stop, Reset) interrupts the one in flight. */
export class RunStep extends Command.Service<RunStep>()("repl/RunStep", {
  args: { id: Schema.Finite, step: Step, timeoutMs: Schema.Finite },
  success: Message,
  mode: "switch",
}) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const interpreter = yield* Interpreter;
      return ({ id, step, timeoutMs }) => {
        switch (step._tag) {
          case "Abort":
            return interpreter
              .restart()
              .pipe(Effect.as(Message.FailedStep({ id, kind: "runtime", message: step.message })));
          case "Reset":
            return interpreter.restart([]).pipe(Effect.as(Message.CompletedReset()));
          case "Submit":
          case "Answer":
          case "Choose":
          case "Cancel": {
            const request: InterpreterStep =
              step._tag === "Submit"
                ? { type: "submit", input: step.input }
                : step._tag === "Answer"
                  ? { type: "answer", text: step.text }
                  : step._tag === "Choose"
                    ? { type: "choose", index: step.index }
                    : { type: "cancel" };
            return interpreter.step(request, timeoutMs).pipe(
              Effect.map((reply) => Message.CompletedStep({ id, reply })),
              Effect.catchTags({
                "Repl.StepTimedOut": (error: StepTimedOut) =>
                  Effect.succeed(
                    Message.FailedStep({
                      id,
                      kind: "runtime",
                      message: `Timed out after ${error.ms / 1000} s. The interpreter was restarted; definitions are kept.`,
                    }),
                  ),
                "Repl.WorkerCrashed": (error: WorkerCrashed) =>
                  Effect.succeed(
                    Message.FailedStep({ id, kind: "internal", message: error.message }),
                  ),
              }),
            );
          }
        }
      };
    }),
  );
}

const AnswerInput = Html.ref("AnswerInput", "input");

// --- model helpers ------------------------------------------------------------

// Source stays in the fragment, never in the request. Only a user action runs it.
const tourSource = new URLSearchParams(globalThis.location?.hash.slice(1)).get("tour");

const setEditor = (model: Model, text: string): Model => ({
  ...model,
  text,
  rev: model.rev + 1,
  focus: model.focus + 1,
});

const withEntries = (model: Model, entries: ReadonlyArray<Entry>): Model => ({
  ...model,
  entries,
  scroll: model.scroll + 1,
});

const setOut = (model: Model, id: number, out: EntryOut): Model =>
  withEntries(
    model,
    model.entries.map((entry) => (entry.id === id ? { ...entry, out } : entry)),
  );

const findExample = (id: string): Example | undefined => EXAMPLES.find((e) => e.id === id);

const loadExample = (model: Model, example: Example, index: number): Model => ({
  ...setEditor(model, example.steps[index] ?? ""),
  fromTour: false,
  queued: index + 1 < example.steps.length ? { exampleId: example.id, index: index + 1 } : null,
  status: `${example.title}: step ${index + 1} of ${example.steps.length}. Edit it if you like, then run it.`,
});

/** End the running entry with `outcome`; clear the editor and advance an example on success. */
const finish = (model: Model, outcome: Outcome): Model => {
  if (model.current === null) return model;
  const queuedExample = model.queued === null ? undefined : findExample(model.queued.exampleId);
  const done = {
    ...setOut(model, model.current, { _tag: "Done", outcome }),
    current: null,
    status: "",
  };
  const cleared =
    outcome.type !== "error" || queuedExample?.expectsErrors === true
      ? setEditor(done, "")
      : { ...done, focus: done.focus + 1 };
  if (model.fromTour && outcome.type !== "error") {
    const next = { ...cleared, fromTour: false };
    return outcome.type === "defined" && outcome.names.includes("main")
      ? setEditor(next, "main()")
      : next;
  }
  if (cleared.queued !== null && queuedExample !== undefined && cleared.text === "") {
    return loadExample(cleared, queuedExample, cleared.queued.index);
  }
  return cleared;
};

const failure = (kind: ReplError["kind"], message: string): Outcome => ({
  type: "error",
  error: { kind, message },
});

// --- view ---------------------------------------------------------------------

const callOf = (request: Request | RequestView): string =>
  `${request.effect}.${request.op}${request.args.length > 0 ? `(${request.args.join(", ")})` : ""}`;

/** `Log.Ev("a") in task 0.1`: a request with the task that made it, when there are tasks. */
const taskCallOf = (request: Request | RequestView): string =>
  request.task === undefined ? callOf(request) : `${callOf(request)} in task ${request.task}`;

/** The requests the runtime withdrew (a cancelled task, a lost `Wait` alternative). */
const WithdrawnOut = (
  h: Html.H<typeof Message.Type>,
  withdrawn: ReadonlyArray<RequestView> | undefined,
) =>
  withdrawn !== undefined &&
  withdrawn.length > 0 &&
  h.div
    .class("withdrawn")
    .children(`Withdrawn by the runtime: ${withdrawn.map(taskCallOf).join(", ")}.`);

const errorSource = (model: Model, entry: Entry, error: ReplError): string | undefined =>
  error.inDefinition !== undefined
    ? model.defs.find((d) => d.name === error.inDefinition)?.source
    : entry.input;

const ErrorOut = (h: Html.H<typeof Message.Type>, model: Model, entry: Entry, error: ReplError) => {
  if (error.drawing !== undefined) {
    return h.div
      .class("out", "error")
      .children(
        DrawingOut(h, error, error.drawing),
        error.hint !== undefined && h.div.class("hint").children(error.hint),
      );
  }
  const source = errorSource(model, entry, error);
  const lineText = error.line === undefined ? undefined : source?.split("\n")[error.line - 1];
  const where =
    error.line === undefined
      ? undefined
      : error.inDefinition !== undefined
        ? `in the definition of ${error.inDefinition}, line ${error.line}, column ${error.col}`
        : `line ${error.line}, column ${error.col}`;
  const col =
    lineText !== undefined && error.col !== undefined
      ? Math.min(Math.max(error.col - 1, 0), lineText.length)
      : undefined;
  return h.div
    .class("out", "error")
    .children(
      h.div.class("msg").children(`${error.kind} error: ${error.message}`),
      where !== undefined && h.div.class("where").children(where),
      lineText !== undefined &&
        col !== undefined &&
        h.pre
          .class("excerpt")
          .children(
            lineText.slice(0, col),
            h.b.children(lineText.slice(col, col + 1) || "⏎"),
            lineText.slice(col + 1),
          ),
      error.hint !== undefined && h.div.class("hint").children(error.hint),
    );
};

const OutcomeOut = (
  h: Html.H<typeof Message.Type>,
  model: Model,
  entry: Entry,
  outcome: Outcome,
) => {
  switch (outcome.type) {
    case "empty":
      return h.div.class("out", "defined").children("Nothing to run.");
    case "defined":
      return h.div
        .class("out", "defined")
        .children("defined ", h.b.children(outcome.names.join(", ")));
    case "value":
      return h.div
        .class("out", "value")
        .children(h.pre.children(outcome.text), WithdrawnOut(h, outcome.withdrawn));
    case "cancelled":
      return h.div
        .class("out", "defined")
        .children(
          "Cancelled: the effect operation was not answered.",
          WithdrawnOut(h, outcome.withdrawn),
        );
    case "error":
      return ErrorOut(h, model, entry, outcome.error);
    case "request":
      return h.div.class("out", "defined").children(callOf(outcome));
  }
};

const EntryView = (h: Html.H<typeof Message.Type>, model: Model, entry: Entry) => {
  const out = entry.out;
  if (out._tag === "Divider") {
    return h.div.key(`e${entry.id}`).class("divider").children(out.text);
  }
  return h.div
    .key(`e${entry.id}`)
    .class("entry")
    .children(
      h.div.class("in").children(
        h.span.class("prompt").attr("aria-hidden", "true").children("›"),
        h.pre.class("code-in").children(...highlighted(h, entry.input)),
        h.button
          .class("reuse")
          .attr("type", "button")
          .on("click", Message.ClickedEditAgain({ id: entry.id }))
          .children("edit again"),
      ),
      out._tag === "Running"
        ? h.div.class("out", "running").children("running…")
        : out._tag === "Done"
          ? OutcomeOut(h, model, entry, out.outcome)
          : h.div.class("out", "ask").children(
              WithdrawnOut(h, out.request.withdrawn),
              h.div.children(
                "No handler for ",
                h.span.class("request").children(taskCallOf(out.request)),
                ". The host (you) must answer:",
              ),
              out.request.waiting !== undefined &&
                out.request.waiting.length > 0 &&
                h.div
                  .class("waiting")
                  .children(
                    "Also waiting (answer one of these instead):",
                    h.ul.children(
                      ...out.request.waiting.map((w, index) =>
                        h.li.children(
                          h.button
                            .class("choose")
                            .attr("type", "button")
                            .on("click", Message.ClickedWaiting({ index }))
                            .children(taskCallOf(w)),
                        ),
                      ),
                    ),
                  ),
              h.div.class("answer-help").children(answerPrompt(out.request.expects).help),
              h.div.class("answer-row").children(
                h.input
                  .ref(AnswerInput)
                  .attrs({
                    type: "text",
                    placeholder: answerPrompt(out.request.expects).placeholder,
                    "aria-label": `Answer for ${callOf(out.request)}`,
                    autocomplete: "off",
                    spellcheck: "false",
                  })
                  .value(out.answer)
                  .on("input", ({ value }) => Message.ChangedAnswer({ text: value }))
                  .on(
                    "keydown",
                    ({ key }) => (key === "Enter" ? Message.SubmittedAnswer() : undefined),
                    {
                      preventDefault: true,
                    },
                  ),
                h.button
                  .class("primary")
                  .attr("type", "button")
                  .on("click", Message.SubmittedAnswer())
                  .children("Answer"),
                h.button
                  .attr("type", "button")
                  .on("click", Message.ClickedCancelAsk())
                  .children("Cancel"),
              ),
              out.error !== null && h.div.class("err").attr("role", "alert").children(out.error),
            ),
    );
};

const TIMEOUTS: ReadonlyArray<readonly [string, string]> = [
  ["2000", "2 s"],
  ["5000", "5 s"],
  ["15000", "15 s"],
  ["60000", "60 s"],
];

// --- the component ------------------------------------------------------------

const PageNoDeps = Def.make({
  init: () => ({
    entries: [],
    defs: [],
    nextId: 1,
    current: null,
    status: tourSource === null ? "" : "From the tour. Review the code, then press Run.",
    timeoutMs: 5000,
    fromTour: tourSource !== null,
    text: tourSource ?? "1 + 2 * 3",
    rev: 0,
    focus: 0,
    scroll: 0,
    history: [],
    historyPos: 0,
    draft: "",
    queued: null,
  }),
  update: {
    EditorChanged: ($, { text }) => $.evolve({ text }),
    RequestedRun: ($) => {
      const { model } = $;
      if (model.current !== null || model.text.trim() === "") return $.model;
      const id = model.nextId;
      const history = [...model.history, model.text];
      const next = withEntries(
        {
          ...model,
          history,
          historyPos: history.length,
          nextId: id + 1,
          current: id,
          status: "running…",
        },
        [...model.entries, { id, input: model.text, out: { _tag: "Running" } }],
      );
      return $.evolve(next).run(
        RunStep.make({
          id,
          step: { _tag: "Submit", input: model.text },
          timeoutMs: model.timeoutMs,
        }),
      );
    },
    RequestedStop: ($) =>
      $.model.current === null
        ? $.model
        : $.run(
            RunStep.make({
              id: $.model.current,
              step: {
                _tag: "Abort",
                message: "Stopped. The interpreter was restarted; definitions are kept.",
              },
              timeoutMs: $.model.timeoutMs,
            }),
          ),
    RequestedHistory: ($, { delta }) => {
      const m = $.model;
      const draft = m.historyPos === m.history.length ? m.text : m.draft;
      const pos = Math.min(Math.max(m.historyPos + delta, 0), m.history.length);
      return $.evolve({
        ...setEditor(m, pos === m.history.length ? draft : (m.history[pos] ?? "")),
        draft,
        historyPos: pos,
      });
    },
    ClickedReset: ($) => {
      const m = $.model;
      const stopped = m.current === null ? m : finish(m, failure("runtime", "Stopped by reset."));
      const next = withEntries(
        {
          ...stopped,
          defs: [],
          queued: null,
          fromTour: false,
          status: "Session reset.",
          focus: stopped.focus + 1,
        },
        [
          ...stopped.entries,
          {
            id: stopped.nextId,
            input: "",
            out: { _tag: "Divider", text: "— session reset: all definitions forgotten —" },
          },
        ],
      );
      return $.evolve({ ...next, nextId: next.nextId + 1 }).run(
        RunStep.make({ id: 0, step: { _tag: "Reset" }, timeoutMs: m.timeoutMs }),
      );
    },
    ClickedClear: ($) => $.evolve({ ...withEntries($.model, []), focus: $.model.focus + 1 }),
    ChangedTimeout: ($, { value }) => $.evolve({ timeoutMs: Number(value) }),
    ClickedExample: ($, { id }) => {
      const example = findExample(id);
      return example === undefined ? $.model : $.evolve(loadExample($.model, example, 0));
    },
    ClickedDef: ($, { name }) => {
      const def = $.model.defs.find((d) => d.name === name);
      return def === undefined ? $.model : $.evolve(setEditor($.model, def.source));
    },
    ClickedEditAgain: ($, { id }) => {
      const entry = $.model.entries.find((e) => e.id === id);
      return entry === undefined ? $.model : $.evolve(setEditor($.model, entry.input));
    },
    ChangedAnswer: ($, { text }) => {
      const id = $.model.current;
      const entry = $.model.entries.find((e) => e.id === id);
      return entry?.out._tag === "Asking" && id !== null
        ? $.evolve(setOut($.model, id, { ...entry.out, answer: text }))
        : $.model;
    },
    SubmittedAnswer: ($) => {
      const id = $.model.current;
      const entry = $.model.entries.find((e) => e.id === id);
      if (entry?.out._tag !== "Asking" || id === null) return $.model;
      return $.evolve(setOut($.model, id, { ...entry.out, error: null })).run(
        RunStep.make({
          id,
          step: { _tag: "Answer", text: entry.out.answer },
          timeoutMs: $.model.timeoutMs,
        }),
      );
    },
    ClickedWaiting: ($, { index }) =>
      $.model.current === null
        ? $.model
        : $.run(
            RunStep.make({
              id: $.model.current,
              step: { _tag: "Choose", index },
              timeoutMs: $.model.timeoutMs,
            }),
          ),
    ClickedCancelAsk: ($) =>
      $.model.current === null
        ? $.model
        : $.run(
            RunStep.make({
              id: $.model.current,
              step: { _tag: "Cancel" },
              timeoutMs: $.model.timeoutMs,
            }),
          ),
    CompletedStep: ($, { id, reply }) => {
      const m = $.model;
      if (m.current !== id) return m;
      const withDefs: Model = { ...m, defs: reply.defs };
      const { outcome } = reply;
      if (outcome.type === "request") {
        return $.evolve({
          ...setOut(withDefs, id, { _tag: "Asking", request: outcome, answer: "", error: null }),
          status: "waiting for your answer…",
        }).run(HtmlCommand.focus(AnswerInput, () => Message.FocusedField()));
      }
      const entry = m.entries.find((e) => e.id === id);
      if (outcome.type === "error" && reply.pending && entry?.out._tag === "Asking") {
        // A malformed answer: keep the prompt open.
        return $.evolve(setOut(withDefs, id, { ...entry.out, error: outcome.error.message }));
      }
      return $.evolve(finish(withDefs, outcome));
    },
    FailedStep: ($, { id, kind, message }) =>
      $.model.current === id ? $.evolve(finish($.model, failure(kind, message))) : $.model,
    CompletedReset: ($) => $.model,
    FocusedField: ($) => $.model,
  },
  head: () => [
    Head.title("Telos REPL"),
    HtmlHead.lang("en"),
    HtmlHead.meta({ name: "description", content: "Run Telos in your browser." }),
  ],
  view: (h, model) => {
    const busy = model.current !== null;
    return h.div.class("app").children(
      h.header.class("top").children(
        h.nav
          .class("bar")
          .attr("aria-label", "Telos")
          .children(
            h.a
              .class("brand")
              .attr("href", "/")
              .children(h.img.attr("src", "/lockup.svg").attr("alt", "Telos")),
            h.a.class("link").attr("href", "/").children("About"),
            h.a
              .class("link", "current")
              .attr("href", "/repl/")
              .attr("aria-current", "page")
              .children("REPL"),
            h.a
              .class("link")
              .attr("href", "https://github.com/just-be-dev/telos")
              .children("GitHub"),
          ),
        h.div.class("toolbar").children(
          h.label.children(
            "Timeout ",
            h.select
              .attr("id", "timeout")
              .value(String(model.timeoutMs))
              .on("change", ({ value }) => Message.ChangedTimeout({ value }))
              .children(
                TIMEOUTS.map(([value, label]) =>
                  h.option.key(value).attr("value", value).children(label),
                ),
              ),
          ),
          h.button
            .attr("type", "button")
            .attr("title", "Stop the running program (Esc)")
            .disabled(!busy)
            .on("click", Message.RequestedStop())
            .children("Stop"),
          h.button
            .attr("type", "button")
            .attr("title", "Forget all definitions and restart the interpreter")
            .on("click", Message.ClickedReset())
            .children("Reset session"),
          h.button
            .attr("type", "button")
            .attr("title", "Clear the transcript (keeps definitions)")
            .on("click", Message.ClickedClear())
            .children("Clear transcript"),
        ),
      ),
      h.main.children(
        h.aside.children(
          h.section.children(
            h.h2.children("Examples"),
            h.ul.class("list").children(
              EXAMPLES.map((ex) =>
                h.li.key(ex.id).children(
                  h.button
                    .attr("type", "button")
                    .on("click", Message.ClickedExample({ id: ex.id }))
                    .children(
                      h.span.class("t").children(ex.title),
                      h.span.class("b").children(ex.blurb),
                    ),
                ),
              ),
            ),
          ),
          h.section.children(
            h.h2.children("Session definitions"),
            h.ul.class("list").children(
              model.defs.map((d: Def) =>
                h.li.key(d.name).children(
                  h.button
                    .attr("type", "button")
                    .attr("title", "Load this definition into the editor")
                    .on("click", Message.ClickedDef({ name: d.name }))
                    .children(h.span.class("kind").children(d.kind), d.name),
                ),
              ),
            ),
            model.defs.length === 0 &&
              h.p
                .class("muted")
                .children(
                  "None yet. Define a ",
                  h.code.children("fn"),
                  ", ",
                  h.code.children("effect"),
                  ", ",
                  h.code.children("impl"),
                  ", ",
                  h.code.children("error"),
                  " or ",
                  h.code.children("machine"),
                  ".",
                ),
          ),
          h.p
            .class("note")
            .children(
              "Definitions stay for later inputs. ",
              h.code.children("let"),
              " bindings and handler state do not.",
            ),
        ),
        h.section.class("console").children(
          h.div
            .attr("id", "transcript")
            .attr("aria-live", "polite")
            .onMount(
              FollowEnd({ tick: model.scroll }).pipe(Mount.map(() => Message.FocusedField())),
            )
            .children(model.entries.map((entry) => EntryView(h, model, entry))),
          h.div.class("editor-block").children(
            h.div.class("editor-row").children(
              h.span.class("prompt").attr("aria-hidden", "true").children("›"),
              h.div.class("editor").onMount(
                AttachEditor({ text: model.text, rev: model.rev, focus: model.focus }).pipe(
                  Mount.map((event) => {
                    switch (event._tag) {
                      case "Changed":
                        return Message.EditorChanged({ text: event.text });
                      case "Run":
                        return Message.RequestedRun();
                      case "Stop":
                        return Message.RequestedStop();
                      case "History":
                        return Message.RequestedHistory({ delta: event.delta });
                    }
                  }),
                ),
              ),
            ),
            h.div
              .class("editor-bar")
              .children(
                h.span
                  .class("muted")
                  .attr("id", "status")
                  .attr("role", "status")
                  .children(model.status),
                h.span
                  .class("muted", "keys")
                  .children(
                    h.kbd.children("Ctrl/⌘"),
                    "+",
                    h.kbd.children("Enter"),
                    " run · ",
                    h.kbd.children("Alt"),
                    "+",
                    h.kbd.children("↑"),
                    "/",
                    h.kbd.children("↓"),
                    " history · ",
                    h.kbd.children("Tab"),
                    " indent",
                  ),
                h.button
                  .class("primary")
                  .attr("type", "button")
                  .disabled(busy)
                  .on("click", Message.RequestedRun())
                  .children("Run"),
              ),
          ),
        ),
      ),
    );
  },
});

export const Repl = PageNoDeps.pipe(
  Component.provide(RunStep.layer.pipe(Layer.provide(browserLayer))),
);
