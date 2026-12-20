// The landing page at `/`. Static: site/build.ts renders it to dist/index.html.
// Its one script (site/home.ts, same-origin, so the strict CSP holds) turns the
// static example into the tour's runnable editor and adds the lockup handoff in
// browsers without CSS scroll-driven animations; the page works without it.
// The page reads what (hero), why (#language) and how (#example, the editor).
import { Head, type View } from "@effect/ui";
import { Html, HtmlHead } from "@effect/ui/html";
import { Schema } from "effect";
import { highlighted } from "./highlight.ts";
import { GITHUB_URL, LANDING_RESULT, LANDING_SOURCE, REPL_PATH } from "./source.ts";

const TITLE = "Telos · a small language with direct effects";
const LEAD =
  "A small, typed, functional scripting language for embedding in apps. Scripts express the logic. Your app controls what they can do.";
const DESCRIPTION =
  "Telos is a small, typed, functional scripting language for embedding in apps. Scripts express the logic. Your app controls what they can do.";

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
        h.a.class("link").attr("href", "#language").children("Why"),
        h.a.class("link").attr("href", "#example").children("Try it"),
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
                  "Requests are function calls.",
                  "A script asks your app for what it needs with an ordinary call. Telos calls these requests ",
                  h.em.children("effects"),
                  ".",
                ),
                Point(
                  h,
                  "Swap handlers, keep the script.",
                  "Your app answers each effect with a ",
                  h.em.children("handler"),
                  ". A test can plug in different ones.",
                ),
                Point(
                  h,
                  "Know what a script needs before it runs.",
                  "Telos checks which effects a script uses, so your app sees them before anything starts.",
                ),
              ),
          ),
        h.section
          .attr("id", "example")
          .attr("aria-labelledby", "example-h")
          .children(
            h.h2.attr("id", "example-h").children("Try it"),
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
