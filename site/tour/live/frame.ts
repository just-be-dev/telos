// The live view of the tour: a page in a frame that shows what a UI program draws. The program runs in a worker, one for
// each, and this draws with the renderer of lib/ui. ./protocol.ts has what the two say to each other and to the tour.
//
// A new program takes over once it draws. Until then, and if it's refused, the one before it stays and goes on.
import { audit, type DomEvent, type HostNode } from "../../../lib/ui/host/nodes.ts";
import { Renderer } from "../../../lib/ui/host/renderer.ts";
import type { Outcome } from "../../../repl/engine.ts";
import type { FromFrame, FromWorker, ToFrame, ToWorker } from "./protocol.ts";

/** How long somebody has to stop typing before their program runs, as in the other lessons. */
const PAUSE = 350;
/** How long a program may be busy before it counts as stuck, and how often that's checked. */
const STUCK = 5_000;
const CHECK = 1_000;

const view = document.body.appendChild(document.createElement("div"));
view.id = "view";

const tell = (message: FromFrame): void => parent.postMessage(message, location.origin);

const stuck: Outcome = {
  type: "error",
  error: {
    kind: "runtime",
    message: `Stopped after ${STUCK / 1000} seconds without a break. Check for a loop that never ends.`,
  },
};

/** What's on the screen. */
let shown: Program | undefined;
/** What is to take its place once it draws. */
let coming: Program | undefined;

class Program {
  readonly id: number;
  readonly #worker = new Worker("/tour/live/worker.js", { type: "module" });
  readonly #root = document.createElement("div");
  readonly #renderer: Renderer;
  readonly #events: Array<DomEvent> = [];
  /** Whether the program waits for an event. */
  #waits = false;
  #ended = false;
  #timer: ReturnType<typeof setTimeout> | undefined;

  constructor(id: number, source: string) {
    this.id = id;
    this.#renderer = new Renderer(this.#root, (event) => this.#report(event));
    this.#worker.addEventListener("message", ({ data }: MessageEvent<FromWorker>) =>
      this.#hear(data),
    );
    this.#worker.addEventListener("error", (event) => {
      event.preventDefault();
      this.#end({
        type: "error",
        error: { kind: "internal", message: `The worker failed: ${event.message}` },
      });
    });
    this.#say({ type: "start", source });
  }

  /** Ends the program without a word. What it drew stays, and can't be used any more. */
  stop(): void {
    this.#ended = true;
    clearTimeout(this.#timer);
    this.#worker.terminate();
    this.#root.inert = true;
  }

  #say(message: ToWorker): void {
    this.#worker.postMessage(message);
  }

  #hear(message: FromWorker): void {
    if (this.#ended) return;
    switch (message.type) {
      // From here on it's the program that takes the time, and not the connection.
      case "loaded":
        return this.#check();
      case "pong":
        clearTimeout(this.#timer);
        this.#timer = setTimeout(() => this.#check(), CHECK);
        return;
      case "render":
        return this.#render(message.nodes);
      case "next":
        this.#waits = true;
        return this.#give();
      case "focus":
        // Who types in the editor stays there.
        if (document.hasFocus()) this.#renderer.focus(message.id);
        return;
      case "report":
        return this.#report(message.event);
      case "ended":
        return this.#end(message.outcome);
    }
  }

  /** Asks whether the worker still answers. */
  #check(): void {
    const asked = performance.now();
    this.#say({ type: "ping" });
    this.#timer = setTimeout(() => {
      // A timer that is late has slept with the computer, and so has the worker.
      if (performance.now() - asked > STUCK + CHECK) this.#check();
      else this.#end(stuck);
    }, STUCK);
  }

  #render(nodes: ReadonlyArray<HostNode>): void {
    try {
      audit(nodes);
      if (shown !== this) show(this, this.#root);
      this.#renderer.render(nodes);
    } catch (error) {
      const message = error instanceof Error ? error.message : String(error);
      return this.#end({ type: "error", error: { kind: "host", message } });
    }
    // Once a frame, so a program that draws without end leaves the page time for the rest.
    requestAnimationFrame(() => this.#ended || this.#say({ type: "drawn" }));
  }

  #report(event: DomEvent): void {
    this.#events.push(event);
    this.#give();
  }

  #give(): void {
    if (!this.#waits) return;
    const event = this.#events.shift();
    if (event === undefined) return;
    this.#waits = false;
    // The renderer looks up the handler when it's read, which is now.
    this.#say({ type: "event", event: { ...event } });
  }

  #end(outcome: Outcome): void {
    this.stop();
    if (coming === this) coming = undefined;
    // It's over, and nothing went wrong: then it takes the place of the one before it, also with nothing to show.
    if (outcome.type !== "error" && shown !== this) {
      shown?.stop();
      shown = undefined;
      view.replaceChildren();
    }
    tell({ type: "ended", id: this.id, outcome, shown: shown !== undefined && !shown.#ended });
  }
}

/** Puts `program` in the place of what's on the screen. */
const show = (program: Program, root: HTMLElement): void => {
  shown?.stop();
  shown = program;
  coming = undefined;
  view.replaceChildren(root);
  tell({ type: "drawn", id: program.id });
};

let pause: ReturnType<typeof setTimeout> | undefined;

const stop = (): void => {
  clearTimeout(pause);
  coming?.stop();
  coming = undefined;
};

addEventListener("message", ({ data, origin, source }: MessageEvent<ToFrame>) => {
  if (source !== parent || origin !== location.origin) return;
  stop();
  if (data.type === "stop") {
    shown?.stop();
    return;
  }
  const { id, source: program, edited } = data;
  pause = setTimeout(() => (coming = new Program(id, program)), edited ? PAUSE : 0);
});

// A link to another site opens in a tab of its own (index.html says so). There's nothing here that one to this site could show.
addEventListener("click", (event) => {
  const link = event.target instanceof Element ? event.target.closest("a") : null;
  if (link?.origin === location.origin) event.preventDefault();
});

new ResizeObserver(() => tell({ type: "height", height: view.offsetHeight })).observe(view);
tell({ type: "ready" });
