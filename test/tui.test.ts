// The terminal interface of examples/tui without a terminal: what its host draws, reads and gives back.
// What the program does with keys is tested in Telos, in examples/tui/downloads_test.telos.
import { EventEmitter } from "node:events";
import { readFileSync } from "node:fs";
import type { ReadStream, WriteStream } from "node:tty";
import { describe, expect, it } from "vitest";
import { UNIT, formatValue, memoryModules, sharedTelosWasm } from "telos-js";
import { none, some } from "telos-js/bind";
import { Color, Key, Node, Size, bind } from "../examples/tui/bindings/typescript/index.ts";
import { readKeys } from "../examples/tui/host/keys.ts";
import { changes, draw, textOf, type Drawing } from "../examples/tui/host/screen.ts";
import { Interrupted, Screen } from "../examples/tui/host/terminal.ts";
import { characters, cut, widthOf } from "../examples/tui/host/width.ts";

const read = (name: string): string =>
  readFileSync(new URL(`../examples/tui/${name}.telos`, import.meta.url), "utf8");
const sources = {
  tui: read("tui"),
  downloads: read("downloads"),
  downloads_test: read("downloads_test"),
};
const load = (entry: keyof typeof sources) =>
  sharedTelosWasm().loadModulesSync(entry, memoryModules(sources));

const plain = { color: Color.Plain, bold: false, dim: false };
const text = (content: string, size: Size = Size.Fit): Node =>
  Node.Text({ size, align: { _tag: "Left" }, style: plain, text: content });
const box = (
  children: ReadonlyArray<Node>,
  more: { across?: boolean; title?: string; show?: number; size?: Size } = {},
): Node =>
  Node.Box({
    size: more.size ?? Size.Share(1n),
    across: more.across ?? false,
    frame: more.title === undefined ? none : some(more.title),
    show: BigInt(more.show ?? 0),
    children,
  });

