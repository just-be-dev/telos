// JSON text for generated files (case.schema.json, captured cases), laid out the
// way the repository formatter (oxfmt, printWidth 100) lays out JSON, so that
// regenerating a file and formatting it are both no-ops on a committed file:
//
// - a non-empty object puts each key on its own line, indented by two spaces;
// - an array of scalars goes on one line when that line (with its indentation,
//   key and trailing comma) fits in 100 columns, otherwise one item per line;
// - an array holding an object or array puts one item per line;
// - empty objects and arrays print as `{}` and `[]`.

export const PRINT_WIDTH = 100;

type Json = null | boolean | number | string | ReadonlyArray<Json> | { readonly [k: string]: Json };

const isScalar = (v: Json): boolean => v === null || typeof v !== "object";

/** Columns a line takes: code points, as the formatter counts them. */
const width = (line: string): number => [...line].length;

function print(value: Json, indent: string, prefix: string, suffix: string): Array<string> {
  if (value === null || typeof value !== "object") {
    return [`${indent}${prefix}${JSON.stringify(value)}${suffix}`];
  }
  const inner = `${indent}  `;
  if (Array.isArray(value)) {
    const items: ReadonlyArray<Json> = value;
    if (items.length === 0) return [`${indent}${prefix}[]${suffix}`];
    if (items.every(isScalar)) {
      const line = `${indent}${prefix}[${items.map((v) => JSON.stringify(v)).join(", ")}]${suffix}`;
      if (width(line) <= PRINT_WIDTH) return [line];
    }
    return [
      `${indent}${prefix}[`,
      ...items.flatMap((v, i) => print(v, inner, "", i < items.length - 1 ? "," : "")),
      `${indent}]${suffix}`,
    ];
  }
  const entries = Object.entries(value);
  if (entries.length === 0) return [`${indent}${prefix}{}${suffix}`];
  return [
    `${indent}${prefix}{`,
    ...entries.flatMap(([k, v], i) =>
      print(v, inner, `${JSON.stringify(k)}: `, i < entries.length - 1 ? "," : ""),
    ),
    `${indent}}${suffix}`,
  ];
}

/** `value` as formatted JSON text with a final newline. `undefined` keys are dropped. */
export const formatJson = (value: unknown): string => {
  const json: Json = JSON.parse(JSON.stringify(value));
  return `${print(json, "", "", "").join("\n")}\n`;
};
