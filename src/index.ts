// Public entry point: the Promise/synchronous embedding API, unchanged from
// the JavaScript interpreter. Effect users import "telos-js/effect" instead.

export { TelosError, type Loc, type TelosErrorKind } from "./errors.ts";
export { UNIT, Tuple, Variant, err, errorValue, formatValue, ok, type Value } from "./values.ts";
export {
  Program,
  load,
  type Cancelled,
  type Done,
  type HostFunctions,
  type HostRequest,
  type Signature,
  type StartOptions,
  type State,
  type Suspended,
} from "./program.ts";
