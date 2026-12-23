// Link previews: the tags crawlers read, and the image they point at.
import { readFileSync } from "node:fs";
import { HtmlServer } from "@effect/ui/html";
import { Effect } from "effect";
import { describe, expect, it } from "vitest";
import { Landing } from "../site/Landing.ts";
import { lessonSocial, REPL_SOCIAL, SOCIAL_IMAGE, withSocialTags } from "../site/social.ts";
import { lessons } from "../site/tour/lessons.ts";

const read = (path: string) => readFileSync(new URL(`../${path}`, import.meta.url));
const count = (html: string, text: string) => html.split(text).length - 1;

const expectCard = (html: string, url: string) => {
  const image = "https://telos.just-be.dev/telos-social.png";
  for (const tag of [
    `property="og:url" content="${url}"`,
    `property="og:image" content="${image}"`,
    `property="og:image:width" content="1200"`,
    `property="og:image:height" content="630"`,
    `property="og:image:type" content="image/png"`,
    `name="twitter:card" content="summary_large_image"`,
    `name="twitter:image" content="${image}"`,
  ])
    expect(count(html, tag), tag).toBe(1);
  for (const key of ["og:title", "og:description", "og:image:alt", "twitter:title"])
    expect(count(html, `="${key}"`), key).toBe(1);
};

describe("link previews", () => {
  it("describes the image as it is", () => {
    const png = read(`design/telos/${SOCIAL_IMAGE.file}`);
    expect(png.subarray(1, 4).toString()).toBe("PNG");
    expect([png.readUInt32BE(16), png.readUInt32BE(20)]).toEqual([
      SOCIAL_IMAGE.width,
      SOCIAL_IMAGE.height,
    ]);
  });

  it("puts a card in the landing page's static head", async () => {
    const page = await Effect.runPromise(HtmlServer.renderToHtml(Landing, {}, { static: true }));
    expectCard(page.head, "https://telos.just-be.dev/");
  });

  it("gives the REPL and every lesson its own card", () => {
    expectCard(
      withSocialTags(read("repl/index.html").toString(), REPL_SOCIAL),
      "https://telos.just-be.dev/repl/",
    );
    const tour = read("site/tour/index.html").toString();
    for (const lesson of lessons) {
      const slug = lesson.slug === "" ? "" : `${lesson.slug}/`;
      expectCard(
        withSocialTags(tour, lessonSocial(lesson)),
        `https://telos.just-be.dev/tour/${slug}`,
      );
    }
  });

  it("escapes text in attributes", () => {
    const page = { title: 'a "b" <c> & d', description: "$& $1", path: "/" };
    const html = withSocialTags("<head></head>", page);
    expect(html).toContain('content="a &quot;b&quot; &lt;c> &amp; d"');
    expect(html).toContain('content="$& $1"'.replace("&", "&amp;"));
  });
});
