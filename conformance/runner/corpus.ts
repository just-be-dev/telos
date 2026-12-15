// Finding, reading, verifying and capturing the cases under conformance/cases.

import { existsSync, readFileSync, readdirSync, writeFileSync } from "node:fs";
import { dirname, join, relative } from "node:path";
import { fileURLToPath } from "node:url";
import * as Effect from "effect/Effect";
import * as Schema from "effect/Schema";
import { compare } from "./compare.ts";
import * as Fixture from "./fixture.ts";
import { HarnessError, observe } from "./reference.ts";

export const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");
export const CASES = join(ROOT, "cases");
/** Spec-mode split fixtures (see spec/README.md): reference observations too. */
export const SPEC_CASES = join(ROOT, "spec", "cases");
export const SCHEMA_FILE = join(ROOT, "case.schema.json");

export interface CaseFile {
  /** Path below cases/ without `.json`, e.g. `calls/pipes`. */
  readonly id: string;
  readonly path: string;
}

/** Every `*.json` below cases/, sorted by id. */
export function listCases(dir = CASES): Array<CaseFile> {
  const out: Array<CaseFile> = [];
  const walk = (d: string): void => {
    for (const entry of readdirSync(d, { withFileTypes: true })) {
      const path = join(d, entry.name);
      if (entry.isDirectory()) walk(path);
      else if (entry.name.endsWith(".json")) {
        out.push({ id: relative(dir, path).slice(0, -".json".length), path });
      }
    }
  };
  walk(dir);
  return out.sort((a, b) => (a.id < b.id ? -1 : a.id > b.id ? 1 : 0));
}

const strict = { onExcessProperty: "error" } as const;

const readJson = (file: CaseFile): Effect.Effect<unknown, HarnessError> =>
  Effect.try({
    try: (): unknown => JSON.parse(readFileSync(file.path, "utf8")),
    catch: (e) => new HarnessError({ message: `${file.id}: ${String(e)}` }),
  });

const readSource = (file: CaseFile, source: string): Effect.Effect<string, HarnessError> => {
  const path = join(dirname(file.path), source);
  return existsSync(path)
    ? Effect.sync(() => readFileSync(path, "utf8"))
    : Effect.fail(new HarnessError({ message: `${file.id}: missing source ${source}` }));
};

const decode = <S extends Schema.Constraint>(schema: S, file: CaseFile, json: unknown) =>
  Schema.decodeUnknownEffect(
    schema,
    strict,
  )(json).pipe(Effect.mapError((e) => new HarnessError({ message: `${file.id}: ${e.message}` })));

export interface Verdict {
  readonly id: string;
  readonly case: Fixture.Case;
  readonly mismatches: ReadonlyArray<string>;
}

/** Run a stored case on the reference and compare. */
export const verify = Effect.fn("Conformance.verify")(function* (file: CaseFile) {
  const stored = yield* decode(Fixture.Case, file, yield* readJson(file));
  const source = yield* readSource(file, stored.source);
  const observed = yield* observe(file.id, stored, source);
  const verdict: Verdict = { id: file.id, case: stored, mismatches: compare(stored, observed) };
  return verdict;
});

/** Fill in (or overwrite) a case's expectations from the reference. */
export const capture = Effect.fn("Conformance.capture")(function* (file: CaseFile) {
  const draft = yield* decode(Fixture.DraftCase, file, yield* readJson(file));
  const source = yield* readSource(file, draft.source);
  const observed = yield* observe(file.id, draft, source);
  // The written file must be a valid strict case.
  yield* decode(Fixture.Case, file, observed);
  yield* Effect.sync(() => writeFileSync(file.path, `${JSON.stringify(observed, null, 2)}\n`));
  return observed;
});

/** The JSON Schema document for case files, as written to case.schema.json. */
export const jsonSchema = (): string => {
  const doc = Schema.toJsonSchemaDocument(Fixture.Case);
  const standalone = {
    $schema: "https://json-schema.org/draft/2020-12/schema",
    title: `Telos conformance case (${Fixture.FORMAT})`,
    ...doc.schema,
    $defs: doc.definitions,
  };
  return `${JSON.stringify(standalone, null, 2)}\n`;
};
