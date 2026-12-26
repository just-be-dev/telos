// What crosses the `Dom` effect of lib/ui/telos/ui.telos, as Schemas.
//
// Telos hands the host its own value classes (Variant, RecordValue, bigint, frozen
// arrays). `toPlain` (./nodes.ts) turns them into plain data and the Schemas below check that
// data before the renderer touches the document: a tree that does not decode is a
// typed failure, never a half-drawn page.
import { Effect, Schema } from "effect";
import { RecordValue, type Value } from "../../../src/wasm/index.ts";
import { toPlain, type Attr, type DomEvent, type HostElement, type HostNode } from "./nodes.ts";
import type { Listener, Prop } from "./nodes.ts";

export type { DomEvent, HostElement, HostNode } from "./nodes.ts";

const Attr: Schema.Codec<Attr> = Schema.Struct({ name: Schema.String, value: Schema.String });

const Prop: Schema.Codec<Prop> = Schema.TaggedUnion({
  Value: { value: Schema.String },
  Checked: { value: Schema.Boolean },
  Disabled: { value: Schema.Boolean },
});

const Listener: Schema.Codec<Listener> = Schema.Struct({
  event: Schema.String,
  handler: Schema.Int,
});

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

const decodeNodes = Schema.decodeUnknownEffect(Schema.Array(HostNodeSchema));
const decodeCommand = Schema.decodeUnknownEffect(Command);

const protocolError = (what: string) => (cause: unknown) =>
  new HostProtocolError({ message: `${what} from Telos did not decode: ${String(cause)}` });

export const decodeRender = (v: Value) =>
  decodeNodes(toPlain(v)).pipe(Effect.mapError(protocolError("Dom.Render")));

export const decodePerform = (v: Value) =>
  decodeCommand(toPlain(v)).pipe(Effect.mapError(protocolError("Dom.Perform")));

export const encodeEvent = (event: DomEvent): RecordValue =>
  new RecordValue({
    handler: BigInt(event.handler),
    value: event.value,
    key: event.key,
    checked: event.checked,
  });
