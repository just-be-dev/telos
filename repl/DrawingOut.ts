// An error as the terminal shows it, on a page (site.css has its looks). A screen reader gets the
// same in words: it would read a drawing sign by sign.
import type { Html } from "@effect/ui/html";
import { pieces, spoken, type Drawing } from "./drawing.ts";

interface Told {
  readonly kind: string;
  readonly message: string;
  readonly line?: number;
  readonly col?: number;
  readonly inDefinition?: string;
}

/** The error in words. */
export const inWords = (error: Told, drawing: Drawing): ReadonlyArray<string> => {
  const { line, col = 1, inDefinition: owner = null } = error;
  return [
    `${error.kind} error: ${error.message}`,
    ...(line === undefined ? [] : [spoken({ owner, line, col, beyond: false })]),
    ...drawing.notes,
  ];
};

export const DrawingOut = <M>(h: Html.H<M>, error: Told, drawing: Drawing) => {
  // Both are on the page, and the room there is shows one.
  const picture = (drawn: string, size: string) =>
    h.pre.class("drawing", size).children(
      ...pieces(drawn).map(({ text, ink, columns }) => {
        if (ink === undefined && columns === undefined) return text;
        const classes = [
          ...(ink === undefined ? [] : [`ink-${ink}`]),
          ...(columns === undefined ? [] : [`columns-${columns}`]),
        ];
        return h.span.class(...classes).children(text);
      }),
    );
  return h.div
    .class("drawn")
    .children(
      h.div
        .class("in-words")
        .children(...inWords(error, drawing).map((text) => h.p.children(text))),
      h.div
        .class("drawings")
        .attr("aria-hidden", "true")
        .children(picture(drawing.wide, "wide"), picture(drawing.narrow, "narrow")),
    );
};
