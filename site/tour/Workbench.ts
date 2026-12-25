// The editable, runnable Telos example shared by the tour and the landing page: an
// editor that reruns as you type, an output pane that shows the value, an error or a
// request waiting for an answer, and a link that opens the code in the REPL. Each
// page supplies the starting source and wraps `workspace` in its own view.
import { Component, type Head, Mount } from "@effect/ui";
import { Html } from "@effect/ui/html";
import { Layer } from "effect";
import { DrawingOut } from "../../repl/DrawingOut.ts";
import { AttachEditor } from "../../repl/Editor.ts";
import { answerPrompt } from "../../repl/hint.ts";
import { layer } from "../../repl/Interpreter.ts";
import type { RequestSchema } from "../../repl/schema.ts";
import { REPL_PATH } from "../source.ts";
import { Evaluate, Message, Model, start } from "./Session.ts";

export type H = Html.H<typeof Message.Type>;

interface Options {
  /** The component's name, unique per page. */
  readonly name: string;
  /** The code the editor starts with and Restore brings back. */
  readonly source: string;
  readonly head?: () => ReadonlyArray<ReturnType<typeof Head.title>>;
  readonly view: (h: H, model: Model) => ReturnType<typeof workspace>;
}

export const replLink = (h: H, source: string) =>
  h.a
    .attr("href", `${REPL_PATH}#${new URLSearchParams({ tour: source })}`)
    .attr("target", "_blank")
    .attr("rel", "noopener")
    .children("Open in REPL ↗");

const prompt = (h: H, model: Model, request: typeof RequestSchema.Type) => {
  const approval = request.effect === "Approval" && request.op === "Wait";
  const submit = Message.Answer({ text: model.answer });
  const sending = model.outcome === null;
  const { placeholder, help } = answerPrompt(request.expects);
  return h.div.class("prompt-body").children(
    h.pre.children(`${request.effect}.${request.op}(${request.args.join(", ")})`),
    h.p.children(approval ? "Choose a value to resume." : `${help} Press Enter to resume.`),
    h.div.class("answers").children(
      approval && model.outcome?.type !== "error"
        ? ["true", "false"].map((text) =>
            h.button.disabled(sending).on("click", Message.Answer({ text })).children(text),
          )
        : [
            h.input
              .attrs({
                type: "text",
                "aria-label": "Effect answer",
                placeholder,
                autocomplete: "off",
                spellcheck: "false",
              })
              .disabled(sending)
              .value(model.answer)
              .on("input", ({ value }) => Message.TypeAnswer({ text: value }))
              .on("keydown", ({ key }) => (key === "Enter" ? submit : undefined)),
            h.button.class("submit").disabled(sending).on("click", submit).children("Answer"),
          ],
    ),
  );
};

const output = (h: H, model: Model) => {
  const out = model.outcome;
  const request = out?.type === "request" ? out : model.answering;
  const error = out?.type === "error" ? out.error : undefined;
  const status = () => {
    if (!out) return "Running";
    if (request) return "Waiting for you";
    if (error) return "Error";
    if (out.type === "cancelled") return "Stopped";
    if (out.type === "empty") return "Idle";
    return "Finished";
  };
  return h.section
    .class("output")
    .attrs({ "aria-label": "Output", "aria-live": "polite" })
    .children(
      h.div
        .class("tools")
        .children(
          h.strong.children("Output"),
          h.span.class("status", error ? "error" : request ? "waiting" : "").children(status()),
        ),
      h.div
        .class("response")
        .children(
          request ? prompt(h, model, request) : null,
          error
            ? h.div
                .class("problem")
                .children(
                  ...(error.drawing
                    ? [DrawingOut(h, error, error.drawing)]
                    : [
                        h.strong.children(
                          `${error.kind} error`,
                          error.inDefinition ? ` in ${error.inDefinition}` : "",
                          error.line ? ` · ${error.line}:${error.col ?? 1}` : "",
                        ),
                        h.pre.children(error.message),
                      ]),
                  error.hint ? h.p.children(error.hint) : null,
                )
            : null,
          out?.type === "value" ? h.pre.class("value").children(out.text) : null,
          out?.type === "defined"
            ? h.p.children(`Defined ${out.names.join(", ")}. Add main() to run it.`)
            : null,
          out?.type === "empty" ? h.p.children("Type an expression to see its value.") : null,
          out?.type === "cancelled" ? h.p.children("Press Run to start again.") : null,
        ),
    );
};

