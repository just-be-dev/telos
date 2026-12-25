// The bytes a terminal sends for its keys, as the `Key` of tui.telos.
import { Key } from "../bindings/typescript/index.ts";

/** Ctrl-C, which a terminal in raw mode sends like any other key. */
export const INTERRUPT = "\x03";

const NAMED: Readonly<Record<string, Key>> = {
  "\r": Key.Enter,
  "\n": Key.Enter,
  "\t": Key.Tab,
  "\x7f": Key.Backspace,
  "\b": Key.Backspace,
  "\x1b": Key.Escape,
  A: Key.Up,
  B: Key.Down,
  H: Key.Home,
  F: Key.End,
  "1~": Key.Home,
  "4~": Key.End,
  "5~": Key.PageUp,
  "6~": Key.PageDown,
  "7~": Key.Home,
  "8~": Key.End,
};

// An escape sequence, the start of one, or one character.
const SEQUENCE = /^\x1b[[O]([\x20-\x3f]*[\x40-\x7e])/;
const PARTIAL = /^\x1b(?:[[O][\x20-\x3f]*)?$/;

export interface Read {
  readonly keys: ReadonlyArray<Key>;
  readonly interrupted: boolean;
  /** The start of a sequence whose end has not come yet. */
  readonly rest: string;
}

/** The keys in `input`. When `ended`, nothing follows, so a lone escape is the Escape key. */
export function readKeys(input: string, ended: boolean): Read {
  const keys: Array<Key> = [];
  let left = input;
  while (left !== "") {
    if (left.startsWith(INTERRUPT)) return { keys, interrupted: true, rest: "" };
    if (!ended && PARTIAL.test(left)) return { keys, interrupted: false, rest: left };
    const sequence = SEQUENCE.exec(left);
    const text = sequence?.[0] ?? String.fromCodePoint(left.codePointAt(0) ?? 0);
    const name = sequence?.[1] ?? text;
    left = left.slice(text.length);
    if (Object.hasOwn(NAMED, name) && (sequence !== null || !/^[A-Z]$/.test(name))) {
      const key = NAMED[name];
      if (key !== undefined) keys.push(key);
    } else if (sequence === null && !/^\p{Cc}/u.test(text)) keys.push(Key.Char(text));
  }
  return { keys, interrupted: false, rest: "" };
}
