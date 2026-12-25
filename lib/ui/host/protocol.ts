// What crosses the `Dom` effect of lib/ui/telos/ui.telos, as Schemas.
//
// Telos hands the host its own value classes (Variant, RecordValue, bigint, frozen
// arrays). `toPlain` turns them into plain data and the Schemas below check that
// data before the renderer touches the document: a tree that does not decode is a
// typed failure, never a half-drawn page.
import { Effect, Schema } from "effect";
import { RecordValue, Variant, type Value } from "../../../src/wasm/index.ts";

export const Attr = Schema.Struct({ name: Schema.String, value: Schema.String });
export type Attr = typeof Attr.Type;

export const Prop = Schema.TaggedUnion({
  Value: { value: Schema.String },
  Checked: { value: Schema.Boolean },
  Disabled: { value: Schema.Boolean },
});
export type Prop = typeof Prop.Type;

export const Listener = Schema.Struct({ event: Schema.String, handler: Schema.Int });
export type Listener = typeof Listener.Type;

export interface HostElement {
  readonly tag: string;
  readonly key: string;
  readonly attrs: ReadonlyArray<Attr>;
  readonly props: ReadonlyArray<Prop>;
  readonly listeners: ReadonlyArray<Listener>;
  readonly children: ReadonlyArray<HostNode>;
}

export type HostNode =
  | { readonly _tag: "HostText"; readonly value: string }
  | { readonly _tag: "HostEl"; readonly value: HostElement };

const HostElementSchema: Schema.Codec<HostElement> = Schema.Struct({
  tag: Schema.String,
  key: Schema.String,
  attrs: Schema.Array(Attr),
  props: Schema.Array(Prop),
  listeners: Schema.Array(Listener),
  children: Schema.Array(Schema.suspend((): Schema.Codec<HostNode> => HostNodeSchema)),
});

export const HostNodeSchema: Schema.Codec<HostNode> = Schema.Union([
  Schema.TaggedStruct("HostText", { value: Schema.String }),
  Schema.TaggedStruct("HostEl", { value: HostElementSchema }),
]);

export const Command = Schema.TaggedUnion({
  Focus: { value: Schema.String },
});
export type Command = typeof Command.Type;

export class HostProtocolError extends Schema.TaggedError<
  HostProtocolError,
  { readonly brand: unique symbol }
>()("TelosUi.HostProtocolError", { message: Schema.String }) {}

/** The name a linked program gives a declaration (`HostEl@ui`) as its module wrote it. */
const sourceName = (name: string): string => {
  const at = name.indexOf("@");
  return at < 0 ? name : name.slice(0, at);
};

/**
 * Telos values as plain data: a constructor becomes `{ _tag, value }` (one field)
 * or `{ _tag }` (none), a record an object, an Int a number.
 */
export const toPlain = (v: Value): unknown => {
  if (typeof v === "bigint") return Number(v);
  if (Array.isArray(v)) return v.map((item: Value) => toPlain(item));
  if (v instanceof RecordValue) {
    const out: Record<string, unknown> = {};
    for (const [name, field] of Object.entries(v.fields)) out[name] = toPlain(field);
    return out;
  }
  if (v instanceof Variant) {
    const tag = sourceName(v.tag);
    const [first] = v.fields;
    if (v.fields.length === 0) return { _tag: tag };
    if (v.fields.length === 1 && first !== undefined) return { _tag: tag, value: toPlain(first) };
    return { _tag: tag, values: v.fields.map(toPlain) };
  }
  return v;
};

const decodeNodes = Schema.decodeUnknownEffect(Schema.Array(HostNodeSchema));
const decodeCommand = Schema.decodeUnknownEffect(Command);

const protocolError = (what: string) => (cause: unknown) =>
  new HostProtocolError({ message: `${what} from Telos did not decode: ${String(cause)}` });

export const decodeRender = (v: Value) =>
  decodeNodes(toPlain(v)).pipe(Effect.mapError(protocolError("Dom.Render")));

export const decodePerform = (v: Value) =>
  decodeCommand(toPlain(v)).pipe(Effect.mapError(protocolError("Dom.Perform")));

/** A DOM event as the host reports it to `Dom.Next`. */
export interface DomEvent {
  readonly handler: number;
  readonly value: string;
  readonly key: string;
  readonly checked: boolean;
}

export const encodeEvent = (event: DomEvent): RecordValue =>
  new RecordValue({
    handler: BigInt(event.handler),
    value: event.value,
    key: event.key,
    checked: event.checked,
  });
