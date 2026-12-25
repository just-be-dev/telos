// "telos-js/journal/node": a journal in a folder, for hosts with a file system.

import { access, link, mkdir, open, readdir, readFile, unlink } from "node:fs/promises";
import { dirname, join, resolve } from "node:path";
import { JournalError } from "./error.ts";
import { frameRecord, readJournalFile, StoreConflict, type Store } from "./store.ts";

const NAME = /^\d{8}\.record$/;
const nameOf = (index: number): string => `${String(index).padStart(8, "0")}.record`;
const codeOf = (error: unknown): unknown =>
  typeof error === "object" && error !== null && "code" in error ? error.code : undefined;

async function sync(path: string): Promise<void> {
  const file = await open(path, "r");
  try {
    await file.sync();
  } finally {
    await file.close();
  }
}

/**
 * One file for each record. A record is written and synced under a name of its own, and then linked
 * to its place, which the file system lets only one worker do. So it is there whole or not at all,
 * for processes on one machine, without a lock that a lost worker could leave behind. The files in
 * order are a journal file of the `telos` command: `cat DIR/*.record`.
 */
export class FolderStore implements Store {
  readonly #folder: string;

  constructor(folder: string) {
    this.#folder = resolve(folder);
  }

  async records(): Promise<ReadonlyArray<Uint8Array>> {
    let names: ReadonlyArray<string>;
    try {
      // A worker that was lost may not have come to this. What is read has to last.
      await sync(this.#folder);
      names = await this.#names();
    } catch (error) {
      if (codeOf(error) === "ENOENT") return [];
      throw error;
    }
    const files = await Promise.all(names.map((name) => readFile(join(this.#folder, name))));
    return Promise.all(
      files.map(async (file, i) => {
        const [record, ...more] = names[i] === nameOf(i) ? await readJournalFile(file) : [];
        if (record === undefined || more.length > 0) {
          throw new JournalError("store", `${this.#folder}: record ${i} is missing or damaged`);
        }
        return record;
      }),
    );
  }

  async #names(): Promise<ReadonlyArray<string>> {
    return (await readdir(this.#folder)).filter((name) => NAME.test(name)).toSorted();
  }

  async append(index: number, record: Uint8Array): Promise<void> {
    if (index === 0) {
      await mkdir(this.#folder, { recursive: true });
      await sync(dirname(this.#folder));
    }
    const mine = join(this.#folder, `.${crypto.randomUUID()}`);
    const file = await open(mine, "wx");
    try {
      await file.writeFile(await frameRecord(record));
      await file.sync();
    } finally {
      await file.close();
    }
    try {
      if (index > 0) await access(join(this.#folder, nameOf(index - 1)));
      await link(mine, join(this.#folder, nameOf(index)));
    } catch (error) {
      const code = codeOf(error);
      if (code !== "EEXIST" && code !== "ENOENT") throw error;
      throw new StoreConflict(index, (await this.#names()).length);
    } finally {
      await unlink(mine);
    }
    await sync(this.#folder);
  }
}
