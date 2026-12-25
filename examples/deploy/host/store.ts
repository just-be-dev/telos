// What was deployed last time, in one file. A shared store also has to keep two deploys from running at
// once. This one is for one person on one machine.
import { existsSync, readFileSync, renameSync, writeFileSync } from "node:fs";
import * as Effect from "effect/Effect";
import * as Layer from "effect/Layer";
import * as Option from "effect/Option";
import { Json, State, type Row } from "./bindings/index.ts";

type Plain = null | boolean | number | string | Plain[] | { [name: string]: Plain };

export const plain = (json: Json): Plain => {
  switch (json._tag) {
    case "Null":
      return null;
    case "Array":
      return json._0.map(plain);
    case "Object":
      return Object.fromEntries(json._0.map(([name, value]) => [name, plain(value)]));
    case "Integer":
      return Number(json._0);
    default:
      return json._0;
  }
};

const telos = (value: Plain): Json => {
  if (value === null) return Json.Null;
  if (Array.isArray(value)) return Json.Array_(value.map(telos));
  if (typeof value === "object")
    return Json.Object_(Object.entries(value).map(([name, x]) => [name, telos(x)] as const));
  if (typeof value === "string") return Json.Text(value);
  if (typeof value === "boolean") return Json.Boolean(value);
  return Number.isInteger(value) ? Json.Integer(BigInt(value)) : Json.Real(value);
};

type Kept = Omit<Row, "generation" | "made" | "props" | "replaced"> & {
  generation: number;
  props: Plain;
  made?: Plain;
  replaced: { name: string; made?: Plain }[];
};

const made = (json: Option.Option<Json>): { made?: Plain } =>
  Option.isSome(json) ? { made: plain(json.value) } : {};
const remade = (kept: { made?: Plain }) =>
  kept.made === undefined ? Option.none() : Option.some(telos(kept.made));

const toKept = ({ made: answer, ...row }: Row): Kept => ({
  ...row,
  generation: Number(row.generation),
  props: plain(row.props),
  ...made(answer),
  replaced: row.replaced.map((old) => ({ name: old.name, ...made(old.made) })),
});

const toRow = (kept: Kept): Row => ({
  ...kept,
  generation: BigInt(kept.generation),
  props: telos(kept.props),
  made: remade(kept),
  replaced: kept.replaced.map((old) => ({ name: old.name, made: remade(old) })),
});

export const fileState = (path: string) => {
  const read = (): Kept[] => (existsSync(path) ? JSON.parse(readFileSync(path, "utf8")) : []);
  const write = (rows: Kept[]) => {
    writeFileSync(`${path}.new`, JSON.stringify(rows, null, 2));
    renameSync(`${path}.new`, path);
  };
  return Layer.succeed(State, {
    all: Effect.sync(() => read().map(toRow)),
    save: (row) =>
      Effect.sync(() => write([...read().filter((r) => r.id !== row.id), toKept(row)])),
    drop: (id) => Effect.sync(() => write(read().filter((r) => r.id !== id))),
  });
};
