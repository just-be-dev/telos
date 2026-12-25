// The whole host side of a Telos UI program: answer the `Dom` effect of
// lib/ui/telos/ui.telos with a `DomPort`. The browser's port draws with the Renderer
// (lib/ui/host/main.ts); the tests' port records trees and replays events.
//
// Everything else (views, state, handlers, messages) runs in Telos.
import { Effect } from "effect";
import * as Telos from "../../../src/wasm/effect.ts";
import { UNIT, type Program, type Value } from "../../../src/wasm/index.ts";
import {
  decodePerform,
  decodeRender,
  encodeEvent,
  type Command,
  type DomEvent,
  type HostNode,
  type HostProtocolError,
} from "./protocol.ts";

export interface DomPort<E = never> {
  readonly render: (nodes: ReadonlyArray<HostNode>) => Effect.Effect<void, E>;
  readonly next: Effect.Effect<DomEvent, E>;
  readonly perform: (command: Command) => Effect.Effect<void, E>;
}

/** The capability name a linked program gives `ui`'s `Dom` effect. */
export const DOM_EFFECT = "Dom@ui";

const arg = (args: ReadonlyArray<Value>): Value => args[0] ?? UNIT;

/**
 * Run the program's `entry` (a function that calls `ui.mount`) against `port`.
 * Never succeeds: the mount loop runs until the fiber is interrupted, or fails on
 * a runtime error, a tree that does not decode, or a failure of the port.
 */
export const mount = <E>(
  program: Program,
  entry: string,
  port: DomPort<E>,
): Effect.Effect<Value, Telos.TelosRuntimeError | Telos.TelosHostError | HostProtocolError | E> =>
  Telos.run(program, entry, [], {
    [DOM_EFFECT]: {
      Render: (...args) => Effect.as(Effect.flatMap(decodeRender(arg(args)), port.render), UNIT),
      Next: () => Effect.map(port.next, encodeEvent),
      Perform: (...args) => Effect.as(Effect.flatMap(decodePerform(arg(args)), port.perform), UNIT),
    },
  });
