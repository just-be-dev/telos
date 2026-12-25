// How many cells of a terminal a text takes. A character here is what a person sees as one, which can be
// several code points: a family emoji is one character, two cells wide.

const segmenter = new Intl.Segmenter(undefined, { granularity: "grapheme" });

// Unicode's wide and fullwidth blocks, emoji, and anything that asks to be drawn as one.
const WIDE =
  /^[\u1100-\u115f\u2329\u232a\u2e80-\u303e\u3041-\u3247\u3250-\ua4cf\ua960-\ua97c\uac00-\ud7a3\uf900-\ufaff\ufe10-\ufe19\ufe30-\ufe6f\uff01-\uff60\uffe0-\uffe6\u{16fe0}-\u{18dff}\u{1aff0}-\u{1b2ff}\u{1d300}-\u{1d376}\u{1f200}-\u{1f265}\u{20000}-\u{3fffd}]|^\p{Emoji_Presentation}|\ufe0f/u;
const CONTROL = /^\p{Cc}/u;
const INVISIBLE = /^[\p{M}\p{Cf}\p{Zl}\p{Zp}]+$/u;

export interface Character {
  readonly text: string;
  readonly width: 1 | 2;
}

/**
 * The characters of `text`. A control character becomes a dot: a file's name must not move the cursor or
 * send an escape code.
 */
export function characters(text: string): Array<Character> {
  if (/^[\x20-\x7e]*$/.test(text)) return [...text].map((c) => ({ text: c, width: 1 }));
  const out: Array<Character> = [];
  for (const { segment } of segmenter.segment(text)) {
    if (CONTROL.test(segment)) out.push({ text: "·", width: 1 });
    else if (!INVISIBLE.test(segment))
      out.push({ text: segment, width: WIDE.test(segment) ? 2 : 1 });
  }
  return out;
}

export const widthOf = (all: ReadonlyArray<Character>): number =>
  all.reduce((sum, c) => sum + c.width, 0);

/** As much of `all` as fits in `room` cells, with an ellipsis for what does not. */
export function cut(all: ReadonlyArray<Character>, room: number): ReadonlyArray<Character> {
  if (widthOf(all) <= room) return all;
  if (room < 1) return [];
  const out: Array<Character> = [];
  let used = 1;
  for (const c of all) {
    if (used + c.width > room) break;
    out.push(c);
    used += c.width;
  }
  return [...out, { text: "…", width: 1 }];
}
