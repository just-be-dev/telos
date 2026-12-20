import { describe, expect, it } from "@effect/vitest";
import * as Effect from "effect/Effect";
import * as Layer from "effect/Layer";
import {
  apply,
  examine,
  fences,
  Formatter,
  formatSnippet,
  isFixture,
  segments,
  SyntaxRejected,
  type Snippet,
} from "../scripts/telos-examples.ts";

// A stand-in for `telos fmt`: a program holds only declarations (a statement in
// column 0 is a syntax error, as in Telos), `BAD` never parses, and formatting
// collapses the spaces before a trailing comment.
const fake = Layer.succeed(
  Formatter,
  Formatter.of({
    format: (source) =>
      /^(let|mut|\w+\()/m.test(source) || source.includes("BAD")
        ? Effect.fail(new SyntaxRejected({ message: "<stdin>:1:1: error[syntax]" }))
        : Effect.succeed(
            source
              .split("\n")
              .map((line) => line.replace(/\s+\/\//, " //").trimEnd())
              .join("\n")
              .replace(/\n*$/, "\n"),
          ),
  }),
);

describe("segments", () => {
  it("keeps a wrapped signature and its body brace in one declaration", () => {
    const parts = segments("fn f()\n    -> Int\n{\n    1\n}\nlet x = f()\n");
    expect(parts.map((p) => [p.declaration, p.lines.length])).toEqual([
      [true, 5],
      [false, 1],
    ]);
  });

  it("attaches comments to the unit after them and remembers blank lines", () => {
    const parts = segments("let a = 1\n\n// about f\nfn f() {}\n");
    expect(parts).toEqual([
      { declaration: false, gap: false, lines: ["let a = 1"] },
      { declaration: true, gap: true, lines: ["// about f", "fn f() {}"] },
    ]);
  });
});

describe("formatSnippet", () => {
  it.effect("formats a mix of declarations and statements piece by piece", () =>
    Effect.gen(function* () {
      const out = yield* formatSnippet("fn f() {}   // f\n\nlet a = f()     // a\nf(a)\n");
      expect(out).toBe("fn f() {} // f\n\nlet a = f() // a\nf(a)\n");
    }).pipe(Effect.provide(fake)),
  );

  it.effect("fails when a piece does not parse", () =>
    Effect.gen(function* () {
      const error = yield* Effect.flip(formatSnippet("let a = BAD\n"));
      expect(error._tag).toBe("SyntaxRejected");
    }).pipe(Effect.provide(fake)),
  );
});

describe("fences", () => {
  it("finds telos fences, keeps their indentation and honours nofmt", () => {
    const md =
      "x\n\n  ```telos\n  fn f() {}\n  ```\n\n```telos nofmt (elided)\nfn g() { ... }\n```\n```text\nnot telos\n```\n";
    const found = fences("a.md", md);
    expect(found.snippets.map((s) => [s.line, s.text, s.indent])).toEqual([
      [4, "fn f() {}\n", "  "],
    ]);
    expect(found.excluded).toEqual([{ file: "a.md", line: 7, reason: "nofmt (elided)" }]);
  });
});

describe("examine and apply", () => {
  it.effect("rewrites only drifted snippets, in place", () =>
    Effect.gen(function* () {
      const md = "```telos\nfn f() {}    // f\n```\n\n   ```telos\n   fn g() {}\n   ```\n";
      const { snippets } = fences("a.md", md);
      const outcomes = yield* Effect.forEach(snippets, examine);
      expect(outcomes.map((o) => o._tag)).toEqual(["Drift", "Formatted"]);
      const drift = outcomes.flatMap((o) => (o._tag === "Drift" ? [o] : []));
      expect(apply(new Map([["a.md", md]]), drift).get("a.md")).toBe(
        "```telos\nfn f() {} // f\n```\n\n   ```telos\n   fn g() {}\n   ```\n",
      );
    }).pipe(Effect.provide(fake)),
  );

  it.effect("reports invalid code, unless the snippet expects errors", () =>
    Effect.gen(function* () {
      const base: Snippet = { kind: "embedded", file: "e.ts", line: 1, label: "x", text: "BAD\n" };
      expect((yield* examine(base))._tag).toBe("Invalid");
      expect((yield* examine({ ...base, allowInvalid: true }))._tag).toBe("ExpectedInvalid");
    }).pipe(Effect.provide(fake)),
  );

  it("drops the final newline when splicing into a template literal", () => {
    const ts = "const s = `fn f() {}  // f`;\n";
    const snippet: Snippet = {
      kind: "embedded",
      file: "s.ts",
      line: 1,
      label: "s",
      text: "fn f() {}  // f\n",
      bare: true,
      span: { start: 11, end: 26 },
    };
    const out = apply(new Map([["s.ts", ts]]), [{ snippet, expected: "fn f() {} // f\n" }]);
    expect(out.get("s.ts")).toBe("const s = `fn f() {} // f`;\n");
  });
});

describe("isFixture", () => {
  it("skips the test corpora and crate test directories", () => {
    expect(isFixture("conformance/cases/a.telos")).toBe(true);
    expect(isFixture("crates/telos-syntax/tests/x.telos")).toBe(true);
    expect(isFixture("examples/atm.telos")).toBe(false);
    expect(isFixture("std/list.telos")).toBe(false);
    expect(isFixture("test/fixtures/bind/shapes/shapes.telos")).toBe(true);
  });

  it("formats the Telos test suites", () => {
    expect(isFixture("test/lang/core.telos")).toBe(false);
    expect(isFixture("test/std/list.telos")).toBe(false);
    expect(isFixture("test/std/reject/view-item.telos")).toBe(false);
  });
});
