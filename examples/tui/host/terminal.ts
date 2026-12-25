// Answers the `Terminal` and `Timer` effects of tui.telos with a real terminal: the keys come from
// `input`, and what changes on the screen goes to `output`.
import type { ReadStream, WriteStream } from "node:tty";
import type { Key, Node, Terminal, Timer } from "../bindings/typescript/index.ts";
import { readKeys } from "./keys.ts";
import { changes, draw, type Drawing } from "./screen.ts";

// The other screen, so that what was there comes back, and no cursor.
const TAKE = "\x1b[?1049h\x1b[?25l";
const GIVE_BACK = "\x1b[0m\x1b[?25h\x1b[?1049l";
// The terminal shows what is between these at once, if it knows them. Others ignore them.
const BEGIN = "\x1b[?2026h";
const FINISH = "\x1b[?2026l";
/** How long after an escape the rest of a sequence may come, in milliseconds. */
const ESCAPE = 50;

/** Someone wants the program to end: Ctrl-C, a signal, or a terminal that is gone. */
export class Interrupted extends Error {
  readonly status: number;
  constructor(status: number) {
    super("interrupted");
    this.status = status;
  }
}

const SIGNALS = { SIGHUP: 129, SIGINT: 130, SIGTERM: 143 } as const;

export class Screen implements Terminal {
  readonly #input: ReadStream;
  readonly #output: WriteStream;
  readonly #stop = new AbortController();
  #taken = false;
  #screen: Node | null = null;
  #shown: Drawing | null = null;
  #typed = "";
  #escape: NodeJS.Timeout | undefined;
  #keys: Array<Key> = [];
  #reader: ((key: Key) => void) | null = null;

  constructor(input: ReadStream, output: WriteStream) {
    this.#input = input;
    this.#output = output;
  }

  /** Aborts when the run should end. Cancelling the run then closes the terminal. */
  get stopped(): AbortSignal {
    return this.#stop.signal;
  }

  open(): void {
    this.#taken = true;
    this.#input.setRawMode(true);
    this.#input.setEncoding("utf8");
    this.#input.on("data", this.#onData).on("end", this.#onGone).on("error", this.#onGone);
    this.#output.on("resize", this.#onResize).on("error", this.#onGone);
    for (const signal of Object.keys(SIGNALS)) process.on(signal, this.#onSignal);
    // For whatever ends the process without closing the terminal.
    process.on("exit", this.#onExit);
    this.#output.write(TAKE);
  }

  /** Gives the terminal back as it was. Doing it again changes nothing. */
  close(): void {
    if (!this.#taken) return;
    this.#taken = false;
    clearTimeout(this.#escape);
    this.#output.write(GIVE_BACK);
    this.#input.setRawMode(false);
    this.#input.off("data", this.#onData).off("end", this.#onGone).pause();
    this.#output.off("resize", this.#onResize);
    for (const signal of Object.keys(SIGNALS)) process.off(signal, this.#onSignal);
    process.off("exit", this.#onExit);
  }

  show(screen: Node): void {
    this.#screen = screen;
    this.#paint();
  }

  key(context: { readonly signal: AbortSignal }): Promise<Key> {
    const key = this.#keys.shift();
    if (key !== undefined) return Promise.resolve(key);
    return new Promise((resolve) => {
      this.#reader = resolve;
      // Nobody reads any more, so the next key is not for this call.
      context.signal.addEventListener("abort", () => {
        if (this.#reader === resolve) this.#reader = null;
      });
    });
  }

  #paint(): void {
    if (this.#screen === null || !this.#taken) return;
    const next = draw(this.#screen, this.#output.columns, this.#output.rows);
    const text = changes(this.#shown, next);
    this.#shown = next;
    if (text !== "") this.#output.write(BEGIN + text + FINISH);
  }

  #read(ended: boolean): void {
    const { keys, interrupted, rest } = readKeys(this.#typed, ended);
    this.#typed = rest;
    this.#keys.push(...keys);
    if (this.#reader !== null) {
      const key = this.#keys.shift();
      if (key !== undefined) {
        this.#reader(key);
        this.#reader = null;
      }
    }
    if (interrupted) this.#interrupt(SIGNALS.SIGINT);
    else if (rest !== "") this.#escape = setTimeout(() => this.#read(true), ESCAPE);
  }

  /** Asks for the end. Who asks again doesn't want to wait for the cleanup. */
  #interrupt(status: number): void {
    if (this.#stop.signal.aborted) process.exit(status);
    this.#stop.abort(new Interrupted(status));
  }

  // The program isn't asked: it describes the same screen whatever the size.
  readonly #onResize = (): void => {
    this.#shown = null;
    this.#paint();
  };

  readonly #onData = (text: string): void => {
    clearTimeout(this.#escape);
    this.#typed += text;
    this.#read(false);
  };

  readonly #onSignal = (signal: NodeJS.Signals): void => {
    if (signal === "SIGHUP" || signal === "SIGINT" || signal === "SIGTERM") {
      this.#interrupt(SIGNALS[signal]);
    }
  };

  readonly #onGone = (): void => {
    this.#interrupt(SIGNALS.SIGHUP);
  };

  readonly #onExit = (): void => this.close();
}

export const timer: Timer = {
  after: (milliseconds, { signal }) =>
    new Promise((resolve) => {
      const wait = setTimeout(resolve, Number(milliseconds));
      signal.addEventListener("abort", () => clearTimeout(wait));
    }),
};
