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
/** The same while the compiler looks at it, which takes a slow phone a few seconds. */
const COMPILING = 30_000;

const view = document.body.appendChild(document.createElement("div"));
view.id = "view";

const tell = (message: FromFrame): void => parent.postMessage(message, location.origin);

/** What's on the screen, which may be over. */
let shown: Program | undefined;
/** What is to take its place once it draws. */
let coming: Program | undefined;

/** Tells the page what became of the program with this `id`. */
const news = (id: number, outcome: Outcome | null): void =>
  tell({
    type: "news",
    id,
    outcome,
    alive: shown?.ended === false,
    drawn: shown !== undefined,
  });

const canHaveFocus = (el: Element | null): el is HTMLElement => el !== null && "focus" in el;

/** Does `change`, and if that took the focus out of the tour, as a dialog does that opens by itself, gives it back. */
const quietly = (change: () => void): void => {
  if (document.hasFocus()) return change();
  let before = parent.document.activeElement;
  // The editor is in a shadow root.
  while (before?.shadowRoot?.activeElement) before = before.shadowRoot.activeElement;
  change();
  if (document.hasFocus() && canHaveFocus(before)) before.focus();
};

const failure = (kind: "host" | "internal" | "runtime", message: string): Outcome => ({
  type: "error",
  error: { kind, message },
});

class Program {
  readonly id: number;
  ended = false;
  readonly #worker = new Worker("/tour/live/worker.js", { type: "module" });
  readonly #root = document.createElement("div");
  readonly #renderer: Renderer;
  /** What has happened and the program hasn't asked for yet, each with the field that it changed. */
  readonly #events: Array<readonly [DomEvent, EventTarget | null]> = [];
  /** Whether the program waits for an event. */
  #waits = false;
  #limit = COMPILING;
  #timer: ReturnType<typeof setTimeout> | undefined;

  constructor(id: number, source: string) {
    this.id = id;
    this.#renderer = new Renderer(this.#root, (event, edited) => this.#report(event, edited));
    this.#worker.addEventListener("message", ({ data }: MessageEvent<FromWorker>) =>
      this.#hear(data),
    );
    this.#worker.addEventListener("error", (event) => {
      event.preventDefault();
      // One that can't be loaded has no message.
      const said = event.message ?? "";
      const message = said === "" ? "it couldn't be loaded. Are you offline?" : said;
      this.#end(failure("internal", `The worker that runs the program failed: ${message}`));
    });
    this.#say({ type: "start", source });
  }

  /** Ends the program without a word. What it drew stays as a picture. */
  stop(): void {
    if (this.ended) return;
    this.ended = true;
    clearTimeout(this.#timer);
    this.#worker.terminate();
    this.#root.inert = true;
    // One in front of everything wouldn't be inert, and would lock what comes next.
    quietly(() => {
      for (const dialog of this.#root.querySelectorAll("dialog"))
        if (dialog.open) {
          dialog.close();
          dialog.show();
        }
    });
  }

  #say(message: ToWorker): void {
    this.#worker.postMessage(message);
  }

  #hear(message: FromWorker): void {
    if (this.ended) return;
    switch (message.type) {
      // Until here it was the connection that took the time.
      case "loaded":
        return this.#check();
      case "started":
        this.#limit = STUCK;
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
        return this.#report(message.event, null);
      case "ended":
        return this.#end(message.outcome);
    }
  }

  /** Asks whether the worker still answers. */
  #check(): void {
    clearTimeout(this.#timer);
    const [asked, limit] = [performance.now(), this.#limit];
    this.#say({ type: "ping" });
    this.#timer = setTimeout(() => {
      // A timer that is late has slept with the computer, and so has the worker.
      if (performance.now() - asked > limit + CHECK) return this.#check();
      const seconds = `Stopped after ${limit / 1000} seconds without a break.`;
      this.#end(failure("runtime", `${seconds} Check for a loop that never ends.`));
    }, limit);
  }

  #render(nodes: ReadonlyArray<HostNode>): void {
    try {
      audit(nodes);
      const first = shown !== this;
      quietly(() => {
        if (first) put(this, this.#root);
        this.#renderer.render(nodes, { ahead: this.#events.map(([, edited]) => edited) });
      });
      if (first) news(this.id, null);
    } catch (error) {
      return this.#end(failure("host", error instanceof Error ? error.message : String(error)));
    }
    // Once a frame, so a program that draws without end leaves the page time for the rest.
    requestAnimationFrame(() => this.ended || this.#say({ type: "drawn" }));
  }

  #report(event: DomEvent, edited: EventTarget | null): void {
    if (this.ended) return;
    this.#events.push([event, edited]);
    this.#give();
  }

  #give(): void {
    if (!this.#waits) return;
    const [event] = this.#events.shift() ?? [];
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
    news(this.id, outcome);
  }
}

/** Has `program` take the place of what's on the screen. */
const put = (program: Program, root: HTMLElement): void => {
  shown?.stop();
  shown = program;
  coming = undefined;
  view.replaceChildren(root);
};

let pause: ReturnType<typeof setTimeout> | undefined;

addEventListener("message", ({ data, origin, source }: MessageEvent<ToFrame>) => {
  if (source !== parent || origin !== location.origin) return;
  clearTimeout(pause);
  coming?.stop();
  coming = undefined;
  if (data.type === "stop") {
    shown?.stop();
    news(data.id, { type: "cancelled" });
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
