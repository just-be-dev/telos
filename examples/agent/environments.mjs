import { readFileSync } from "node:fs";
import { mkdtemp, rm, readdir, readFile, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { execFile } from "node:child_process";
import { promisify } from "node:util";
import { UNIT, Variant } from "../../src/wasm/index.ts";
import { build } from "./host.mjs";

const exec = promisify(execFile);
const source = (file) => readFileSync(new URL(file + ".telos", import.meta.url), "utf8");
export const coding = () => build({ main: source("coding") });
export const research = () => build({ main: source("research") });
export const calendar = () => build({ main: source("calendar") });
export const team = () => build({ main: source("team"), research: source("research") });

// Only the host creates files in this private directory. Never accept a
// caller-supplied working directory or execute an arbitrary command string.
export async function withWorkspace(approve, body) {
  const root = await mkdtemp(join(tmpdir(), "telos-agent-"));
  function file(name) {
    if (!/^[a-zA-Z0-9_][a-zA-Z0-9_.-]{0,119}$/.test(name)) throw Error("Invalid basename");
    return join(root, name);
  }
  const Workspace = {
    Read: (name) => readFile(file(name), "utf8"),
    Write: async (name, text) => {
      await writeFile(file(name), text, { mode: 0o600 });
      return UNIT;
    },
    Search: async (query) => {
      const names = [];
      for (const name of (await readdir(root)).sort()) {
        if ((await Workspace.Read(name)).includes(query)) names.push(name);
      }
      return names;
    },
  };
  const Process = {
    async Run(command) {
      if (command !== "ls" && command !== "pwd") return "Command unavailable";
      const { stdout } = await exec("/bin/" + command, [], {
        cwd: root,
        env: { LC_ALL: "C" },
        timeout: 2000,
      });
      return stdout.trimEnd();
    },
  };
  try {
    return await body({ Workspace, Process, Approval: { Ask: approve } });
  } finally {
    await rm(root, { recursive: true, force: true });
  }
}

/**
 * Answers `Research`. A program that imports the module `research` knows its names as
 * `Research@research` and `Document@research`: say `module` then.
 */
export function library(documents, module = "") {
  const at = module === "" ? "" : `@${module}`;
  return {
    [`Research${at}`]: {
      Lookup: (query) =>
        Object.keys(documents)
          .filter((id) => documents[id].includes(query))
          .sort(),
      Fetch: (id) =>
        Object.hasOwn(documents, id)
          ? new Variant(`Document${at}`, "Found", [id, documents[id]])
          : new Variant(`Document${at}`, "Missing"),
    },
  };
}

export function agenda() {
  const events = [];
  return {
    Calendar: {
      Schedule(event) {
        const [date, title] = event.fields;
        if (
          !/^\d{4}-\d{2}-\d{2}$/.test(date) ||
          !title.trim() ||
          !Number.isFinite(Date.parse(date)) ||
          new Date(date).toISOString().slice(0, 10) !== date
        )
          throw Error("Invalid meeting");
        events.push(event);
        return event;
      },
      Events: (date) => events.filter((e) => e.fields[0] === date),
      Count: () => BigInt(events.length),
    },
  };
}
