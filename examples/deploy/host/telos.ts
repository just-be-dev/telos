// Compiles the stack with the `telos` command: the deploy for this process, and the functions that a
// worker runs for the cloud. Both come out of the same file, each with only what it uses.
import { execFileSync, spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { mkdirSync, readFileSync } from "node:fs";
import { fileURLToPath, pathToFileURL } from "node:url";
import { compiled, type CompiledModule } from "telos-js/compiled";
import type { Program } from "telos-js/wasm";

const telos = fileURLToPath(new URL("../../../blood/out/telos", import.meta.url));

export class Compiler {
  readonly #file: string;
  readonly #out: string;

  constructor(file: string, out: string) {
    this.#file = file;
    this.#out = out;
    mkdirSync(out, { recursive: true });
  }

  #compile(entries: ReadonlyArray<string>): string {
    const path = `${this.#out}/${entries.join("-")}.mjs`;
    const flags = entries.flatMap((e) => ["--entry", e]);
    const args = ["compile", "--js", ...flags, "--out", path, this.#file];
    const { status } = spawnSync(telos, args, { stdio: "inherit" });
    if (status !== 0) process.exit(status ?? 1);
    return path;
  }

  /** The program with `entries`, and the contract that the bindings compare with theirs. */
  async program(entries: ReadonlyArray<string>): Promise<Program> {
    const module: CompiledModule = await import(pathToFileURL(this.#compile(entries)).href);
    const program = compiled(module);
    const flags = entries.flatMap((e) => ["--entry", e]);
    const contract = JSON.parse(
      execFileSync(telos, ["inspect", ...flags, this.#file], { encoding: "utf8" }),
    );
    return Object.assign(program, { contract: () => contract });
  }

  /** What `entry` is as a script: its text, a hash of it and the effects that it requires. */
  async script(entry: string) {
    const path = this.#compile([entry]);
    const text = readFileSync(path, "utf8");
    const module: CompiledModule = await import(pathToFileURL(path).href);
    const { requirements } = compiled(module).signature(entry);
    return { text, hash: createHash("sha256").update(text).digest("hex"), requirements };
  }
}
