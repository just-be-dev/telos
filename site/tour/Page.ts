import { Component, Head, Mount } from "@effect/ui";
import { Html } from "@effect/ui/html";
import { Layer } from "effect";
import { AttachEditor } from "../../repl/Editor.ts";
import { answerPrompt } from "../../repl/hint.ts";
import { layer } from "../../repl/Interpreter.ts";
import type { RequestSchema } from "../../repl/schema.ts";
import { GITHUB_URL, REPL_PATH } from "../source.ts";
import { type Lesson, lessons, pathFor } from "./lessons.ts";
import { Evaluate, Message, Model, start } from "./Session.ts";

const Def = Html.component({ name: "Tour", model: Model, message: Message });
type H = Html.H<typeof Message.Type>;
const number = (n: number) => String(n).padStart(2, "0");
const inline = (h: H, text: string) =>
  text.split("`").map((part, i) => (i % 2 === 0 ? part : h.code.children(part)));
const replLink = (h: H, source: string) =>
  h.a
    .attr("href", `${REPL_PATH}#${new URLSearchParams({ tour: source })}`)
    .attr("target", "_blank")
    .attr("rel", "noopener")
    .children("Open in REPL ↗");

const contents = (h: H, current: Lesson, expanded: boolean) =>
  h.nav
    .class("contents", expanded ? "expanded" : "collapsed")
    .attr("aria-label", "Tour contents")
    .children(
      h.button
        .class("toggle")
        .attrs({ "aria-expanded": String(expanded), "aria-controls": "lessons" })
        .on("click", Message.ToggleContents())
        .children("Contents", expanded ? " −" : " +"),
      h.div.attr("id", "lessons").children(
        h.div.class("contents-title").children("Contents"),
        lessons.map((item, i) =>
          h.div.children(
            lessons[i - 1]?.group !== item.group ? h.div.class("group").children(item.group) : null,
            h.a
              .attr("href", pathFor(item))
              .attr("aria-current", item === current ? "page" : undefined)
              .children(h.span.children(number(i + 1)), item.title),
          ),
        ),
      ),
    );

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
                  h.strong.children(
                    `${error.kind} error`,
                    error.inDefinition ? ` in ${error.inDefinition}` : "",
                    error.line ? ` · ${error.line}:${error.col ?? 1}` : "",
                  ),
                  h.pre.children(error.message),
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

const workspace = (h: H, model: Model) => {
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

const lessonPage = (h: H, model: Model, lesson: Lesson) => {
  const i = lessons.indexOf(lesson);
  const prev = lessons[i - 1];
  const next = lessons[i + 1];
  return h.div.class("tour").children(
    h.a.class("skip").attr("href", "#lesson").children("Skip to lesson"),
    h.header
      .class("masthead")
      .children(
        h.a.attr("href", "/").children(h.img.attrs({ src: "/lockup.svg", alt: "Telos" })),
        h.span.children("Language tour"),
        h.a.attr("href", REPL_PATH).children("REPL"),
        h.a.attr("href", GITHUB_URL).children("GitHub ↗"),
      ),
    h.div.class("layout").children(
      contents(h, lesson, model.contents),
      h.main.attr("id", "lesson").children(
        h.div
          .class("progress")
          .children(
            `Lesson ${number(i + 1)} / ${lessons.length}`,
            h.span
              .attr("aria-hidden", "true")
              .children(lessons.map((_, n) => h.span.class(n <= i ? "filled" : "empty"))),
          ),
        h.h1.children(lesson.title),
        h.p.children(inline(h, lesson.intro)),
        h.p.children(inline(h, lesson.explanation)),
        workspace(h, model),
        h.div
          .class("challenge")
          .children(h.strong.children("Try this"), h.span.children(inline(h, lesson.challenge))),
        h.nav
          .class("paging")
          .attr("aria-label", "Lesson navigation")
          .children(
            prev
              ? h.a.attr("href", pathFor(prev)).children("← Previous", h.span.children(prev.title))
              : null,
            next
              ? h.a
                  .class("next")
                  .attr("href", pathFor(next))
                  .children(h.span.children(next.title), "Next →")
              : replLink(h, model.source),
          ),
      ),
    ),
  );
};

export const tour = (lesson: Lesson) =>
  Def.make({
    init: ($) =>
      $.set({
        source: lesson.source,
        rev: 0,
        id: 0,
        outcome: null,
        answering: null,
        answer: "",
        contents: false,
      }).run(start(lesson.source, 0)),
    head: () => [Head.title(`${lesson.title} · Telos tour`)],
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
          source: lesson.source,
          rev: $.model.rev + 1,
          outcome: null,
          answering: null,
          answer: "",
        }).run(start(lesson.source, id));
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
    view: (h, model) => lessonPage(h, model, lesson),
  }).pipe(
    Component.provide(
      Evaluate.layer.pipe(
        Layer.provide(layer(() => new Worker("/repl/worker.js", { type: "module" }))),
      ),
    ),
  );
