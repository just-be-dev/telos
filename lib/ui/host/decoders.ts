// Writes the JavaScript that turns the JSON of an island's props back into Telos values, from the checked types. A
// codec in the program would do it too, but each island would carry one, and this is a line or two.
import type { ContractType, HostContract } from "../../../src/wasm/contract.ts";

/** Functions for the module of an island, and an expression for the one that reads its `props`. */
export interface Decoder {
  readonly functions: string;
  readonly expression: string;
}

type Bindings = Readonly<Record<string, ContractType>>;

/**
 * A function from what `printProps` wrote for a value of `type`, read by `JSON.parse`, to the value. `m` is the compiled
 * module, whose classes the values have.
 */
export const decoderFor = (type: ContractType, types: HostContract["types"]): Decoder => {
  const names = new Map<string, string>();
  const functions: Array<string> = [];

  /** An expression for the value in `json`. */
  const read = (at: ContractType, json: string): string => {
    switch (at.kind) {
      case "int":
        return `BigInt(${json})`;
      case "float":
        return `Number(${json})`;
      case "string":
      case "bool":
        return json;
      case "unit":
        return "m.UNIT";
      case "list":
        return `${json}.map((x) => ${read(at.item, "x")})`;
      case "option":
        return `${json}.length ? new m.Variant("Option", "Some", [${read(at.item, `${json}[0]`)}]) : new m.Variant("Option", "None")`;
      case "tuple":
        return `new m.Tuple([${at.items.map((item, i) => read(item, `${json}[${i}]`)).join(", ")}])`;
      case "record":
        if (at.rest === null) {
          const fields = at.fields.map((f) => {
            const name = JSON.stringify(f.name);
            return `[${name}]: ${read(f.type, `${json}[${name}]`)}`;
          });
          return `new m.RecordValue({ ${fields.join(", ")} })`;
        }
        break;
      case "named":
        return `${named(at.ref, at.args)}(${json})`;
    }
    throw new Error(`An island can't take a ${at.kind} from its page`);
  };

  /** The function for the declared type `ref`, which may have itself in it. */
  const named = (ref: string, args: ReadonlyArray<ContractType>): string => {
    const key = JSON.stringify([ref, args]);
    const known = names.get(key);
    if (known !== undefined) return known;
    const name = `read${names.size}`;
    names.set(key, name);
    const declared = types[ref];
    if (declared === undefined) throw new Error(`An island can't take a ${ref} from its page`);
    const bound = Object.fromEntries(
      declared.type_params.flatMap((p, i) => (args[i] === undefined ? [] : [[p, args[i]]])),
    );
    let body: string;
    if (declared.kind === "alias") body = `return ${read(bind(declared.target, bound), "j")};`;
    else {
      const cases = (declared.alternatives ?? []).map((c) => {
        const fields = c.fields.map((f, i) =>
          read(bind(f.type, bound), c.fields.length === 1 ? "x" : `x[${i}]`),
        );
        const tag = JSON.stringify(c.name);
        return `case ${tag}: return new m.Variant(${JSON.stringify(c.owner)}, ${tag}, [${fields.join(", ")}]);`;
      });
      body = `const [[tag, x]] = Object.entries(j); switch (tag) { ${cases.join(" ")} }`;
    }
    functions.push(`const ${name} = (j) => { ${body} };\n`);
    return name;
  };

  const expression = `(j) => ${read(type, "j")}`;
  return { functions: functions.join(""), expression };
};

/** `type` with what its parameters stand for. */
const bind = (type: ContractType, bound: Bindings): ContractType => {
  switch (type.kind) {
    case "var":
      return bound[type.name] ?? type;
    case "list":
    case "option":
      return { ...type, item: bind(type.item, bound) };
    case "tuple":
      return { ...type, items: type.items.map((item) => bind(item, bound)) };
    case "record":
      return { ...type, fields: type.fields.map((f) => ({ ...f, type: bind(f.type, bound) })) };
    case "named":
      return { ...type, args: type.args.map((a) => bind(a, bound)) };
    default:
      return type;
  }
};
