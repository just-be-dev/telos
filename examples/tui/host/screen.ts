// Draws a screen of tui.telos into cells, and says what to write to turn one drawing into the next. It
// reads and writes nothing itself, so a test needs no terminal.
import type { Color, Node, Size, Style } from "../bindings/typescript/index.ts";
import { characters, cut, widthOf } from "./width.ts";

/** One cell. The second cell of a wide character is empty. */
export interface Cell {
  readonly text: string;
  readonly look: string;
}

export interface Drawing {
  readonly columns: number;
  readonly rows: number;
  /** Row by row. */
  readonly cells: ReadonlyArray<Cell>;
}

interface Area {
  readonly x: number;
  readonly y: number;
  readonly width: number;
  readonly height: number;
}

type Box = Extract<Node, { readonly _tag: "Box" }>["_0"];

const BLANK: Cell = Object.freeze({ text: " ", look: "" });
const DIM = "2";
const COLORS: Readonly<Record<Color["_tag"], string>> = {
  Plain: "",
  Red: "31",
  Green: "32",
  Yellow: "33",
  Blue: "34",
  Magenta: "35",
  Cyan: "36",
};

/** The numbers of the escape code (SGR) that sets a style. */
const lookOf = (style: Style): string =>
  [style.bold ? "1" : "", style.dim ? DIM : "", COLORS[style.color._tag]]
    .filter((part) => part !== "")
    .join(";");

/** The cells that `node` needs: across, or down. */
function needs(node: Node, across: boolean): number {
  if (node._tag === "Text") return across ? widthOf(characters(node._0.text)) : 1;
  if (node._tag === "Meter") return across ? 10 : 1;
  const box = node._0;
  const each = box.children.map((child) =>
    box.across === across ? least(child, across) : needs(child, across),
  );
  const inside = box.across === across ? each.reduce((sum, n) => sum + n, 0) : Math.max(0, ...each);
  // The border, and a blank cell inside it on the left and on the right.
  return inside + (box.frame._tag === "None" ? 0 : across ? 4 : 2);
}

/** What `node` takes in the direction of its parent, before anything is shared out. */
function least(node: Node, across: boolean): number {
  const size: Size = node._0.size;
  return size._tag === "Cells" ? Math.max(0, Number(size._0)) : needs(node, across);
}

/** How many of `room` cells each child gets. When it isn't enough, the last ones go short. */
function shareOut(box: Box, room: number): Array<number> {
  const share = (node: Node): number =>
    node._0.size._tag === "Share" ? Math.max(0, Number(node._0.size._0)) : 0;
  const shares = box.children.reduce((sum, child) => sum + share(child), 0);
  const fixed = box.children.map((child) =>
    child._0.size._tag === "Share" ? 0 : least(child, box.across),
  );
  const spare = Math.max(0, room - fixed.reduce((sum, n) => sum + n, 0));
  let before = 0;
  return box.children.map((child, i) => {
    if (child._0.size._tag !== "Share") return fixed[i] ?? 0;
    const from = Math.floor((spare * before) / Math.max(1, shares));
    before += share(child);
    return Math.floor((spare * before) / Math.max(1, shares)) - from;
  });
}

class Canvas {
  readonly columns: number;
  readonly rows: number;
  readonly cells: Array<Cell>;

  constructor(columns: number, rows: number) {
    this.columns = columns;
    this.rows = rows;
    this.cells = Array.from({ length: columns * rows }, () => BLANK);
  }

  /** Writes `text` from `x` on, inside `clip` only. */
  write(x: number, y: number, text: string, look: string, clip: Area): void {
    if (y < clip.y || y >= clip.y + clip.height) return;
    let at = x;
    for (const c of characters(text)) {
      if (at >= clip.x && at + c.width <= clip.x + clip.width) {
        this.cells[y * this.columns + at] = { text: c.text, look };
        if (c.width === 2) this.cells[y * this.columns + at + 1] = { text: "", look };
      }
      at += c.width;
    }
  }

  draw(node: Node, area: Area, clip: Area): void {
    if (node._tag === "Text") {
      const { text, align, style } = node._0;
      const shown = cut(characters(text), area.width);
      const x = align._tag === "Right" ? area.x + area.width - widthOf(shown) : area.x;
      this.write(x, area.y, shown.map((c) => c.text).join(""), lookOf(style), clip);
    } else if (node._tag === "Meter") {
      const { done, total, color } = node._0;
      // A blank cell first, which keeps it apart from what is before it.
      const width = Math.max(0, area.width - 1);
      const part = total > 0n ? Math.min(1, Math.max(0, Number(done) / Number(total))) : 0;
      const filled = Math.floor(width * part);
      this.write(area.x + 1, area.y, "━".repeat(filled), COLORS[color._tag], clip);
      this.write(area.x + 1 + filled, area.y, "─".repeat(width - filled), DIM, clip);
    } else {
      this.box(node._0, area, clip);
    }
  }

