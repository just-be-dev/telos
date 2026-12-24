// "telos-js/journal": durable runs of programs compiled with `telos compile --js`, or loaded with
// `loadArtifact`. docs/compiled-js.md has the guide.

export { CODEC_VERSION, decodeDurable, digest, encodeDurable } from "./codec.ts";
export { JournalError, type JournalErrorKind } from "./error.ts";
export {
  decodeRecord,
  encodeRecord,
  FORMAT,
  type Binding,
  type Header,
  type JournalRecord,
  type OperationClass,
  type OperationId,
  type Outcome,
  type ProgramVersion,
} from "./record.ts";
export {
  durable,
  DurableRun,
  type Bindings,
  type DurableOptions,
  type DurableProgram,
  type PendingOperation,
  type StartRun,
  type Status,
} from "./run.ts";
export {
  MemoryStore,
  readJournalFile,
  StoreConflict,
  writeJournalFile,
  type Store,
} from "./store.ts";
