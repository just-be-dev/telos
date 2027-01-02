// The workbench of a UI lesson: the same editor, and beside it a live view in place of the output. What the program draws
// is a page of its own in a frame (live/), which only these lessons load.
import { type Head, Mount } from "@effect/ui";
import { Html } from "@effect/ui/html";
import { Effect, Queue, Schema, Stream } from "effect";
import { UI_URL } from "../source.ts";
import type { ToFrame } from "./live/protocol.ts";
import { LiveEvent, Message, Model } from "./Session.ts";
import { editor, problem, type H } from "./Workbench.ts";

export const LiveModel = Schema.Struct({
  ...Model.fields,
  /** Whether the code was typed just now, which waits for a pause. */
  edited: Schema.Boolean,
  /** False once somebody pressed Stop. */
  running: Schema.Boolean,
  /** The program of this `id` has neither drawn nor ended yet. What came of the one before it stays until then. */
  busy: Schema.Boolean,
  /** Whether there's a program on the screen that can be used, and whether there's anything at all. */
  alive: Schema.Boolean,
  drawn: Schema.Boolean,
});
export type LiveModel = typeof LiveModel.Type;

/** The most that the view grows to by itself, in pixels. From there on it scrolls. */
const TALLEST = 560;

const decode = Schema.decodeUnknownOption(
  Schema.Union([
    ...LiveEvent.members,
    Schema.Struct({ type: Schema.Literal("ready") }),
    Schema.Struct({ type: Schema.Literal("height"), height: Schema.Finite }),
  ]),
);

/** Gives the frame each new program, and the page what came of it. `id` changes when there is one. */
export const AttachLive = Mount.makeStream(
  "AttachLive",
  {
    args: {
      id: Schema.Finite,
      source: Schema.String,
      edited: Schema.Boolean,
      running: Schema.Boolean,
    },
  },
  (node: HTMLElement, args, changes) =>
    Stream.callback<LiveEvent>(
      Effect.fnUntraced(function* (queue) {
        const frame = () => (node instanceof HTMLIFrameElement ? node.contentWindow : null);
        let ready = false;
        let latest = args;
        const send = () => {
          const { id, source, edited, running } = latest;
          const message: ToFrame = running ? { type: "run", id, source, edited } : { type: "stop" };
          if (ready) frame()?.postMessage(message, location.origin);
        };
        const hear = (event: MessageEvent) => {
          if (event.source !== frame() || event.origin !== location.origin) return;
          const message = decode(event.data);
          if (message._tag === "None") return;
          if (message.value.type === "ready") {
            ready = true;
            send();
          } else if (message.value.type === "height") {
            node.style.height = `${Math.min(message.value.height, TALLEST)}px`;
          } else Queue.offerUnsafe(queue, message.value);
        };
        yield* Effect.acquireRelease(
          Effect.sync(() => addEventListener("message", hear)),
          () => Effect.sync(() => removeEventListener("message", hear)),
        );
        yield* Stream.runForEach(changes, (next) =>
          Effect.sync(() => {
            const same = next.id === latest.id && next.running === latest.running;
            latest = next;
            if (!same) send();
          }),
        ).pipe(Effect.forkScoped);
      }),
    ),
);

const status = ({ busy, outcome }: LiveModel) => {
  if (busy) return "Starting";
  if (outcome === null) return "Live";
  if (outcome.type === "error") return "Error";
  return outcome.type === "cancelled" ? "Stopped" : "Finished";
};

/** What there is to say about the program besides what it draws. */
const notice = (h: H, { outcome, alive, drawn, busy }: LiveModel) => {
  // An error stays until the next program is there, so that the view doesn't jump while somebody types.
  if (busy && outcome?.type !== "error") return [];
  switch (outcome?.type) {
    case "error":
      return [
        problem(h, outcome.error),
        alive
          ? h.p.children("Below is your last version that worked. It’s still running.")
          : drawn
            ? h.p.children("Below is the last thing that was drawn. It doesn’t react any more.")
            : null,
      ];
    case "value":
      return [
        h.pre.class("value").children(outcome.text),
        h.p.children(
          "It ended without drawing anything. To draw, call ",
          h.code.children("ui.local"),
          " or ",
          h.code.children("ui.mount"),
          ".",
        ),
      ];
    case "defined":
      return [h.p.children(`Defined ${outcome.names.join(", ")}. Add main() to run it.`)];
    case "empty":
      return [h.p.children("Write a main() that draws something.")];
    case "cancelled":
      return [h.p.children("Press Run to start again.")];
    default:
      return [];
  }
};

