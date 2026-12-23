// Link-preview metadata (Open Graph and X cards). Crawlers do not run scripts, so
// site/build.ts puts these tags in the HTML files themselves.
import { pathFor, type Lesson } from "./tour/lessons.ts";

// Always production: og:image must be absolute, and a preview deploy is not canonical.
export const SITE_ORIGIN = "https://telos.just-be.dev";

/** The preview image: design/telos/telos-social.png, published at the site root. */
export const SOCIAL_IMAGE = {
  file: "telos-social.png",
  type: "image/png",
  width: 1200,
  height: 630,
  alt: "Telos: a type-safe, functional embedded scripting language with first-class effects. Blue parallel lines curve across a black background.",
} as const;

export interface SocialPage {
  readonly title: string;
  readonly description: string;
  /** Absolute path of the page on the site, with its trailing slash. */
  readonly path: string;
}

export type SocialTag =
  | { readonly property: string; readonly content: string }
  | { readonly name: string; readonly content: string };

export function socialTags({ title, description, path }: SocialPage): ReadonlyArray<SocialTag> {
  const image = `${SITE_ORIGIN}/${SOCIAL_IMAGE.file}`;
  return [
    { property: "og:title", content: title },
    { property: "og:description", content: description },
    { property: "og:type", content: "website" },
    { property: "og:url", content: `${SITE_ORIGIN}${path}` },
    { property: "og:site_name", content: "Telos" },
    { property: "og:image", content: image },
    { property: "og:image:type", content: SOCIAL_IMAGE.type },
    { property: "og:image:width", content: String(SOCIAL_IMAGE.width) },
    { property: "og:image:height", content: String(SOCIAL_IMAGE.height) },
    { property: "og:image:alt", content: SOCIAL_IMAGE.alt },
    { name: "twitter:card", content: "summary_large_image" },
    { name: "twitter:title", content: title },
    { name: "twitter:description", content: description },
    { name: "twitter:image", content: image },
    { name: "twitter:image:alt", content: SOCIAL_IMAGE.alt },
  ];
}

const escape = (s: string): string =>
  s.replaceAll("&", "&amp;").replaceAll('"', "&quot;").replaceAll("<", "&lt;");

/** `html`, a page with a literal head, with the tags for `page` at the end of it. */
export function withSocialTags(html: string, page: SocialPage): string {
  const parts = html.split("</head>");
  if (parts.length !== 2) throw new Error(`${page.path}: expected exactly one </head>`);
  const tags = socialTags(page).map((tag) => {
    const key = "property" in tag ? `property="${tag.property}"` : `name="${tag.name}"`;
    return `  <meta ${key} content="${escape(tag.content)}" />\n  `;
  });
  return `${parts[0]}${tags.join("")}</head>${parts[1]}`;
}

/** Same title and description as repl/Page.ts sets when it starts. */
export const REPL_SOCIAL: SocialPage = {
  title: "Telos REPL",
  description: "Run Telos in your browser.",
  path: "/repl/",
};

/** Same title as site/tour/Page.ts sets; the intro without its `code` marks. */
export const lessonSocial = (lesson: Lesson): SocialPage => ({
  title: `${lesson.title} · Telos tour`,
  description: lesson.intro.replaceAll("`", ""),
  path: pathFor(lesson),
});
