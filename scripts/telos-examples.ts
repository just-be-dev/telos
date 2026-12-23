// Every piece of Telos a reader sees, and the formatter applied to it. The CLI entry is
// scripts/format-examples.ts (`mise run format:telos`, `mise run format:telos:check`);
// this module finds the sources, formats them with `telos fmt` and splices the results
// back, so it can be tested with a fake formatter.
//
// Sources, all formatted with the real `telos fmt` (tools/formatter.telos):
//
//   - every .telos file in the repository (tracked or new, not ignored);
//   - every ```telos fence in a Markdown file;
//   - the programs the site and REPL embed in TypeScript: the landing page example
//     (site/source.ts), the tour lessons (site/tour/lessons.ts) and the REPL's starter
//     examples (repl/examples.ts).
//
// Test fixtures are not examples: their layout can be what a test is about. Files under
// FIXTURE_ROOTS are skipped (see the list for which suites own them), except the Telos
// test suites under TELOS_SUITES, which are ordinary Telos programs and are formatted.
//
// A fence or embedded string is a snippet: a whole program, a run of statements (what
// the REPL and the tour accept at the top level), or declarations and statements in
// turn. Statements are formatted inside a function body and indented back out. Telos in
// a fence the formatter cannot parse (elided bodies such as `{ ... }`, bare signatures,
// proposed syntax) must say so with `nofmt` in its info string, as in ```telos nofmt;
// anything else that does not parse is an error. Non-Telos text belongs in ```text.

import { execFileSync, spawn } from "node:child_process";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import * as Context from "effect/Context";
import * as Effect from "effect/Effect";
import * as Layer from "effect/Layer";
import * as Schema from "effect/Schema";
import { EXAMPLES } from "../repl/examples.ts";
import { LANDING_SOURCE } from "../site/source.ts";
import { lessons } from "../site/tour/lessons.ts";
import { initialValues, sourceOf } from "../site/tour/trace.ts";

/**
 * Directories whose .telos and .md files are test fixtures, not examples. Their owners
 * decide their layout: some are negative parser cases, some pin source positions.
 */
export const FIXTURE_ROOTS: ReadonlyArray<string> = [
  "conformance/", // the conformance corpus (spec and extension cases)
  "test/", // JS test fixtures (test/fixtures/); test/lang and test/std are TELOS_SUITES
  "formal/", // minimized bug-finder findings, kept byte for byte
  "tree-sitter-telos/test/", // grammar corpus and highlight fixtures
  "blood/check/corners/", // programs whose checker reports are recorded
  "blood/differences/", // programs where an answer changed with the move to Blood
  "blood/tools/", // benchmark programs
  ".scratch/",
];

/**
 * Test suites written in Telos (`mise run std:test`), formatted like any other example.
 * They pin values and checker codes, never layout: test/std/reject only names the codes
 * a file must be rejected with.
 */
export const TELOS_SUITES: ReadonlyArray<string> = ["test/lang/", "test/std/"];

/** `crates/<name>/tests/` directories hold Rust test fixtures. */
export const isFixture = (path: string): boolean =>
  !TELOS_SUITES.some((root) => path.startsWith(root)) &&
  (FIXTURE_ROOTS.some((root) => path.startsWith(root)) || /^crates\/[^/]+\/tests\//.test(path));

// --- errors and the formatter service -------------------------------------------------

/** `telos fmt` refused the text: it is not syntactically valid Telos. */
export class SyntaxRejected extends Schema.TaggedError<
  SyntaxRejected,
  { readonly brand: unique symbol }
>()("SyntaxRejected", {
  message: Schema.String,
}) {}

/** `telos fmt` could not run or failed internally. */
export class FormatterFailed extends Schema.TaggedError<
  FormatterFailed,
  { readonly brand: unique symbol }
>()("FormatterFailed", {
  message: Schema.String,
}) {}

export interface FormatterShape {
  /** Format one program; the result ends in a newline (or is empty). */
  readonly format: (source: string) => Effect.Effect<string, SyntaxRejected | FormatterFailed>;
}

export class Formatter extends Context.Service<Formatter, FormatterShape>()(
  "telos/scripts/Formatter",
) {}

/** The native CLI's `telos fmt -`, which reads standard input and prints the result. */
export const cliFormatter = (telos: string): Layer.Layer<Formatter> =>
  Layer.succeed(
    Formatter,
    Formatter.of({
      format: (source) =>
        Effect.callback<string, SyntaxRejected | FormatterFailed>((resume) => {
          const child = spawn(telos, ["fmt", "-"], { stdio: ["pipe", "pipe", "pipe"] });
          let out = "";
          let err = "";
          child.stdout.setEncoding("utf8").on("data", (chunk: string) => (out += chunk));
          child.stderr.setEncoding("utf8").on("data", (chunk: string) => (err += chunk));
          child.on("error", (error) =>
            resume(Effect.fail(new FormatterFailed({ message: `${telos}: ${error.message}` }))),
          );
          child.on("close", (code) =>
            resume(
              code === 0
                ? Effect.succeed(out)
                : code === 1
                  ? Effect.fail(new SyntaxRejected({ message: err.trim() }))
                  : Effect.fail(new FormatterFailed({ message: `exit ${code}: ${err.trim()}` })),
            ),
          );
          child.stdin.end(source);
        }),
    }),
  );

// --- snippets ---------------------------------------------------------------------------

const DECLARATION =
  /^(pub\s+)?(opaque\s+)?(import\b|effect\b|impl\b|fn\s+[A-Za-z_]|error\s+[A-Z]|machine\b|type\s+[A-Z])/;
/** A line at column 0 that continues the unit above it rather than starting one. */
const CONTINUATION = /^([})\]|.]|->|requires\b|\?\?|<-|\|>|<\|)/;

