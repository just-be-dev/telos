// `node examples/conversation/demo.mjs`: a worker is killed during a tool call, and a plugin gets a new version
// between two messages. No network, and a script in place of a model.
import { execFileSync, spawnSync } from "node:child_process";
import { cpSync, mkdtempSync, readdirSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { TELOS } from "../../scripts/telos-command.ts";

const here = import.meta.dirname;
const folder = mkdtempSync(join(tmpdir(), "telos-conversation-"));
const compile = (version, ...sources) => {
  for (const source of sources) cpSync(source, join(folder, version), { recursive: true });
  const cwd = join(folder, version);
  execFileSync(TELOS, ["compile", "--js", "--out", "chat.mjs", "chat.telos"], { cwd });
};
const worker = (title, args, env = {}) => {
  console.log(`\n${title}`);
  const { status, signal } = spawnSync(
    process.execPath,
    [join(here, "worker.mjs"), folder, ...args],
    { stdio: "inherit", env: { ...process.env, ...env } },
  );
  if (signal !== null) console.log(`  ${signal}`);
  else if (status !== 0) process.exit(status);
};

try {
  compile("v1", join(here, "../../lib/agent"), here);
  compile("v2", join(here, "../../lib/agent"), here, join(here, "v2"));
  worker("Worker 1 is asked to build", ["v1", "--tell", "m1", "Build it"], { LOSE_AFTER: "make" });
  worker("Worker 2 goes on", ["v1"]);
  worker("Worker 3 has the new to-do list", ["v2", "--tell", "m2", "Ship it"]);
  worker("Worker 4, after a yes", ["v2", "--approve"]);
  console.log("\nWhat happened outside");
  console.log(readFileSync(join(folder, "world.txt"), "utf8").replaceAll(/^(?=.)/gm, "  "));
  console.log(`${readdirSync(join(folder, "conversation", "log")).length} steps in the log`);
} finally {
  rmSync(folder, { recursive: true });
}
