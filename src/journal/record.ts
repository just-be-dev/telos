// What a journal holds, one record after another: a header, what happened in the run, and how it
// ended. The bytes are those of blood/journal/record.blood, so a run can go on in the native
// journal and the other way round.

import { formatValue } from "../wasm/runtime.ts";
import type { Value } from "../values.ts";
import { digest, quoted, Reader, Writer } from "./codec.ts";
import { JournalError } from "./error.ts";

/** The journal format read and written here. */
export const FORMAT = "telos-journal/2";

/**
 * What to do about an operation that a lost worker left without an answer. An `observation` (a read,
 * a model's output) can be asked again. A `command` may have happened, so ask the provider about its
 * `id` first. A `wait` (an approval, a timer) goes on under the same `id`.
 */
export type OperationClass = "observation" | "command" | "wait";

/** How the host serves an effect. A journal goes on only with the bindings it began with. */
export interface Binding {
  /** Change it when what the host does for the effect changes. */
  readonly version: string;
  readonly class: OperationClass;
}

/** What a journal is tied to. */
export interface ProgramVersion {
  /** SHA-256 of the program: of its artifact, or of its source for one that `DurableProgram.load` loaded natively. */
  readonly source: string;
  readonly semantics: string;
  /** The build. */
  readonly implementation: string;
  readonly codec: number;
}

/** One operation: the run, the task that asks (`0.1` is the second one that task `0` forked) and its number there. */
export interface OperationId {
  readonly run: string;
  readonly task: string;
  readonly seq: number;
}

export interface Header {
  readonly format: string;
  readonly run: string;
  readonly program: ProgramVersion;
  readonly entry: string;
  readonly args: ReadonlyArray<unknown>;
  /** In order of the effects' names. */
  readonly bindings: ReadonlyArray<Binding & { readonly effect: string }>;
}

/** How a run ended. */
export type Outcome =
  /** The entry returned `value`, which is an `Err` if it failed with a declared error. */
  | { readonly outcome: "done"; readonly value: Value }
  | { readonly outcome: "cancelled" }
  /** A defect, or a host that broke the program's contract. */
  | {
      readonly outcome: "failed";
      readonly kind: string;
      readonly code: string;
      readonly message: string;
    };

export type JournalRecord =
  | ({ readonly record: "header" } & Header)
  /** Committed before the host sees the request. */
  | {
      readonly record: "request";
      readonly op: OperationId;
      readonly effect: string;
      readonly operation: string;
      /** The binding's version. */
      readonly binding: string;
      /** The digest of the effect, the operation and the arguments. */
      readonly input: string;
      readonly args: ReadonlyArray<unknown>;
    }
  | { readonly record: "dispatched"; readonly op: OperationId; readonly attempt: number }
  | { readonly record: "answered"; readonly op: OperationId; readonly value: Value }
  | { readonly record: "cancelled"; readonly op: OperationId }
  /** Its task was cancelled, or another alternative of its `Wait` won. */
  | { readonly record: "withdrawn"; readonly op: OperationId }
  | {
      readonly record: "together";
      readonly answers: ReadonlyArray<{ readonly op: OperationId; readonly value: unknown }>;
      readonly delivered: ReadonlyArray<OperationId>;
    }
  | ({ readonly record: "terminal" } & Outcome);

const RUN_ID = /^[A-Za-z0-9_.-]{1,128}$/;
const TASK = /^0(?:\.(?:0|[1-9][0-9]*))*$/;

/** Whether `text` can name a run: 1 to 128 letters, digits, `-`, `_` and `.`. */
export const isRunId = (text: string): boolean => RUN_ID.test(text);

export const showId = (op: OperationId): string => `${op.run}/${op.task}/${op.seq}`;

const showOutcome = (o: Outcome): string =>
  o.outcome === "done"
    ? `done ${formatValue(o.value)}`
    : o.outcome === "cancelled"
      ? "cancelled"
      : `failed (${o.kind} ${o.code}): ${o.message}`;

/** For a message about a record that isn't the expected one. */
export function describe(r: JournalRecord): string {
  switch (r.record) {
    case "header":
      return `header of run ${r.run}`;
    case "request":
      return `request ${showId(r.op)} ${r.effect}.${r.operation} (binding ${r.binding}, input ${r.input})`;
    case "dispatched":
      return `dispatch ${r.attempt} of ${showId(r.op)}`;
    case "answered":
      return `answer to ${showId(r.op)}: ${formatValue(r.value)}`;
    case "cancelled":
      return `cancellation of ${showId(r.op)}`;
    case "withdrawn":
      return `withdrawal of ${showId(r.op)}`;
    case "together":
      return `answers delivered together to ${r.answers.map((a) => showId(a.op)).join(", ")} (delivered: ${r.delivered.map(showId).join(", ")})`;
    case "terminal":
      return `terminal outcome ${showOutcome(r)}`;
  }
}

/** The digest that an answer to a request has to name. */
export const inputDigest = (
  effect: string,
  operation: string,
  args: ReadonlyArray<unknown>,
): Promise<string> => digest(new Writer().text(effect).text(operation).values(args).bytes());

