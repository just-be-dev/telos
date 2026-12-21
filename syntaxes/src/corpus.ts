// Every piece of Telos in the repository: tracked .telos files and ```telos
// fences in Markdown. The corpus smoke test tokenizes all of it.
import { execFile } from "node:child_process";
import { readFile } from "node:fs/promises";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { promisify } from "node:util";
import * as Effect from "effect/Effect";
import * as Schema from "effect/Schema";

export const REPO_ROOT = fileURLToPath(new URL("../..", import.meta.url));

export class CorpusUnavailable extends Schema.TaggedError<CorpusUnavailable>()(
  "CorpusUnavailable",
  { message: Schema.String },
) {}

export interface Sample {
  /** `path` for a file, `path:line` for a fence (line of the opening fence, 1-based). */
  readonly label: string;
  readonly kind: "file" | "fence";
  readonly text: string;
}

const FENCE = /^ {0,3}(`{3,}|~{3,})[ \t]*([^\s`~]*)/;

/** The ```telos fences of a Markdown text, with the line of each opening fence. */
export const fences = (text: string): Array<{ line: number; text: string }> => {
  const lines = text.split("\n");
  const found: Array<{ line: number; text: string }> = [];
  for (let i = 0; i < lines.length; i++) {
    const open = FENCE.exec(lines[i] ?? "");
    if (open === null) continue;
    const marker = open[1] ?? "```";
    const body: Array<string> = [];
    let j = i + 1;
    // A closing fence is the same character, at least as long, with no info string.
    const close = new RegExp(`^ {0,3}${marker[0] === "~" ? "~" : "`"}{${marker.length},}[ \\t]*$`);
    while (j < lines.length && !close.test(lines[j] ?? "")) {
      body.push(lines[j] ?? "");
      j++;
    }
    if (open[2] === "telos") found.push({ line: i + 1, text: body.join("\n") });
    i = j;
  }
  return found;
};

const gitFiles = Effect.tryPromise({
  try: () =>
    promisify(execFile)("git", ["ls-files", "--", "*.telos", "*.md"], {
      cwd: REPO_ROOT,
      maxBuffer: 64 * 1024 * 1024,
    }),
  catch: (error) => new CorpusUnavailable({ message: `git ls-files: ${String(error)}` }),
});

/** Every tracked .telos file and ```telos fence, in path order. */
export const collect = Effect.fn("Corpus.collect")(function* () {
  const { stdout } = yield* gitFiles;
  const paths = stdout
    .split("\n")
    .filter((p) => p !== "")
    .sort();
  const samples: Array<Sample> = [];
  for (const path of paths) {
    const text = yield* Effect.tryPromise({
      try: () => readFile(join(REPO_ROOT, path), "utf8"),
      catch: (error) => new CorpusUnavailable({ message: `${path}: ${String(error)}` }),
    }).pipe(Effect.catchTag("CorpusUnavailable", () => Effect.succeed(undefined)));
    if (text === undefined) continue; // deleted in the worktree, still in the index
    if (path.endsWith(".telos")) {
      samples.push({ label: path, kind: "file", text });
    } else {
      for (const fence of fences(text)) {
        samples.push({ label: `${path}:${fence.line}`, kind: "fence", text: fence.text });
      }
    }
  }
  return samples;
});
