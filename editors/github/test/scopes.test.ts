// Scope to colour mapping: the innermost scope with a rule decides, by dotted prefix.
import { describe, expect, it } from "vitest";
import grammarJson from "../../../syntaxes/telos.tmLanguage.json" with { type: "json" };
import { classOf } from "../src/scopes.ts";

/** Every `name`/`contentName` in the grammar. */
const scopesIn = (value: unknown, out = new Set<string>()): Set<string> => {
  if (Array.isArray(value)) for (const v of value) scopesIn(v, out);
  else if (value !== null && typeof value === "object") {
    for (const [k, v] of Object.entries(value)) {
      if ((k === "name" || k === "contentName") && typeof v === "string") for (const s of v.split(/\s+/)) out.add(s);
      else scopesIn(v, out);
    }
  }
  return out;
};

describe("classOf", () => {
  it("lets the innermost scope with a rule decide", () => {
    expect(classOf(["source.telos", "string.quoted.double.telos"])).toBe("string");
    expect(classOf(["source.telos", "string.quoted.double.telos", "meta.interpolation.telos"])).toBeNull();
    expect(
      classOf(["source.telos", "string.quoted.double.telos", "constant.character.escape.telos"]),
    ).toBe("escape");
    expect(classOf(["source.telos", "comment.line.double-slash.telos"])).toBe("comment");
    expect(classOf(["source.telos"])).toBeNull();
  });

  it("matches whole dotted segments only", () => {
    expect(classOf(["stringy.thing"])).toBeNull();
    expect(classOf(["keyword"])).toBe("keyword");
  });

  it("gives every coloured scope family of the grammar a class", () => {
    const { repository, patterns } = grammarJson as { repository: unknown; patterns: unknown };
    const missing = [...scopesIn([repository, patterns])].filter(
      (s) =>
        classOf([s]) === null &&
        !/^(source|meta|punctuation|variable\.other\.property)\b/.test(s),
    );
    expect(missing).toEqual([]);
  });
});
