// The TypeScript reference interpreter ("telos-js/reference"): the
// Promise/synchronous embedding API of the original JavaScript interpreter. It is
// the oracle the conformance corpus (conformance/run.ts) and the differential
// tests check the Rust runtime against; hosts use "telos-js" (Rust in Wasm).
// Its Effect API is "telos-js/reference/effect", its checker
// "telos-js/reference/check".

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
