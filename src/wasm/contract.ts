/**
 * The host contract a loaded program describes (`Program#contract`, the `contract`
 * operation, `telos inspect --json`): format `telos.host-contract` version 1, documented in
 * docs/host-contract.md. The module builds the document; these schemas validate one
 * (`contract` and `decodeHostContract` in "telos-js/effect") and give its types.
 * Unknown fields are ignored, as the format's versioning asks of readers.
 *
 * "telos-js/wasm" re-exports only the types, so the Promise API does not load Schema.
 */

import * as Schema from "effect/Schema";

/** The errors that a type names, by their keys in `HostContract.errors`. */
export interface ContractErrors {
  readonly errors: ReadonlyArray<string>;
  /** Callers choose what else is in the set: it can have any error. */
  readonly open?: true | undefined;
}

/** A checked type. Declared unions are `named` by their key in `HostContract.types`. */
export type ContractType =
  | { readonly kind: "int" | "float" | "string" | "bool" | "unit" | "never" | "range" | "unknown" }
  | { readonly kind: "fixed_int" | "view"; readonly name: string }
  | { readonly kind: "tuple"; readonly items: ReadonlyArray<ContractType> }
  | { readonly kind: "list" | "option"; readonly item: ContractType }
  | ({ readonly kind: "result"; readonly ok: ContractType } & ContractErrors)
  | ({ readonly kind: "error" } & ContractErrors)
  | {
      readonly kind: "record";
      readonly fields: ReadonlyArray<{ readonly name: string; readonly type: ContractType }>;
      readonly rest: ContractType | null;
    }
  | { readonly kind: "named"; readonly ref: string; readonly args: ReadonlyArray<ContractType> }
  | { readonly kind: "var"; readonly name: string }
  | {
      readonly kind: "function";
      /** Those of a generic function type, `fn<A>(A) -> A`. */
      readonly type_params?: ReadonlyArray<string> | undefined;
      readonly params: ReadonlyArray<ContractType>;
      readonly result: ContractType;
      readonly requires: ReadonlyArray<string>;
    }
  | { readonly kind: "capability"; readonly effect: string }
  | {
      readonly kind: "internal";
      readonly of: "handler" | "configuration" | "state" | "request" | "row";
      readonly text: string;
    };

const Type: Schema.Codec<ContractType> = Schema.suspend(() => ContractType);
const Names = Schema.Array(Schema.String);
const Errors = { errors: Names, open: Schema.optional(Schema.Literal(true)) };

export const ContractType: Schema.Codec<ContractType> = Schema.Union([
  Schema.Struct({
    kind: Schema.Literals(["int", "float", "string", "bool", "unit", "never", "range", "unknown"]),
  }),
  Schema.Struct({ kind: Schema.Literals(["fixed_int", "view"]), name: Schema.String }),
  Schema.Struct({ kind: Schema.Literal("tuple"), items: Schema.Array(Type) }),
  Schema.Struct({ kind: Schema.Literals(["list", "option"]), item: Type }),
  Schema.Struct({ kind: Schema.Literal("result"), ok: Type, ...Errors }),
  Schema.Struct({ kind: Schema.Literal("error"), ...Errors }),
  Schema.Struct({
    kind: Schema.Literal("record"),
    fields: Schema.Array(Schema.Struct({ name: Schema.String, type: Type })),
    rest: Schema.NullOr(Type),
  }),
  Schema.Struct({ kind: Schema.Literal("named"), ref: Schema.String, args: Schema.Array(Type) }),
  Schema.Struct({ kind: Schema.Literal("var"), name: Schema.String }),
  Schema.Struct({
    kind: Schema.Literal("function"),
    type_params: Schema.optional(Names),
    params: Schema.Array(Type),
    result: Type,
    requires: Names,
  }),
  Schema.Struct({ kind: Schema.Literal("capability"), effect: Schema.String }),
  Schema.Struct({
    kind: Schema.Literal("internal"),
    of: Schema.Literals(["handler", "configuration", "state", "request", "row"]),
    text: Schema.String,
  }),
]);

