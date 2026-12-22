// The landing page at `/`. Static: site/build.ts renders it to dist/index.html.
// Its one script (site/home.ts, same-origin, so the strict CSP holds) turns the
// static example into the tour's runnable editor and adds the lockup handoff in
// browsers without CSS scroll-driven animations; the page works without it.
// The page reads what (hero), why (#language), how (#example, the editor) and
// where to go next (#next).
import { Head, type View } from "@effect/ui";
import { Html, HtmlHead } from "@effect/ui/html";
import { Schema } from "effect";
import { highlighted } from "./highlight.ts";
import { GITHUB_URL, LANDING_RESULT, LANDING_SOURCE, REPL_PATH } from "./source.ts";

const TITLE = "Telos · an embedded scripting language with effects";
const LEAD =
  "A small, typed, functional, embedded scripting language with a first class effects system.";
const DESCRIPTION = `${LEAD} A script calls an effect like an ordinary function. The host decides how to handle it.`;
const DOCS = `${GITHUB_URL}/blob/main`;

const LandingDef = Html.component({
  name: "Landing",
  model: Schema.Struct({}),
  message: Schema.Never,
});

const Nav = <M>(h: Html.H<M>) =>
  h.header.class("top").children(
    h.nav
      .class("bar")
      .attr("aria-label", "Telos")
      .children(
        h.a
          .class("brand")
          .attr("href", "/")
          .children(h.img.attr("src", "/lockup.svg").attr("alt", "Telos")),
        h.a.class("link").attr("href", "/tour/").children("Tour"),
        h.a.class("link").attr("href", REPL_PATH).children("REPL"),
        h.a.class("link").attr("href", GITHUB_URL).children("GitHub"),
      ),
  );

const Point = <M>(h: Html.H<M>, name: string, ...body: View.Children<M, never>) =>
  h.li.children(h.strong.children(name), " ", ...body);

export const Landing = LandingDef.make({
  init: () => ({}),
  update: {},
  head: () => [
    Head.title(TITLE),
    HtmlHead.lang("en"),
    HtmlHead.meta({ name: "description", content: DESCRIPTION }),
    HtmlHead.meta({ property: "og:title", content: TITLE }),
    HtmlHead.meta({ property: "og:description", content: DESCRIPTION }),
    HtmlHead.meta({ property: "og:type", content: "website" }),
    HtmlHead.link({ rel: "icon", href: "/mark.svg" }),
    HtmlHead.link({ rel: "stylesheet", href: "/site.css" }),
  ],
  view: (h) =>
    h.div.class("page", "home").children(
      Nav(h),
      h.main.children(
        h.section
          .class("hero")
          .children(
            h.h1.children(h.img.attr("src", "/lockup.svg").attr("alt", "Telos")),
            h.p.class("lead").children(LEAD),
            h.p
              .class("actions")
              .children(
                h.a.class("button", "primary").attr("href", "/tour/").children("Take the tour"),
                h.a.class("button").attr("href", REPL_PATH).children("Open the REPL"),
              ),
          ),
        h.section
          .attr("id", "language")
          .attr("aria-labelledby", "language-h")
          .children(
            h.h2.attr("id", "language-h").children("Why Telos"),
            h.ul
              .class("points")
              .children(
                Point(
                  h,
                  "Effects connect scripts to the host.",
                  "A script calls an effect like an ordinary function. The host decides how to handle it.",
                ),
                Point(
                  h,
                  "Swap handlers, keep the script.",
                  "The code that answers an effect is a ",
                  h.em.children("handler"),
                  ". Your app can use one that reads a database, and a test can use one that returns a fixed value. The script stays the same.",
                ),
                Point(
                  h,
                  "Know what a script needs before it runs.",
                  "Telos works out which effects each function needs as it loads a script. Your app can read that list and decide whether to run it.",
                ),
              ),
          ),
        h.section
          .attr("id", "example")
          .attr("aria-labelledby", "example-h")
          .children(
            h.h2.attr("id", "example-h").children("Try it"),
            h.p.children(
              "The ",
              h.code.children("label"),
              " function needs a stock count, so it calls ",
              h.code.children("Shop.Stock"),
              " like a function. ",
              h.code.children("fixed_stock"),
              " is a handler that always returns the same count, and ",
              h.code.children("given"),
              " uses it for this one call.",
            ),
            // site/home.ts replaces this static copy with the runnable editor.
            h.div.attr("id", "playground").children(
              h.pre
                .class("code")
                .attr("tabindex", "0")
                .children(h.code.children(...highlighted(h, LANDING_SOURCE))),
              h.p
                .class("result")
                .children(
                  h.span.class("prompt").children("› "),
                  "main() ",
                  h.span.class("arrow").children("= "),
                  LANDING_RESULT,
                ),
            ),
            h.p.children("Edit the code and it runs again. Try these changes:"),
            // test/site.test.ts makes each of these edits.
            h.ul
              .class("points")
              .children(
                h.li.children(
                  "Change ",
                  h.code.children("fixed_stock(1)"),
                  " to ",
                  h.code.children("fixed_stock(12)"),
                  ". The same ",
                  h.code.children("label"),
                  " function gives a different result.",
                ),
                h.li.children(
                  "Delete ",
                  h.code.children("given fixed_stock(1)"),
                  ". With no handler in the script, the request goes to the host. Here the host is this page, so it asks you for the count.",
                ),
                h.li.children(
                  "Replace ",
                  h.code.children("requires Shop"),
                  " with ",
                  h.code.children("requires {}"),
                  ", which says ",
                  h.code.children("label"),
                  " needs no effects. Telos rejects the script without running it.",
                ),
              ),
          ),
        h.section
          .attr("id", "next")
          .attr("aria-labelledby", "next-h")
          .children(
            h.h2.attr("id", "next-h").children("Where to go next"),
            h.ul
              .class("points")
              .children(
                h.li.children(
                  h.a.attr("href", "/tour/").children("The tour"),
                  " teaches the syntax first, then effects, state machines and errors. You can edit the code on every page.",
                ),
                h.li.children(
                  h.a.attr("href", `${DOCS}/docs/embedding.md`).children("The embedding guide"),
                  " shows how to load a script and answer its effects from Rust or JavaScript.",
                ),
                h.li.children(
                  h.a.attr("href", `${DOCS}/README.md#examples`).children("The examples"),
                  " include an ATM, two-player checkers and an agent harness.",
                ),
                h.li.children(
                  "Telos is pre-release, with no crates.io or npm package yet. ",
                  h.a
                    .attr("href", `${DOCS}/docs/implementation.md`)
                    .children("Implementation status"),
                  " lists what works today.",
                ),
              ),
          ),
      ),
      h.footer
        .class("foot")
        .children(
          h.span.children("Telos · a prototype of working draft 0.1"),
          h.a.attr("href", GITHUB_URL).children("just-be-dev/telos"),
        ),
    ),
});
