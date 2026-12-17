/**
 * The host contract a loaded program describes (`Program#contract`, the `contract`
 * operation, `telos inspect`): format `telos.host-contract` version 1, documented in
 * docs/host-contract.md. Types only; the module builds the document.
 */

/** A checked type. Declared unions are `named` by their key in `HostContract.types`. */
export type ContractType =
  | { readonly kind: "int" | "float" | "string" | "bool" | "unit" | "never" | "range" | "unknown" }
  | { readonly kind: "view"; readonly name: string }
  | { readonly kind: "tuple"; readonly items: ReadonlyArray<ContractType> }
  | { readonly kind: "list" | "option"; readonly item: ContractType }
  | { readonly kind: "result"; readonly ok: ContractType; readonly errors: ReadonlyArray<string> }
  | { readonly kind: "error"; readonly errors: ReadonlyArray<string> }
  | {
      readonly kind: "record";
      readonly fields: ReadonlyArray<{ readonly name: string; readonly type: ContractType }>;
      readonly rest: ContractType | null;
    }
  | { readonly kind: "named"; readonly ref: string; readonly args: ReadonlyArray<ContractType> }
  | { readonly kind: "var"; readonly name: string }
  | {
      readonly kind: "function";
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

/** A parameter or payload field. `written` is the annotation as written, if any. */
export interface ContractField {
  readonly name: string | null;
  readonly type: ContractType;
  readonly written: string | null;
}

/** Where a declaration comes from. */
export interface ContractOrigin {
  readonly name: string;
  readonly module: string;
  readonly visibility: "public" | "private" | "opaque";
}

/** An entry: a function of the entry module. */
export interface ContractEntry extends ContractOrigin {
  readonly type: string;
  readonly type_params: ReadonlyArray<string>;
  readonly params: ReadonlyArray<ContractField>;
  readonly result: ContractType | null;
  readonly written_result: string | null;
  readonly requires: ReadonlyArray<string>;
  readonly row: "declared" | "inferred";
  readonly instances: ReadonlyArray<{
    readonly effect: string;
    readonly args: ReadonlyArray<ContractType>;
  }>;
  readonly callback_params: ReadonlyArray<number>;
  readonly start: "call" | "start";
  readonly unsupported: ReadonlyArray<string>;
}

/** An effect, included operations expanded. */
export interface ContractEffect extends ContractOrigin {
  readonly declared?: false;
  readonly type_params?: ReadonlyArray<string>;
  readonly keys?: number;
  readonly includes?: ReadonlyArray<string>;
  readonly operations?: ReadonlyArray<{
    readonly name: string;
    readonly params: ReadonlyArray<ContractField>;
    readonly answer: ContractType;
    readonly written_answer: string | null;
  }>;
}

/** A tagged union (`alternatives` is null for another module's opaque type) or an alias. */
export type ContractTypeDecl = ContractOrigin &
  (
    | {
        readonly kind: "union";
        readonly type_params: ReadonlyArray<string>;
        readonly alternatives: ReadonlyArray<{
          readonly name: string;
          readonly owner: string;
          readonly fields: ReadonlyArray<ContractField>;
        }> | null;
      }
    | {
        readonly kind: "alias";
        readonly type_params: ReadonlyArray<string>;
        readonly target: ContractType;
      }
  );

/** A declared error. */
export interface ContractErrorDecl extends ContractOrigin {
  readonly fields: ReadonlyArray<ContractField>;
}

/** The whole document. */
export interface HostContract {
  readonly contract: "telos.host-contract";
  readonly version: 1;
  readonly compatibility: { readonly implementation: string; readonly std: string };
  readonly module: string;
  readonly modules: ReadonlyArray<{
    readonly id: string;
    readonly role: "entry" | "import" | "builtin";
  }>;
  readonly entries: ReadonlyArray<ContractEntry>;
  readonly effects: Readonly<Record<string, ContractEffect>>;
  readonly types: Readonly<Record<string, ContractTypeDecl>>;
  readonly errors: Readonly<Record<string, ContractErrorDecl>>;
}
