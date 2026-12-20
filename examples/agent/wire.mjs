// Convert between JavaScript and VM values at the host boundary. The tool
// protocol itself (including the format of variants) belongs to std/codec.
export const str = (v) => ({ t: "string", v });
export const variant = (named, tag, ...fields) => ({ t: "variant", named, tag, fields });
const list = (items) => ({ t: "list", items });
const json = (tag, ...fields) => variant("Json@std/json", tag, ...fields);

export function toJson(value) {
  if (value === null) return json("Null");
  if (typeof value === "string") return json("Text", str(value));
  if (typeof value === "boolean") return json("Boolean", { t: "bool", v: value });
  if (typeof value === "number") {
    if (!Number.isFinite(value)) throw Error("Expected finite number");
    if (!Number.isInteger(value)) return json("Real", { t: "float", v: String(value) });
    if (!Number.isSafeInteger(value)) throw Error("Expected safe integer");
    return json("Integer", { t: "int", v: String(value) });
  }
  if (Array.isArray(value)) return json("Array", list(value.map(toJson)));
  return json(
    "Object",
    list(Object.entries(value).map(([k, v]) => ({ t: "tuple", items: [str(k), toJson(v)] }))),
  );
}

export function decode(x) {
  switch (x.t) {
    case "string":
    case "bool":
      return x.v;
    case "unit":
      return null;
    case "int":
      if (!Number.isSafeInteger(Number(x.v))) throw Error("Expected safe integer");
      return Number(x.v);
    case "float":
      return Number(x.v);
    case "list":
    case "tuple":
      return x.items.map(decode);
    case "record":
      return Object.fromEntries(Object.entries(x.fields).map(([k, v]) => [k, decode(v)]));
    case "variant": {
      const fields = x.fields.map(decode);
      if (x.named !== "Json@std/json") return { tag: x.tag, fields };
      if (x.tag === "Null") return null;
      if (x.tag === "Object") return Object.fromEntries(fields[0]);
      return fields[0];
    }
    default:
      throw Error("Unknown value " + x.t);
  }
}

// Only external handlers need this adapter. The VM checks completed answers
// against the suspended operation, independently of the provider's JSON.
export function hostValue(type, value, types) {
  const kind = type.kind;
  switch (kind) {
    case "unit":
      if (value === null) return { t: "unit" };
      break;
    case "bool":
      if (typeof value === "boolean") return { t: "bool", v: value };
      break;
    case "string":
      if (typeof value === "string") return str(value);
      break;
    case "int":
      if (Number.isSafeInteger(value)) return { t: "int", v: String(value) };
      break;
    case "float":
      if (Number.isFinite(value)) return { t: "float", v: String(value) };
      break;
    case "list":
      if (Array.isArray(value)) return list(value.map((x) => hostValue(type.item, x, types)));
      break;
    case "named": {
      const alt = types[type.ref]?.alternatives?.find((a) => a.name === value?.tag);
      if (alt && Array.isArray(value.fields) && alt.fields.length === value.fields.length)
        return variant(
          alt.owner,
          alt.name,
          ...alt.fields.map((f, i) => hostValue(f.type, value.fields[i], types)),
        );
      break;
    }
  }
  throw TypeError("Expected " + kind + " from host handler");
}
