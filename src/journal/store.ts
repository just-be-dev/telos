// Where a journal is kept: records in a row, added only at the end.

import { digest } from "./codec.ts";
import { JournalError } from "./error.ts";

/**
 * A host brings its own, such as a table with the run and the index as its key. `append` returns
 * once the record is durable, and only if `index` is the number of records so far; otherwise it
 * throws a `StoreConflict` and adds nothing. That is what keeps two workers from both going on.
 * `records` gives every record that was added, whole and in order.
 */
export interface Store {
  records(): ReadonlyArray<Uint8Array> | Promise<ReadonlyArray<Uint8Array>>;
  append(index: number, record: Uint8Array): void | Promise<void>;
}

/** Another worker added a record first, so the one that gets this is out of the run. */
export class StoreConflict extends Error {
  /** `index`: where the record should have gone. `found`: how many the journal has, if known. */
  constructor(index: number, found: number = index + 1) {
    super(`conditional append at record ${index} refused: the journal has ${found} records`);
    this.name = "StoreConflict";
  }
}

/** A journal in memory, for tests. */
export class MemoryStore implements Store {
  readonly #records: Array<Uint8Array>;
  constructor(records: Iterable<Uint8Array> = []) {
    this.#records = [...records];
  }
  records(): ReadonlyArray<Uint8Array> {
    return [...this.#records];
  }
  append(index: number, record: Uint8Array): void {
    if (index !== this.#records.length) throw new StoreConflict(index, this.#records.length);
    this.#records.push(record.slice());
  }
}

// --- the telos command's files ----------------------------------------------------------

/** Magic, the record's length and its digest, all in ASCII, before each record. */
const HEAD = /^TJ1 ([0-9a-f]{1,16}) ([0-9a-f]{64})\n/;

/** The records in a journal file of the `telos` command (blood/journal/file.blood). */
export async function readJournalFile(file: Uint8Array): Promise<ReadonlyArray<Uint8Array>> {
  const records: Array<Uint8Array> = [];
  for (let at = 0; at < file.length;) {
    const head = HEAD.exec(String.fromCharCode(...file.subarray(at, at + 86)));
    const from = at + (head?.[0].length ?? 0);
    const end = from + Number.parseInt(head?.[1] ?? "0", 16);
    const record = file.slice(from, end);
    // oxlint-disable-next-line no-await-in-loop -- a frame starts where the one before it ends
    if (head === null || file[end] !== 0x0a || (await digest(record)) !== head[2]) {
      throw new JournalError(
        "store",
        `the journal file is damaged at byte ${at}, or its last append was cut off; the telos command repairs the latter when it opens it`,
      );
    }
    records.push(record);
    at = end + 1;
  }
  return records;
}

/** `record` as it stands in such a file. */
export async function frameRecord(record: Uint8Array): Promise<Uint8Array> {
  const head = new TextEncoder().encode(
    `TJ1 ${record.length.toString(16)} ${await digest(record)}\n`,
  );
  const out = new Uint8Array(head.length + record.length + 1);
  out.set(head);
  out.set(record, head.length);
  out[out.length - 1] = 0x0a;
  return out;
}

/** `records` as a journal file that the `telos` command reads. */
export async function writeJournalFile(records: ReadonlyArray<Uint8Array>): Promise<Uint8Array> {
  const frames = await Promise.all(records.map(frameRecord));
  const out = new Uint8Array(frames.reduce((n, f) => n + f.length, 0));
  let at = 0;
  for (const f of frames) {
    out.set(f, at);
    at += f.length;
  }
  return out;
}
