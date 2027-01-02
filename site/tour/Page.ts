import { Head } from "@effect/ui";
import { BrowserHost } from "@effect/ui/html";
import { GITHUB_URL, REPL_PATH } from "../source.ts";
import { Explorer, type Section } from "./Explorer.ts";
import { type Lesson, lessons, pathFor } from "./lessons.ts";
import { liveWorkbench, liveWorkspace, uiLink } from "./LiveWorkbench.ts";
import { Message, type Model } from "./Session.ts";
import { type H, replLink, workbench, workspace } from "./Workbench.ts";

const number = (n: number) => String(n).padStart(2, "0");
const inline = (h: H, text: string) =>
  text.split("`").map((part, i) => (i % 2 === 0 ? part : h.code.children(part)));

const contents = (h: H, current: Lesson, expanded: boolean) =>
  h.nav
    .class("contents", expanded ? "expanded" : "collapsed")
    .attr("aria-label", "Tour contents")
    .children(
      h.button
        .class("toggle")
        .attrs({ "aria-expanded": String(expanded), "aria-controls": "lessons" })
        .on("click", Message.ToggleContents())
        .children("Contents", expanded ? " −" : " +"),
      h.div.attr("id", "lessons").children(
        h.div.class("contents-title").children("Contents"),
        lessons.map((item, i) =>
          h.div.children(
            lessons[i - 1]?.group !== item.group ? h.div.class("group").children(item.group) : null,
            h.a
              .attr("href", pathFor(item))
              .attr("aria-current", item === current ? "page" : undefined)
              .children(h.span.children(number(i + 1)), item.title),
          ),
        ),
      ),
    );

const section = (h: H, { form, title, text, example }: Section) =>
  h.section
    .class("form")
    .children(
      h.h2.children(title),
      h.div.class("syntax").children(h.code.children(form)),
      h.p.children(inline(h, text)),
      Explorer(h, { key: form, props: { example } }),
    );

const lessonPage = (
  h: H,
  model: Model,
  lesson: Lesson,
  work: ReturnType<typeof workspace | typeof liveWorkspace>,
) => {
  const i = lessons.indexOf(lesson);
  const prev = lessons[i - 1];
  const next = lessons[i + 1];
  return h.div.class("tour").children(
    h.a.class("skip").attr("href", "#lesson").children("Skip to lesson"),
    h.header
      .class("masthead")
      .children(
        h.a.attr("href", "/").children(h.img.attrs({ src: "/lockup.svg", alt: "Telos" })),
        h.span.children("Language tour"),
        h.a.attr("href", REPL_PATH).children("REPL"),
        h.a.attr("href", GITHUB_URL).children("GitHub ↗"),
      ),
    h.div.class("layout").children(
      contents(h, lesson, model.contents),
      h.main.attr("id", "lesson").children(
        h.div
          .class("progress")
          .children(
            `Lesson ${number(i + 1)} / ${lessons.length}`,
            h.span
              .attr("aria-hidden", "true")
              .children(lessons.map((_, n) => h.span.class(n <= i ? "filled" : "empty"))),
          ),
        h.h1.children(lesson.title),
        h.p.children(inline(h, lesson.intro)),
        h.p.children(inline(h, lesson.explanation)),
        work,
        h.div
          .class("challenge")
          .children(h.strong.children("Try this"), h.span.children(inline(h, lesson.challenge))),
        lesson.sections?.map((item) => section(h, item)),
        h.nav
          .class("paging")
          .attr("aria-label", "Lesson navigation")
          .children(
            prev
              ? h.a.attr("href", pathFor(prev)).children("← Previous", h.span.children(prev.title))
              : null,
            next
              ? h.a.attr("href", pathFor(next)).children(h.span.children(next.title), "Next →")
              : lesson.live
                ? uiLink(h)
                : replLink(h, model.source),
          ),
      ),
    ),
  );
};

/** Shows `lesson` in `root`. */
export const show = (lesson: Lesson, root: HTMLElement) => {
  const page = {
    name: "Tour",
    source: lesson.source,
    head: () => [Head.title(`${lesson.title} · Telos tour`)],
  };
  if (lesson.live) {
    const live = liveWorkbench({
      ...page,
      view: (h, model) => lessonPage(h, model, lesson, liveWorkspace(h, model)),
    });
    return BrowserHost.mount(live, {}, root);
  }
  const tour = workbench({
    ...page,
    view: (h, model) => lessonPage(h, model, lesson, workspace(h, model)),
  });
  return BrowserHost.mount(tour, {}, root);
};
