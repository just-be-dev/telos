// TextMate scopes to the few colours GitHub's own highlighting uses. Each class is a
// CSS custom highlight named `telos-<class>`, coloured in content.css with GitHub's
// `--color-prettylights-syntax-*` variables, so light, dark and high-contrast themes
// all apply.

export const CLASSES = [
  "comment",
  "string",
  "escape",
  "constant",
  "keyword",
  "function",
  "type",
  "variable",
  "invalid",
] as const;

export type HighlightClass = (typeof CLASSES)[number];

// Longest prefix first within a scope; the innermost scope with a rule decides.
const RULES: ReadonlyArray<readonly [prefix: string, cls: HighlightClass | null]> = [
  ["comment", "comment"],
  ["invalid", "invalid"],
  ["constant.character.escape", "escape"],
  ["punctuation.section.interpolation", "escape"],
  ["variable.other.readwrite", "variable"],
  ["string", "string"],
  ["constant", "constant"],
  ["support.type", "constant"],
  ["storage", "keyword"],
  ["keyword", "keyword"],
  ["entity.name.function", "function"],
  ["entity.name.label", "variable"],
  ["entity.name", "type"],
  ["variable.parameter", "variable"],
  ["variable.other.definition", "variable"],
  ["variable.language", "variable"],
  // Field names and plain uses keep the text colour, as on GitHub.
  ["variable.other.property", null],
  ["meta.interpolation", null],
];

const matches = (scope: string, prefix: string): boolean =>
  scope === prefix || (scope.startsWith(prefix) && scope.charCodeAt(prefix.length) === 46); // "."

const cache = new Map<string, HighlightClass | null>();

/** The highlight class for one scope, or null when the scope has no colour of its own. */
const classOfScope = (scope: string): HighlightClass | null | undefined => {
  const cached = cache.get(scope);
  if (cached !== undefined || cache.has(scope)) return cached;
  let found: HighlightClass | null | undefined;
  for (const [prefix, cls] of RULES) {
    if (matches(scope, prefix)) {
      found = cls;
      break;
    }
  }
  if (found !== undefined) cache.set(scope, found);
  return found;
};

/** The class of a token's scope stack (outermost first): the innermost scope with a rule wins. */
export const classOf = (scopes: ReadonlyArray<string>): HighlightClass | null => {
  for (let i = scopes.length - 1; i >= 0; i--) {
    const scope = scopes[i];
    if (scope === undefined) continue;
    const cls = classOfScope(scope);
    if (cls !== undefined) return cls;
  }
  return null;
};