/** A parameter or payload field. `written` is the annotation as written, if any. */
export const ContractField = Schema.Struct({
  name: Schema.NullOr(Schema.String),
  type: ContractType,
  written: Schema.NullOr(Schema.String),
});
export interface ContractField extends Schema.Schema.Type<typeof ContractField> {}

const Fields = Schema.Array(ContractField);

/** Where a declaration comes from. */
export const ContractOrigin = Schema.Struct({
  name: Schema.String,
  module: Schema.String,
  visibility: Schema.Literals(["public", "private", "opaque"]),
});
export interface ContractOrigin extends Schema.Schema.Type<typeof ContractOrigin> {}

/** An entry: a function of the entry module. */
export const ContractEntry = Schema.Struct({
  ...ContractOrigin.fields,
  type: Schema.String,
  type_params: Names,
  params: Fields,
  result: Schema.NullOr(ContractType),
  written_result: Schema.NullOr(Schema.String),
  requires: Names,
  row: Schema.Literals(["declared", "inferred"]),
  instances: Schema.Array(
    Schema.Struct({ effect: Schema.String, args: Schema.Array(ContractType) }),
  ),
  callback_params: Schema.Array(Schema.Int),
  start: Schema.Literals(["call", "start"]),
  unsupported: Names,
});
export interface ContractEntry extends Schema.Schema.Type<typeof ContractEntry> {}

/** An effect, included operations expanded. `declared: false` marks a built-in one. */
export const ContractEffect = Schema.Struct({
  ...ContractOrigin.fields,
  declared: Schema.optionalKey(Schema.Literal(false)),
  type_params: Schema.optionalKey(Names),
  keys: Schema.optionalKey(Schema.Int),
  includes: Schema.optionalKey(Names),
  operations: Schema.optionalKey(
    Schema.Array(
      Schema.Struct({
        name: Schema.String,
        params: Fields,
        answer: ContractType,
        written_answer: Schema.NullOr(Schema.String),
      }),
    ),
  ),
});
export interface ContractEffect extends Schema.Schema.Type<typeof ContractEffect> {}

/** A tagged union (`alternatives` is null for another module's opaque type) or an alias. */
export const ContractTypeDecl = Schema.Union([
  Schema.Struct({
    ...ContractOrigin.fields,
    kind: Schema.Literal("union"),
    type_params: Names,
    alternatives: Schema.NullOr(
      Schema.Array(Schema.Struct({ name: Schema.String, owner: Schema.String, fields: Fields })),
    ),
  }),
  Schema.Struct({
    ...ContractOrigin.fields,
    kind: Schema.Literal("alias"),
    type_params: Names,
    target: ContractType,
    /** The target as written; a document from before this field leaves it out. */
    written: Schema.optionalKey(Schema.NullOr(Schema.String)),
  }),
]);
export type ContractTypeDecl = Schema.Schema.Type<typeof ContractTypeDecl>;

/** A declared error. */
export const ContractErrorDecl = Schema.Struct({ ...ContractOrigin.fields, fields: Fields });
export interface ContractErrorDecl extends Schema.Schema.Type<typeof ContractErrorDecl> {}

/** The whole document. A newer `version` does not decode. */
export const HostContract = Schema.Struct({
  contract: Schema.Literal("telos.host-contract"),
  version: Schema.Literal(1),
  compatibility: Schema.Struct({ implementation: Schema.String, std: Schema.String }),
  module: Schema.String,
  modules: Schema.Array(
    Schema.Struct({ id: Schema.String, role: Schema.Literals(["entry", "import", "builtin"]) }),
  ),
  entries: Schema.Array(ContractEntry),
  effects: Schema.Record(Schema.String, ContractEffect),
  types: Schema.Record(Schema.String, ContractTypeDecl),
  errors: Schema.Record(Schema.String, ContractErrorDecl),
});
export interface HostContract extends Schema.Schema.Type<typeof HostContract> {}
