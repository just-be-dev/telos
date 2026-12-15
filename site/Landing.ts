// The landing page at `/`. Static: site/build.ts renders it to dist/index.html
// with no script, so it works under the strictest CSP.
import { Head } from "@effect/ui";
import { Html, HtmlHead } from "@effect/ui/html";
import { Schema } from "effect";
import { GITHUB_URL, LANDING_RESULT, LANDING_SOURCE, REPL_PATH } from "./source.ts";

const TITLE = "Telos · a small language with direct effects";
const DESCRIPTION =
  "Telos is an embeddable scripting language where effects are called directly, handlers are scoped implementations, and every run is deterministic and resumable.";

const LandingDef = Html.component({
  name: "Landing",
  model: Schema.Struct({}),
  message: Schema.Never,
});

const Nav = <M>(h: Html.H<M>) =>
  h.header
    .class("top")
    .children(
      h.nav
        .class("bar")
        .attr("aria-label", "Telos")
        .children(
          h.a.class("brand").attr("href", "/").children("telos"),
          h.a.class("link").attr("href", "#language").children("Language"),
          h.a.class("link").attr("href", "#example").children("Example"),
          h.a.class("link").attr("href", REPL_PATH).children("REPL"),
          h.a.class("link").attr("href", GITHUB_URL).children("GitHub"),
        ),
    );

const Point = <M>(h: Html.H<M>, name: string, body: string) =>
  h.li.children(h.strong.children(name), h.span.children(` ${body}`));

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
    HtmlHead.link({ rel: "stylesheet", href: "/site.css" }),
  ],
  view: (h) =>
    h.div.class("page").children(
      Nav(h),
      h.main.children(
        h.section
          .class("hero")
          .children(
            h.h1.children("Telos"),
            h.p
              .class("lead")
              .children(
                "A small language where effects are called directly and handled by whoever is in scope.",
              ),
            h.p
              .class("actions")
              .children(
                h.a.class("button", "primary").attr("href", REPL_PATH).children("Open the REPL"),
                h.a.class("button").attr("href", GITHUB_URL).children("View on GitHub"),
              ),
          ),
        h.section
          .attr("id", "language")
          .attr("aria-labelledby", "language-h")
          .children(
            h.h2.attr("id", "language-h").children("The language"),
            h.p.children(
              "Telos is meant to be embedded: a host loads a script, the script asks for things, the host answers. Nothing is hidden in a monad or a callback.",
            ),
            h.ul
              .class("points")
              .children(
                Point(
                  h,
                  "Direct effects.",
                  "Call Counter.Next like a function. No async colouring.",
                ),
                Point(
                  h,
                  "Scoped implementations.",
                  "impl … for Effect is installed with `with`, for exactly one expression.",
                ),
                Point(
                  h,
                  "Host requirements.",
                  "Operations nobody handles suspend the program and go to the host.",
                ),
                Point(
                  h,
                  "One-shot resumption.",
                  "A suspension is resumed once, so runs stay deterministic.",
                ),
                Point(h, "No eval.", "A tree-walking interpreter; no code generation."),
              ),
          ),
        h.section
          .attr("id", "example")
          .attr("aria-labelledby", "example-h")
          .children(
            h.h2.attr("id", "example-h").children("An example"),
            h.p.children(
              "A counter handled entirely inside main. Both pairs draw from one implementation.",
            ),
            h.pre.class("code").attr("tabindex", "0").children(h.code.children(LANDING_SOURCE)),
            h.p
              .class("result")
              .children(
                h.span.class("prompt").children("› "),
                "main() ",
                h.span.class("arrow").children("= "),
                LANDING_RESULT,
              ),
            h.p.children(
              h.a.attr("href", REPL_PATH).children("Try it in the REPL"),
              ", then change the starting number.",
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