// --- writing ---------------------------------------------------------------------------

const classes = { observation: "o", command: "c", wait: "w" } as const;

const putOp = (w: Writer, op: OperationId): Writer => w.text(op.run).text(op.task).natural(op.seq);

/** The record's bytes. Throws for a value that no journal can hold. */
export function encodeRecord(r: JournalRecord): Uint8Array {
  const w = new Writer();
  switch (r.record) {
    case "header": {
      const { source, semantics, implementation, codec } = r.program;
      w.raw("H").text(r.format).text(r.run).text(source).text(semantics).text(implementation);
      w.natural(codec).text(r.entry).values(r.args).natural(r.bindings.length);
      for (const b of r.bindings) w.text(b.effect).text(b.version).raw(classes[b.class]);
      break;
    }
    case "request":
      putOp(w.raw("R"), r.op).text(r.effect).text(r.operation).text(r.binding).text(r.input);
      w.values(r.args);
      break;
    case "dispatched":
      putOp(w.raw("X"), r.op).natural(r.attempt);
      break;
    case "answered":
      putOp(w.raw("A"), r.op).value(r.value);
      break;
    case "cancelled":
      putOp(w.raw("K"), r.op);
      break;
    case "withdrawn":
      putOp(w.raw("W"), r.op);
      break;
    case "together":
      w.raw("T").natural(r.answers.length);
      for (const a of r.answers) putOp(w, a.op).value(a.value);
      w.natural(r.delivered.length);
      for (const op of r.delivered) putOp(w, op);
      break;
    case "terminal":
      w.raw("Z");
      if (r.outcome === "done") w.raw("d").value(r.value);
      else if (r.outcome === "cancelled") w.raw("c");
      else w.raw("f").text(r.kind).text(r.code).text(r.message);
  }
  return w.bytes();
}

// --- reading ---------------------------------------------------------------------------

const bad = (what: string): JournalError => new JournalError("codec", `journal codec: ${what}`);

function readRun(r: Reader): string {
  const run = r.text();
  if (!isRunId(run)) throw bad(`bad run ID ${quoted(run)}`);
  return run;
}

function readOp(r: Reader): OperationId {
  const run = readRun(r);
  const task = r.text();
  if (!TASK.test(task) || task.split(".").some((n) => Number(n) > 0xffff_ffff)) {
    throw new JournalError(
      "codec",
      task.split(".")[0] === "0"
        ? `bad task path ${quoted(task)}`
        : `task path ${quoted(task)} does not start at the root 0`,
    );
  }
  return { run, task, seq: r.natural() };
}

function readDigest(r: Reader): string {
  const text = r.text();
  if (!/^[0-9a-f]{64}$/.test(text)) throw bad(`bad digest ${text}`);
  return text;
}

const readMany = <A>(r: Reader, read: () => A): ReadonlyArray<A> =>
  Array.from({ length: r.count() }, read);

function readBinding(r: Reader): Header["bindings"][number] {
  const effect = r.text();
  const version = r.text();
  const tag = r.tag();
  if (tag === "o") return { effect, version, class: "observation" };
  if (tag === "c") return { effect, version, class: "command" };
  if (tag === "w") return { effect, version, class: "wait" };
  throw bad("unknown operation class");
}

function readOutcome(r: Reader): Outcome {
  const tag = r.tag();
  if (tag === "d") return { outcome: "done", value: r.value() };
  if (tag === "c") return { outcome: "cancelled" };
  if (tag === "f") return { outcome: "failed", kind: r.text(), code: r.text(), message: r.text() };
  throw bad("unknown outcome");
}

function readRecord(r: Reader): JournalRecord {
  switch (r.tag()) {
    case "H":
      return {
        record: "header",
        format: r.text(),
        run: readRun(r),
        program: {
          source: readDigest(r),
          semantics: r.text(),
          implementation: r.text(),
          codec: r.natural(),
        },
        entry: r.text(),
        args: r.values(),
        bindings: readMany(r, () => readBinding(r)),
      };
    case "R":
      return {
        record: "request",
        op: readOp(r),
        effect: r.text(),
        operation: r.text(),
        binding: r.text(),
        input: readDigest(r),
        args: r.values(),
      };
    case "X":
      return { record: "dispatched", op: readOp(r), attempt: r.natural() };
    case "A":
      return { record: "answered", op: readOp(r), value: r.value() };
    case "K":
      return { record: "cancelled", op: readOp(r) };
    case "W":
      return { record: "withdrawn", op: readOp(r) };
    case "T":
      return {
        record: "together",
        answers: readMany(r, () => ({ op: readOp(r), value: r.value() })),
        delivered: readMany(r, () => readOp(r)),
      };
    case "Z":
      return { record: "terminal", ...readOutcome(r) };
    default:
      throw bad("unknown record kind");
  }
}

/** The record that `bytes` are. Any other bytes than `encodeRecord` writes are refused. */
export function decodeRecord(bytes: Uint8Array): JournalRecord {
  const r = new Reader(bytes);
  const record = readRecord(r);
  r.end();
  return record;
}
