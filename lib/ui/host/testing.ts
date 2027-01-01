// A headless DomPort for tests: it keeps the last tree Telos drew, the commands it
// asked for, and replays events as a browser would report them. Used by
// test/ui-tasks.test.ts and test/ui-components.test.ts; no DOM needed.
import { Cause, Effect, Fiber, Queue } from "effect";
import type * as Telos from "../../../src/wasm/effect.ts";
import type { Program } from "../../../src/wasm/index.ts";
import { mount } from "./mount.ts";
import type { Command, DomEvent, HostElement, HostNode } from "./protocol.ts";

export interface Found {
  readonly element: HostElement;
  readonly text: string;
}

/** The text of a tree, as a screen reader would read it in order. */
export const textOf = (nodes: ReadonlyArray<HostNode>): string =>
  nodes.map((n) => (n._tag === "HostText" ? n.value : textOf(n.value.children))).join("");

export const attrOf = (e: HostElement, name: string): string | undefined =>
  e.attrs.find((a) => a.name === name)?.value;

/** Every element of `nodes`, depth first, in document order. */
export const elements = (nodes: ReadonlyArray<HostNode>): Array<HostElement> =>
  nodes.flatMap((n) => (n._tag === "HostText" ? [] : [n.value, ...elements(n.value.children)]));

type Others = Telos.Handlers<never, never>;

export class Page {
  readonly #events: Queue.Queue<DomEvent>;
  readonly #fiber: Fiber.Fiber<unknown, unknown>;
  #tree: ReadonlyArray<HostNode> = [];
  #commands: Array<Command> = [];
  #idle: Waiter | undefined;
  #ended: Error | undefined;
  renders = 0;

  private constructor(program: Program, entry: string, others: Others, ready: Waiter) {
    this.#events = Effect.runSync(Queue.unbounded<DomEvent>());
    this.#idle = ready;
    this.#fiber = Effect.runFork(
      mount(
        program,
        entry,
        {
          render: (nodes) =>
            Effect.sync(() => {
              this.#tree = nodes;
              this.#commands = [];
              this.renders++;
            }),
          perform: (command) => Effect.sync(() => void this.#commands.push(command)),
          report: (event) => Queue.offer(this.#events, event),
          next: Effect.flatMap(
            Effect.sync(() => this.#settle()),
            () => Queue.take(this.#events),
          ),
        },
        others,
      ).pipe(
        Effect.onExit((exit) =>
          Effect.sync(() => {
            this.#ended = new Error(
              exit._tag === "Failure" ? Cause.pretty(exit.cause) : "the mount loop returned",
            );
            this.#idle?.reject(this.#ended);
            this.#idle = undefined;
          }),
        ),
      ),
    );
  }

  /** Start `entry` and wait until it waits for its first event. `others` answers what it needs besides `Dom`. */
  static async open(program: Program, entry: string, others: Others = {}): Promise<Page> {
    const { promise, resolve, reject } = Promise.withResolvers<void>();
    const page = new Page(program, entry, others, { resolve, reject });
    await promise;
    return page;
  }

  #settle(): void {
    const idle = this.#idle;
    this.#idle = undefined;
    idle?.resolve();
  }

  get tree(): ReadonlyArray<HostNode> {
    return this.#tree;
  }

  /** The commands performed after the last render. */
  get commands(): ReadonlyArray<Command> {
    return this.#commands;
  }

  get text(): string {
    return textOf(this.#tree);
  }

  all(where: (e: HostElement, text: string) => boolean): Array<Found> {
    return elements(this.#tree)
      .map((element) => ({ element, text: textOf(element.children) }))
      .filter((f) => where(f.element, f.text));
  }

  one(where: (e: HostElement, text: string) => boolean, what: string): HostElement {
    const found = this.all(where);
    const [first] = found;
    if (found.length !== 1 || first === undefined)
      throw new Error(`expected one ${what}, found ${found.length}`);
    return first.element;
  }

  byId(id: string): HostElement {
    return this.one((e) => attrOf(e, "id") === id, `#${id}`);
  }

  button(text: string): HostElement {
    return this.one(
      (e, t) => e.tag === "button" && (t === text || attrOf(e, "aria-label") === text),
      `button "${text}"`,
    );
  }

  /** Report `event` on `element` and wait until the program waits again. */
  async fire(
    element: HostElement,
    event: string,
    detail: { value?: string; key?: string; checked?: boolean } = {},
  ): Promise<void> {
    const listener = element.listeners.find((l) => l.event === event);
    if (listener === undefined) throw new Error(`<${element.tag}> has no ${event} handler`);
    await this.sendRaw({
      handler: listener.handler,
      value: detail.value ?? "",
      key: detail.key ?? "",
      checked: detail.checked ?? false,
    });
  }

  /** Report a raw event (a stale or forged handler number, say). */
  async sendRaw(event: DomEvent): Promise<void> {
    if (this.#ended !== undefined) throw this.#ended;
    await new Promise<void>((resolve, reject) => {
      this.#idle = { resolve, reject };
      Effect.runSync(Queue.offer(this.#events, event));
    });
  }

  /** Wait until work that was under way has given its message, and what that changed is drawn. */
  async answered(): Promise<void> {
    if (this.#ended !== undefined) throw this.#ended;
    await new Promise<void>((resolve, reject) => {
      this.#idle = { resolve, reject };
    });
  }

  /** Type `text` into the field (one input event with the whole value, as browsers report it). */
  type(id: string, text: string): Promise<void> {
    return this.fire(this.byId(id), "input", { value: text });
  }

  click(text: string): Promise<void> {
    return this.fire(this.button(text), "click");
  }

  submit(where: (e: HostElement) => boolean): Promise<void> {
    return this.fire(
      this.one((e) => e.tag === "form" && where(e), "form"),
      "submit",
    );
  }

  async close(): Promise<void> {
    await Effect.runPromise(Fiber.interrupt(this.#fiber));
  }
}

interface Waiter {
  readonly resolve: () => void;
  readonly reject: (error: Error) => void;
}