  box(box: Box, area: Area, clip: Area): void {
    let inside = area;
    if (box.frame._tag === "Some") {
      const { x, y, width, height } = area;
      if (width < 2 || height < 2) return;
      inside = { x: x + 2, y: y + 1, width: Math.max(0, width - 4), height: height - 2 };
      const title = cut(characters(box.frame.value), width - 5);
      const line = "─".repeat(Math.max(0, width - 5 - widthOf(title)));
      const top =
        width < 6 ? "─".repeat(width - 2) : `─ ${title.map((c) => c.text).join("")} ${line}`;
      this.write(x, y, `╭${top}╮`, DIM, clip);
      if (width >= 6) this.write(x + 3, y, title.map((c) => c.text).join(""), "1", clip);
      for (let row = y + 1; row < y + height - 1; row++) {
        this.write(x, row, "│", DIM, clip);
        this.write(x + width - 1, row, "│", DIM, clip);
      }
      this.write(x, y + height - 1, `╰${"─".repeat(width - 2)}╯`, DIM, clip);
    }
    const room = box.across ? inside.width : inside.height;
    const given = shareOut(box, room);
    const total = given.reduce((sum, n) => sum + n, 0);
    // What doesn't fit scrolls, with the child to show in the middle. A row is cut instead.
    const show = Math.min(Number(box.show), given.length - 1);
    const above = given.slice(0, Math.max(0, show)).reduce((sum, n) => sum + n, 0);
    const middle = above - Math.floor((room - (given[show] ?? 0)) / 2);
    const from = box.across ? 0 : Math.max(0, Math.min(middle, total - room));
    const left = Math.max(clip.x, inside.x);
    const top = Math.max(clip.y, inside.y);
    const within: Area = {
      x: left,
      y: top,
      width: Math.max(0, Math.min(clip.x + clip.width, inside.x + inside.width) - left),
      height: Math.max(0, Math.min(clip.y + clip.height, inside.y + inside.height) - top),
    };
    let at = -from;
    box.children.forEach((child, i) => {
      const size = given[i] ?? 0;
      if (at < room && at + size > 0) {
        const next: Area = box.across
          ? { ...inside, x: inside.x + at, width: Math.min(size, room - at) }
          : { ...inside, y: inside.y + at, height: size };
        this.draw(child, next, within);
      }
      at += size;
    });
    if (box.frame._tag === "Some" && total > room && !box.across) {
      const more = [from > 0 ? "↑" : "", from + room < total ? "↓" : ""].join("");
      const x = area.x + area.width - 4 - more.length;
      if (x > area.x) this.write(x, area.y + area.height - 1, ` ${more} `, DIM, clip);
    }
  }
}

/** `node` in a terminal of `columns` by `rows` cells. */
export function draw(node: Node, columns: number, rows: number): Drawing {
  const canvas = new Canvas(columns, rows);
  const all: Area = { x: 0, y: 0, width: columns, height: rows };
  canvas.draw(node, all, all);
  return canvas;
}

/** The text of a drawing, a line for each row. */
export const textOf = (drawing: Drawing): string =>
  Array.from({ length: drawing.rows }, (_, y) =>
    drawing.cells
      .slice(y * drawing.columns, (y + 1) * drawing.columns)
      .map((c) => c.text)
      .join("")
      .trimEnd(),
  ).join("\n");

/**
 * What to write to a terminal that shows `before` so that it shows `after`: only the cells that differ.
 * Without a `before` of the same size it clears the screen first.
 */
export function changes(before: Drawing | null, after: Drawing): string {
  const { columns, rows, cells } = after;
  const known = before?.columns === columns && before.rows === rows ? before.cells : null;
  let out = "";
  let look = "";
  // Where the cursor is, if that is certain.
  let cursor = -1;
  for (let i = 0; i < cells.length; i++) {
    const cell = cells[i] ?? BLANK;
    const old = known === null ? BLANK : (known[i] ?? BLANK);
    if (cell.text === "" || (cell.text === old.text && cell.look === old.look)) continue;
    const x = i % columns;
    if (cursor !== i || x === 0) out += `\x1b[${Math.floor(i / columns) + 1};${x + 1}H`;
    if (cell.look !== look) out += `\x1b[0${cell.look === "" ? "" : `;${cell.look}`}m`;
    look = cell.look;
    out += cell.text;
    // Terminals disagree about the width of some characters, so the cursor is placed again after those.
    cursor = /^[\x20-\x7e─━│]$/.test(cell.text) ? i + 1 : -1;
  }
  if (look !== "") out += "\x1b[0m";
  return known === null ? `\x1b[0m\x1b[2J${out}` : out;
}
