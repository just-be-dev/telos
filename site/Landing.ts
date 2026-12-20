// The landing page at `/`. Static: site/build.ts renders it to dist/index.html.
// Its one script (site/home.ts, same-origin, so the strict CSP holds) only adds the
// lockup handoff in browsers without CSS scroll-driven animations; the page works
// without it.
import { Head } from "@effect/ui";
import { Html, HtmlHead } from "@effect/ui/html";
import { Schema } from "effect";
import { highlighted } from "./highlight.ts";
import { GITHUB_URL, LANDING_RESULT, LANDING_SOURCE, REPL_PATH } from "./source.ts";

const TITLE = "Telos · a small language with direct effects";
const DESCRIPTION =
  "Telos is an embeddable scripting language with deterministic, resumable runs. Call effects directly and choose a handler for each scope.";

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
        h.a.class("link").attr("href", "#language").children("Language"),
        h.a.class("link").attr("href", "#example").children("Example"),
        h.a.class("link").attr("href", REPL_PATH).children("REPL"),
        h.a.class("link").attr("href", GITHUB_URL).children("GitHub"),
      ),
  );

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
            h.p
              .class("lead")
              .children(
                "A small scripting language where you call effects like functions and choose where to handle them.",
              ),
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
            h.h2.attr("id", "language-h").children("The language"),
            h.p.children(
              "Say a Telos script decides that refunds over $100 need approval. It asks for approval with an ordinary function call, without knowing how approval works.",
            ),
            h.p.children(
              "Your app decides that. It can ask a manager and pause the script until they reply. A test can just say yes. Same script.",
            ),
            h.p.children(
              "The request is an effect, and what answers it is a handler. Telos knows every request a script can make, so a missing handler shows up before anything runs.",
            ),
          ),
        h.section
          .attr("id", "example")
          .attr("aria-labelledby", "example-h")
          .children(
            h.h2.attr("id", "example-h").children("An example"),
            h.p.children(
              "Both pairs share the counter inside main. The second pair starts at 12 because the first pair already used 10 and 11.",
            ),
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