/** Enough of a terminal to see what the escape codes of `changes` do. */
class Emulator {
  readonly columns: number;
  #cells: Array<{ text: string; look: string }>;
  #at = 0;
  #look = "";
  constructor(columns: number, rows: number) {
    this.columns = columns;
    this.#cells = Array.from({ length: columns * rows }, () => ({ text: "?", look: "" }));
  }
  write(output: string): void {
    // eslint-disable-next-line no-control-regex
    for (const part of output.split(/(\x1b\[[?0-9;]*[A-Za-z])/)) {
      // eslint-disable-next-line no-control-regex
      const code = /^\x1b\[([?0-9;]*)([A-Za-z])$/.exec(part);
      if (code === null) {
        for (const c of characters(part)) {
          this.#cells[this.#at] = { text: c.text, look: this.#look };
          if (c.width === 2) this.#cells[this.#at + 1] = { text: "", look: this.#look };
          this.#at += c.width;
        }
      } else if (code[2] === "H") {
        const [row = 1, column = 1] = (code[1] ?? "").split(";").map(Number);
        this.#at = (row - 1) * this.columns + column - 1;
      } else if (code[2] === "J") this.#cells = this.#cells.map(() => ({ text: " ", look: "" }));
      else if (code[2] === "m") this.#look = (code[1] ?? "").replace(/^0;?/, "");
    }
  }
  get cells(): ReadonlyArray<{ text: string; look: string }> {
    return this.#cells;
  }
}

describe("characters", () => {
  it.each([
    ["map.pdf", 7],
    ["東京の夜景", 10],
    ["한국어", 6],
    ["résumé", 6],
    // The same accents as characters of their own.
    ["re\u0301sume\u0301", 6],
    ["🍞", 2],
    ["👩‍👩‍👧", 2],
    ["🇯🇵", 2],
    ["❤️", 2],
    ["⠋─━…", 4],
    ["", 0],
  ])("%s takes %i cells", (content, width) => {
    expect(widthOf(characters(content))).toBe(width);
  });

  it("keeps control characters away from the terminal", () => {
    const shown = characters("a\x1b[2J\nb\x07\x9b1m\u200b")
      .map((c) => c.text)
      .join("");
    expect(shown).toBe("a·[2J·b··1m");
  });

  it("cuts between characters", () => {
    const words = characters("東京の夜景");
    const at = (room: number) =>
      cut(words, room)
        .map((c) => c.text)
        .join("");
    expect([10, 9, 8, 3, 2, 1, 0].map(at)).toEqual([
      "東京の夜景",
      "東京の夜…",
      "東京の…",
      "東…",
      "…",
      "…",
      "",
    ]);
  });
});

describe("draw", () => {
  const files = ["one", "東京", "three", "four", "five", "six"];
  const list = (show: number) =>
    box(
      files.map((name) => text(name)),
      { title: "Files", show },
    );

  it("shares what is left and keeps wide characters in their columns", () => {
    const row = (name: string) =>
      box([text(name, Size.Share(1n)), text("9%", Size.Cells(3n))], {
        across: true,
        size: Size.Fit,
      });
    const node = box([row("東京の夜景.jpg"), row("map.pdf")], { title: "Files" });
    expect(textOf(draw(node, 18, 4))).toBe(
      ["╭─ Files ────────╮", "│ 東京の夜景…9%  │", "│ map.pdf    9%  │", "╰────────────────╯"].join(
        "\n",
      ),
    );
  });

  it("scrolls so that the chosen line is in sight, and says where there is more", () => {
    const shown = (show: number) => textOf(draw(list(show), 12, 5)).split("\n");
    expect(shown(0)).toEqual([
      "╭─ Files ──╮",
      "│ one      │",
      "│ 東京     │",
      "│ three    │",
      "╰────── ↓ ─╯",
    ]);
    expect(shown(3).slice(1)).toEqual([
      "│ three    │",
      "│ four     │",
      "│ five     │",
      "╰───── ↑↓ ─╯",
    ]);
    expect(shown(99).slice(1)).toEqual([
      "│ four     │",
      "│ five     │",
      "│ six      │",
      "╰────── ↑ ─╯",
    ]);
  });

  it("fills every size exactly, also far too small ones", async () => {
    const screens = await played(["Down", "Enter"]);
    for (const node of [list(3), ...screens]) {
      for (let columns = 0; columns < 60; columns++) {
        for (let rows = 0; rows < 20; rows += 3) {
          const { cells } = draw(node, columns, rows);
          expect(cells.length).toBe(columns * rows);
          for (let y = 0; y < rows; y++) {
            const line = cells.slice(y * columns, (y + 1) * columns).map((c) => c.text);
            expect(widthOf(characters(line.join("")))).toBe(columns);
          }
        }
      }
    }
  });
});

describe("changes", () => {
  it("turns each screen of a run into the next one", async () => {
    const screens = await played(["Down", "Enter", "End", "Enter", "Home"]);
    const terminal = new Emulator(70, 14);
    let before: Drawing | null = null;
    let written = 0;
    for (const node of screens) {
      const after = draw(node, 70, 14);
      const output = changes(before, after);
      terminal.write(output);
      expect(terminal.cells).toEqual(after.cells);
      if (before !== null) written = Math.max(written, output.length);
      before = after;
    }
    // A step writes what changed and not the 980 cells there are.
    expect(written).toBeLessThan(980);
    expect(before === null ? "" : changes(before, before)).toBe("");
  });

  it("replaces a wide character by narrow ones and back", () => {
    const terminal = new Emulator(6, 1);
    let before: Drawing | null = null;
    for (const content of ["東京", "abcd", "a東b", "京", "xy京", ""]) {
      const after = draw(text(content), 6, 1);
      terminal.write(changes(before, after));
      expect(terminal.cells).toEqual(after.cells);
      before = after;
    }
  });
});

describe("readKeys", () => {
  const names = (input: string, ended = false) =>
    readKeys(input, ended).keys.map((key) => (key._tag === "Char" ? key._0 : key._tag));

  it("knows the keys of terminals", () => {
    expect(names("a\x1b[A\x1bOB\r京\x1b[5~\x1b[1;5C\x7f\t\x1b[H\x1bOF🍞")).toEqual([
      ..."a Up Down Enter 京 PageUp Backspace Tab Home End 🍞".split(" "),
    ]);
  });

  it("waits for the rest of a sequence", () => {
    expect(readKeys("j\x1b[", false)).toMatchObject({ keys: [Key.Char("j")], rest: "\x1b[" });
    expect(names("\x1b", true)).toEqual(["Escape"]);
    expect(names("A")).toEqual(["A"]);
  });

  it("stops at Ctrl-C", () => {
    expect(readKeys("j\x03k", false)).toEqual({
      keys: [Key.Char("j")],
      interrupted: true,
      rest: "",
    });
  });
});

/** What `Screen` needs of a terminal, and what was done to it. */
class Tty extends EventEmitter {
  columns = 60;
  rows = 14;
  raw = false;
  paused = false;
  written = "";
  setRawMode(raw: boolean): void {
    this.raw = raw;
  }
  setEncoding(): void {}
  pause(): void {
    this.paused = true;
  }
  write(output: string): void {
    this.written += output;
  }
  screen(): string {
    const terminal = new Emulator(this.columns, this.rows);
    terminal.write(this.written);
    return textOf({ columns: this.columns, rows: this.rows, cells: terminal.cells });
  }
}

const isInput = (tty: Tty): tty is Tty & ReadStream => tty instanceof EventEmitter;
const isOutput = (tty: Tty): tty is Tty & WriteStream => tty instanceof EventEmitter;

/** Runs the program in a terminal of its own, which `act` uses. */
async function inTerminal(act: (tty: Tty) => Promise<void>): Promise<{ tty: Tty; error: unknown }> {
  const tty = new Tty();
  if (!isInput(tty) || !isOutput(tty)) throw new Error("not a terminal");
  const screen = new Screen(tty, tty);
  const program = load("downloads");
  const timer = {
    after: (ms: bigint) => new Promise<void>((resolve) => setTimeout(resolve, Number(ms) / 10)),
  };
  const run = bind(program)
    .main({ Terminal: screen, Timer: timer }, { signal: screen.stopped })
    .then(
      () => null,
      (error: unknown) => error,
    );
  await wait(30);
  await act(tty);
  const error = await run;
  program.dispose();
  return { tty, error };
}

const wait = (ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms));

describe("Screen", () => {
  /** The terminal is as it was, and nobody listens to it. */
  const expectGivenBack = (tty: Tty) => {
    expect(tty.written.startsWith("\x1b[?1049h\x1b[?25l")).toBe(true);
    expect(tty.written.endsWith("\x1b[?25h\x1b[?1049l")).toBe(true);
    expect([tty.raw, tty.paused]).toEqual([false, true]);
    expect([tty.listenerCount("data"), tty.listenerCount("resize")]).toEqual([0, 0]);
    expect(process.listenerCount("SIGTERM")).toBe(0);
  };

  it("draws, reads keys and gives the terminal back", async () => {
    const { tty, error } = await inTerminal(async (terminal) => {
      expect(terminal.raw).toBe(true);
      terminal.emit("data", "\x1b[B\x1b");
      terminal.emit("data", "[B");
      await wait(20);
      expect(terminal.screen()).toContain("▸ · archive-2019");
      terminal.emit("data", "q");
    });
    expect(error).toBeNull();
    expectGivenBack(tty);
  });

  it("draws the same screen again for a new size", async () => {
    await inTerminal(async (terminal) => {
      terminal.columns = 44;
      terminal.rows = 8;
      terminal.written = "\x1b[?1049h\x1b[?25l";
      terminal.emit("resize");
      expect(terminal.screen()).toContain("Files");
      expect(terminal.screen().split("\n")).toHaveLength(8);
      terminal.emit("data", "\x1b");
    });
  });

  it.each([
    ["Ctrl-C", (tty: Tty) => tty.emit("data", "\x03"), 130],
    ["a signal", () => process.emit("SIGTERM", "SIGTERM"), 143],
    ["the end of its input", (tty: Tty) => tty.emit("end"), 129],
  ])("gives the terminal back after %s, also while files load", async (_, stop, status) => {
    const { tty, error } = await inTerminal(async (terminal) => {
      terminal.emit("data", "a");
      await wait(60);
      expect(terminal.screen()).toContain("3 loading");
      stop(terminal);
    });
    expect(error).toBeInstanceOf(Interrupted);
    expect(error).toMatchObject({ status });
    expectGivenBack(tty);
  });

  it("gives the terminal back after an error", async () => {
    const program = sharedTelosWasm().loadModulesSync(
      "main",
      memoryModules({
        tui: sources.tui,
        main: `import tui {Terminal, Timer, full_screen}
pub fn main() requires { Terminal, Timer } {
    full_screen(fn {
        Timer.After(1)
        let _ = 1 / 0
    })
}`,
      }),
    );
    const tty = new Tty();
    if (!isInput(tty) || !isOutput(tty)) throw new Error("not a terminal");
    const screen = new Screen(tty, tty);
    await expect(
      program.run("main", [], {
        "Terminal@tui": { Open: () => (screen.open(), UNIT), Close: () => (screen.close(), UNIT) },
        "Timer@tui": { After: () => UNIT },
      }),
    ).rejects.toThrow(/zero/);
    expectGivenBack(tty);
  });
});

describe("downloads", () => {
  it("needs a terminal and the time, and nothing else", () => {
    expect(load("downloads").signature("main").requirements).toEqual(["Terminal@tui", "Timer@tui"]);
  });

  it("passes its tests in Telos", async () => {
    const result = await load("downloads_test").run("main");
    expect(formatValue(result)).toMatch(/^Ok\("\d+ passed, 0 failed/);
  });
});

/** The screens the program shows while it gets `keys`, one after each, and then `q`. */
async function played(keys: ReadonlyArray<string>): Promise<Array<Node>> {
  const left = [
    ...keys.map(
      (name): Key =>
        ({ Down: Key.Down, Enter: Key.Enter, End: Key.End, Home: Key.Home })[name] ??
        Key.Char(name),
    ),
    Key.Char("q"),
  ];
  const screens: Array<Node> = [];
  const program = load("downloads");
  await bind(program).main({
    Terminal: {
      open: () => {},
      close: () => {},
      show: (node) => void screens.push(node),
      key: () =>
        new Promise((resolve) => setTimeout(() => resolve(left.shift() ?? Key.Escape), 30)),
    },
    // A tenth of the time.
    Timer: { after: (ms) => new Promise((resolve) => setTimeout(resolve, Number(ms) / 10)) },
  });
  program.dispose();
  return screens;
}