const liveView = (h: H, model: LiveModel) => {
  const said = notice(h, model);
  const failed = model.outcome?.type === "error";
  return h.section
    .class("output", "live")
    .attr("aria-label", "Live view")
    .children(
      h.div
        .class("tools")
        .children(
          h.strong.children("Live view"),
          h.span
            .class("status", model.busy ? "" : failed ? "error" : model.outcome ? "" : "waiting")
            .children(status(model)),
        ),
      h.div
        .class("response", said.length === 0 ? "nothing" : "")
        .attr("aria-live", "polite")
        .children(...said),
      h.iframe
        .class("view")
        .attrs({ src: "/tour/live/", title: "What the program draws" })
        .onMount(
          AttachLive({
            id: model.id,
            source: model.source,
            edited: model.edited,
            running: model.running,
          }).pipe(Mount.map((event) => Message.Live({ event }))),
        ),
    );
};

export const uiLink = (h: H) =>
  h.a
    .attr("href", UI_URL)
    .attr("target", "_blank")
    .attr("rel", "noopener")
    .children("More on Telos UI ↗");

export const liveWorkspace = (h: H, model: LiveModel) =>
  h.div
    .class("workbench")
    .children(
      h.div
        .class("panes")
        .children(
          editor(h, model, { stop: model.busy || model.alive, run: !model.busy }),
          liveView(h, model),
        ),
      h.div
        .class("work-foot")
        .children(
          h.span.children(
            "Redraws as you edit",
            h.span.class("keys").children(" · Ctrl / ⌘ + Enter to start again"),
          ),
          uiLink(h),
        ),
    );

interface Options {
  /** The component's name, unique per page. */
  readonly name: string;
  /** The code the editor starts with and Restore brings back. */
  readonly source: string;
  readonly head?: () => ReadonlyArray<ReturnType<typeof Head.title>>;
  readonly view: (h: H, model: LiveModel) => ReturnType<typeof liveWorkspace>;
}

export const liveWorkbench = ({ name, source, head, view }: Options) =>
  Html.component({ name, model: LiveModel, message: Message }).make({
    init: ($) =>
      $.set({
        source,
        rev: 0,
        id: 0,
        outcome: null,
        answering: null,
        answer: "",
        contents: false,
        edited: false,
        running: true,
        busy: true,
        alive: false,
        drawn: false,
      }),
    head,
    update: {
      ToggleContents: ($) => $.evolve({ contents: !$.model.contents }),
      Ignore: ($) => $.model,
      Edit: ($, { text }) =>
        text === $.model.source
          ? $.model
          : $.evolve({
              id: $.model.id + 1,
              source: text,
              edited: true,
              running: true,
              busy: true,
            }),
      Restore: ($) =>
        $.evolve({
          id: $.model.id + 1,
          source,
          rev: $.model.rev + 1,
          edited: false,
          running: true,
          busy: true,
        }),
      Run: ($) => $.evolve({ id: $.model.id + 1, edited: false, running: true, busy: true }),
      Stop: ($) =>
        $.evolve({
          id: $.model.id + 1,
          outcome: { type: "cancelled" },
          running: false,
          busy: false,
          alive: false,
        }),
      Live: ($, { event }) => {
        const current = event.id === $.model.id;
        if (event.type === "drawn")
          return current
            ? $.evolve({ outcome: null, busy: false, alive: true, drawn: true })
            : $.model;
        // An earlier program, still on the screen, can end too while the new one is checked or has an error.
        return current
          ? $.evolve({
              outcome: event.outcome,
              busy: false,
              alive: event.shown,
              // The frame is empty once a program is over without an error.
              drawn: $.model.drawn && event.outcome.type === "error",
            })
          : $.evolve({ alive: event.shown });
      },
      // A live view asks nothing, and its programs answer by `Live`.
      TypeAnswer: ($) => $.model,
      Answer: ($) => $.model,
      Completed: ($) => $.model,
    },
    view,
  });