const WRAPPER = "fn __snippet__() {";

export interface Segment {
  readonly declaration: boolean;
  /** Whether a blank line separates it from the segment before. */
  readonly gap: boolean;
  readonly lines: Array<string>;
}

/**
 * Split a snippet into runs of declarations and runs of statements. A unit starts at
 * each line in column 0 that does not continue the one above it (a closing brace, a
 * wrapped `->`, `requires` or `|` line, the body brace of a wrapped signature);
 * comments in column 0 and blank lines go with the unit after them.
 */
export const segments = (text: string): ReadonlyArray<Segment> => {
  const units: Array<Segment> = [];
  let pending: Array<string> = [];
  for (const line of text.replace(/\n$/, "").split("\n")) {
    const current = units.at(-1);
    if (line.trim() === "" || line.startsWith("//")) {
      pending.push(line);
      continue;
    }
    const continues =
      current !== undefined &&
      (/^\s/.test(line) ||
        CONTINUATION.test(line) ||
        (line.startsWith("{") && current.declaration && !endsBlock(current)));
    if (continues) {
      current.lines.push(...pending, line);
    } else {
      const head = pending.findIndex((l) => l.trim() !== "");
      const blanks = head === -1 ? pending.length : head;
      units.push({
        declaration: DECLARATION.test(line),
        gap: blanks > 0,
        lines: [...(head === -1 ? [] : pending.slice(head)), line],
      });
    }
    pending = [];
  }
  while (pending.at(-1)?.trim() === "") pending.pop();
  const last = units.at(-1);
  if (last !== undefined) last.lines.push(...pending);
  else if (pending.length > 0) units.push({ declaration: true, gap: false, lines: pending });
  // Neighbours of the same kind form one segment.
  const merged: Array<Segment> = [];
  for (const unit of units) {
    const previous = merged.at(-1);
    if (previous !== undefined && previous.declaration === unit.declaration) {
      if (unit.gap) previous.lines.push("");
      previous.lines.push(...unit.lines);
    } else merged.push({ ...unit, lines: [...unit.lines] });
  }
  return merged;
};

const endsBlock = (unit: Segment): boolean => {
  const last = unit.lines.findLast((l) => l.trim() !== "");
  return last !== undefined && /^}/.test(last);
};

/** Format statements as the body of a function, then take them back out. */
const formatStatements = Effect.fn("Snippet.formatStatements")(function* (text: string) {
  const formatter = yield* Formatter;
  const body = text
    .replace(/\n$/, "")
    .split("\n")
    .map((line) => (line === "" ? line : `    ${line}`))
    .join("\n");
  const out = yield* formatter.format(`${WRAPPER}\n${body}\n}\n`);
  const lines = out.replace(/\n$/, "").split("\n");
  const inner = lines.slice(1, -1);
  if (lines[0] !== WRAPPER || lines.at(-1) !== "}" || inner.some((l) => !/^( {4}|$)/.test(l))) {
    return yield* new FormatterFailed({ message: "statements did not stay inside the body" });
  }
  return inner.map((line) => line.slice(4)).join("\n") + "\n";
});

/**
 * Format a snippet: as a program if it is one, otherwise segment by segment. The result
 * ends in a newline. Fails with the first segment's syntax error when none of this works.
 */
export const formatSnippet = Effect.fn("Snippet.format")(function* (text: string) {
  const formatter = yield* Formatter;
  const whole = yield* Effect.result(formatter.format(text));
  if (whole._tag === "Success") return whole.success;
  if (whole.failure._tag === "FormatterFailed") return yield* whole.failure;
  const parts: Array<string> = [];
  for (const segment of segments(text)) {
    const source = segment.lines.join("\n") + "\n";
    const formatted = segment.declaration
      ? yield* formatter.format(source)
      : yield* formatStatements(source);
    if (parts.length > 0 && segment.gap) parts.push("\n");
    parts.push(formatted);
  }
  return parts.join("");
});

