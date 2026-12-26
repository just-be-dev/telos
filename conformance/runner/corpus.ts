// Finding, reading and decoding the cases of the corpora.

import { existsSync, readFileSync, readdirSync } from "node:fs";
import { dirname, join, relative } from "node:path";
import { fileURLToPath } from "node:url";
import * as Effect from "effect/Effect";
import * as Schema from "effect/Schema";
import * as Fixture from "./fixture.ts";

/** The case file is malformed or its source is missing. */
export class HarnessError extends Schema.TaggedError<
  HarnessError,
  { readonly brand: unique symbol }
>()("HarnessError", { message: Schema.String }) {}

export const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");
/** The folders with cases: the core corpus, its split fixtures (spec/README.md) and the extensions. */
const CASES = ["cases", "spec/cases", "extensions/cases"].map((d) => join(ROOT, d));
export const SCHEMA_FILE = join(ROOT, "case.schema.json");

export interface CaseFile {
  /** Path below cases/ without `.json`, e.g. `calls/pipes`. */
  readonly id: string;
  readonly path: string;
}

/** Every case of the corpora, sorted by id. */
export const listCases = (): Array<CaseFile> => CASES.flatMap(casesBelow).sort(byId);

const byId = (a: CaseFile, b: CaseFile): number => (a.id < b.id ? -1 : a.id > b.id ? 1 : 0);

function casesBelow(dir: string): Array<CaseFile> {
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
  return out;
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

/**
 * Decode a stored case strictly against the format and check that its source
 * exists. Nothing runs: the runner in blood/conformance executes cases.
 */
export const validate = Effect.fn("Conformance.validate")(function* (file: CaseFile) {
  const stored = yield* decode(Fixture.Case, file, yield* readJson(file));
  yield* readSource(file, stored.source);
  for (const module of Object.values(stored.modules ?? {})) {
    yield* readSource(file, module);
  }
  return stored;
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