export const workspace = (h: H, model: Model) => {
  const running = model.outcome === null;
  const waiting = model.outcome?.type === "request" || model.answering !== null;
  return h.div.class("workbench").children(
    h.div.class("panes").children(
      h.section
        .class("source")
        .attrs({ "aria-label": "Editable example" })
        .children(
          h.div
            .class("tools")
            .children(
              h.strong.children("Editor"),
              h.button.class("restore").on("click", Message.Restore()).children("Restore"),
              running || waiting
                ? h.button.class("stop").on("click", Message.Stop()).children("Stop")
                : null,
              !running
                ? h.button
                    .class("run")
                    .attr("aria-label", "Run")
                    .on("click", Message.Run())
                    .children("Run")
                : null,
            ),
          h.div
            .class("editor")
            .attr("data-tour", "true")
            .onMount(
              AttachEditor({ text: model.source, rev: model.rev, focus: 0 }).pipe(
                Mount.map((event) => {
                  switch (event._tag) {
                    case "Changed":
                      return Message.Edit({ text: event.text });
                    case "Run":
                      return Message.Run();
                    case "Stop":
                      return Message.Stop();
                    case "History":
                      return Message.Ignore();
                  }
                }),
              ),
            ),
        ),
      output(h, model),
    ),
    h.div
      .class("work-foot")
      .children(
        h.span.children(
          "Runs as you edit",
          h.span.class("keys").children(" · Ctrl / ⌘ + Enter to rerun"),
        ),
        replLink(h, model.source),
      ),
  );
};

export const workbench = ({ name, source, head, view }: Options) =>
  Html.component({ name, model: Model, message: Message })
    .make({
      init: ($) =>
        $.set({
          source,
          rev: 0,
          id: 0,
          outcome: null,
          answering: null,
          answer: "",
          contents: false,
        }).run(start(source, 0)),
      head,
      update: {
        ToggleContents: ($) => $.evolve({ contents: !$.model.contents }),
        Ignore: ($) => $.model,
        Edit: ($, { text }) => {
          if (text === $.model.source) return $.model;
          const id = $.model.id + 1;
          return $.evolve({ id, source: text, outcome: null, answering: null }).run(
            start(text, id, true),
          );
        },
        Restore: ($) => {
          const id = $.model.id + 1;
          return $.evolve({
            id,
            source,
            rev: $.model.rev + 1,
            outcome: null,
            answering: null,
            answer: "",
          }).run(start(source, id));
        },
        Run: ($) => {
          const id = $.model.id + 1;
          return $.evolve({ id, outcome: null, answering: null }).run(start($.model.source, id));
        },
        Stop: ($) => {
          const id = $.model.id + 1;
          return $.evolve({ id, outcome: { type: "cancelled" }, answering: null, answer: "" }).run(
            Evaluate.make({ id, action: { _tag: "Stop" } }),
          );
        },
        TypeAnswer: ($, { text }) => $.evolve({ answer: text }),
        Answer: ($, { text }) => {
          const request = $.model.outcome?.type === "request" ? $.model.outcome : $.model.answering;
          if (!request || !$.model.outcome) return $.model;
          const id = $.model.id + 1;
          return $.evolve({ id, answering: request, outcome: null }).run(
            Evaluate.make({ id, action: { _tag: "Answer", text } }),
          );
        },
        Completed: ($, { id, outcome, pending }) => {
          if (id !== $.model.id) return $.model;
          const retry = pending && outcome.type === "error";
          return $.evolve({
            outcome,
            answering: retry ? $.model.answering : null,
            // Keep a draft through edits (including transient syntax errors) and rejected answers.
            answer:
              retry ||
              (!$.model.answering && (outcome.type === "request" || outcome.type === "error"))
                ? $.model.answer
                : "",
          });
        },
      },
      view,
    })
    .pipe(
      Component.provide(
        Evaluate.layer.pipe(
          Layer.provide(layer(() => new Worker("/repl/worker.js", { type: "module" }))),
        ),
      ),
    );