// --- sources ----------------------------------------------------------------------------

export type Kind = "file" | "fence" | "embedded";

export interface Snippet {
  readonly kind: Kind;
  /** Repository-relative path. */
  readonly file: string;
  /** 1-based line where the code starts (0 when unknown). */
  readonly line: number;
  /** What a reader of an error needs to find it, e.g. `lessons[values].source`. */
  readonly label: string;
  /** The Telos text, ending in a newline unless empty. */
  readonly text: string;
  /** Where the text sits in the file, if it can be replaced in place. */
  readonly span?: { readonly start: number; readonly end: number };
  /** Whether the host string has no final newline (embedded strings). */
  readonly bare?: boolean;
  /** Syntax errors are expected (the REPL's error examples). */
  readonly allowInvalid?: boolean;
  /** The fence's indentation, put back on every line it replaces. */
  readonly indent?: string;
}

/** A fence the author marked `nofmt`: counted, never formatted. */
export interface Exclusion {
  readonly file: string;
  readonly line: number;
  readonly reason: string;
}

const FENCE = /^( {0,3})(`{3,}|~{3,})[ \t]*([^\s`~]*)([^`]*)$/;

/** The ```telos fences of a Markdown file. */
export const fences = (
  file: string,
  markdown: string,
): { snippets: Array<Snippet>; excluded: Array<Exclusion> } => {
  const snippets: Array<Snippet> = [];
  const excluded: Array<Exclusion> = [];
  const lines = markdown.split("\n");
  let offset = 0;
  const starts = lines.map((line) => {
    const at = offset;
    offset += line.length + 1;
    return at;
  });
  for (let i = 0; i < lines.length; i++) {
    const open = (lines[i] ?? "").match(FENCE);
    if (open === null) continue;
    const [, indent = "", marker = "", language = "", rest = ""] = open;
    const close = new RegExp(`^ {0,3}${marker[0] === "`" ? "`" : "~"}{${marker.length},}\\s*$`);
    let j = i + 1;
    while (j < lines.length && !close.test(lines[j] ?? "")) j++;
    const body = lines
      .slice(i + 1, j)
      .map((l) => (l.startsWith(indent) ? l.slice(indent.length) : l));
    if (language === "telos") {
      if (/\bnofmt\b/.test(rest)) {
        excluded.push({ file, line: i + 1, reason: rest.trim() });
      } else {
        const start = starts[i + 1] ?? markdown.length;
        const end = starts[j] ?? markdown.length;
        snippets.push({
          kind: "fence",
          file,
          line: i + 2,
          label: "```telos fence",
          text: body.length === 0 ? "" : body.join("\n") + "\n",
          span: { start, end },
          ...(indent === "" ? {} : { indent }),
        });
      }
    }
    i = j;
  }
  return { snippets, excluded };
};

/** The strings the site and REPL load into an editor or show as code. */
const embeddedSources = (): Array<{
  file: string;
  label: string;
  text: string;
  allowInvalid?: boolean;
}> => [
  { file: "site/source.ts", label: "LANDING_SOURCE", text: LANDING_SOURCE },
  ...lessons.map((lesson) => ({
    file: "site/tour/lessons.ts",
    label: `lesson "${lesson.slug}" source`,
    text: lesson.source,
  })),
  // Written with marks and inputs, so they are checked but not rewritten in place.
  ...lessons.flatMap((lesson) =>
    (lesson.sections ?? []).map(({ form, example }) => ({
      file: `site/tour/${lesson.slug}.ts`,
      label: `lesson "${lesson.slug}" section "${form}"`,
      text: sourceOf(example, initialValues(example)),
    })),
  ),
  ...EXAMPLES.flatMap((example) =>
    example.steps.map((step, i) => ({
      file: "repl/examples.ts",
      label: `example "${example.id}" step ${i + 1}`,
      text: step,
      ...(example.expectsErrors === true ? { allowInvalid: true } : {}),
    })),
  ),
];

/** Where `text` sits in a TypeScript file as the raw body of a template literal, if once. */
const literalSpan = (source: string, text: string): { start: number; end: number } | undefined => {
  if (/[`\\]|\$\{/.test(text)) return undefined;
  const needle = "`" + text + "`";
  const at = source.indexOf(needle);
  if (at === -1 || source.indexOf(needle, at + 1) !== -1) return undefined;
  return { start: at + 1, end: at + 1 + text.length };
};

const lineOf = (source: string, offset: number): number =>
  source.slice(0, offset).split("\n").length;

/** Every snippet in the repository, and the fences marked `nofmt`. */
export const collect = (
  root: string,
): { snippets: Array<Snippet>; excluded: Array<Exclusion>; fixtures: number } => {
  const files = execFileSync(
    "git",
    ["ls-files", "--cached", "--others", "--exclude-standard", "--", "*.telos", "*.md"],
    { cwd: root, encoding: "utf8" },
  )
    .split("\n")
    .filter((f) => f !== "")
    .sort();
  const snippets: Array<Snippet> = [];
  const excluded: Array<Exclusion> = [];
  let fixtures = 0;
  for (const file of files) {
    if (isFixture(file)) {
      if (file.endsWith(".telos")) fixtures++;
      continue;
    }
    let text: string;
    try {
      text = readFileSync(join(root, file), "utf8");
    } catch {
      continue; // deleted in the worktree but still in the index
    }
    if (file.endsWith(".telos")) {
      snippets.push({
        kind: "file",
        file,
        line: 1,
        label: "file",
        text,
        span: { start: 0, end: text.length },
      });
    } else {
      const found = fences(file, text);
      snippets.push(...found.snippets);
      excluded.push(...found.excluded);
    }
  }
  const hosts = new Map<string, string>();
  for (const entry of embeddedSources()) {
    const host = hosts.get(entry.file) ?? readFileSync(join(root, entry.file), "utf8");
    hosts.set(entry.file, host);
    const span = literalSpan(host, entry.text);
    snippets.push({
      kind: "embedded",
      file: entry.file,
      line: span === undefined ? 0 : lineOf(host, span.start),
      label: entry.label,
      text: entry.text === "" ? "" : entry.text + "\n",
      bare: true,
      ...(span === undefined ? {} : { span }),
      ...(entry.allowInvalid === true ? { allowInvalid: true } : {}),
    });
  }
  return { snippets, excluded, fixtures };
};

// --- checking and writing ------------------------------------------------------------------

export type Outcome =
  | { readonly _tag: "Formatted"; readonly snippet: Snippet }
  | { readonly _tag: "Drift"; readonly snippet: Snippet; readonly expected: string }
  | { readonly _tag: "Invalid"; readonly snippet: Snippet; readonly message: string }
  | { readonly _tag: "ExpectedInvalid"; readonly snippet: Snippet };

/** Format one snippet and say whether it already matches. Formatting must be idempotent. */
export const examine = Effect.fn("Snippet.examine")(function* (snippet: Snippet) {
  const formatter = yield* Formatter;
  const format = (text: string) =>
    snippet.kind === "file" ? formatter.format(text) : formatSnippet(text);
  const formatted = yield* Effect.result(format(snippet.text));
  if (formatted._tag === "Failure") {
    const error = formatted.failure;
    if (error._tag === "FormatterFailed") return yield* error;
    return snippet.allowInvalid === true
      ? ({ _tag: "ExpectedInvalid", snippet } satisfies Outcome)
      : ({ _tag: "Invalid", snippet, message: error.message } satisfies Outcome);
  }
  const expected = formatted.success;
  if ((yield* format(expected)) !== expected) {
    return yield* new FormatterFailed({
      message: `${snippet.file}:${snippet.line}: formatting is not idempotent`,
    });
  }
  return expected === snippet.text
    ? ({ _tag: "Formatted", snippet } satisfies Outcome)
    : ({ _tag: "Drift", snippet, expected } satisfies Outcome);
});

/** Replace each drifted snippet that has a span; returns the new file contents by path. */
export const apply = (
  contents: ReadonlyMap<string, string>,
  drift: ReadonlyArray<{ snippet: Snippet; expected: string }>,
): Map<string, string> => {
  const byFile = new Map<string, Array<{ snippet: Snippet; expected: string }>>();
  for (const d of drift) {
    if (d.snippet.span === undefined) continue;
    byFile.set(d.snippet.file, [...(byFile.get(d.snippet.file) ?? []), d]);
  }
  const out = new Map<string, string>();
  for (const [file, edits] of byFile) {
    let text = contents.get(file);
    if (text === undefined) continue;
    for (const { snippet, expected } of edits.sort(
      (a, b) => (b.snippet.span?.start ?? 0) - (a.snippet.span?.start ?? 0),
    )) {
      const span = snippet.span;
      if (span === undefined) continue;
      const replacement =
        snippet.bare === true
          ? expected.replace(/\n$/, "")
          : expected.replace(/^(?=.)/gm, snippet.indent ?? "");
      text = text.slice(0, span.start) + replacement + text.slice(span.end);
    }
    out.set(file, text);
  }
  return out;
};
