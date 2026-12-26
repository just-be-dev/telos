// A Worker in workerd, the runtime that Cloudflare runs, on this machine. alchemy brings the binary.

import { execFileSync, spawn, type ChildProcess } from "node:child_process";
import { once } from "node:events";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { createServer } from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";
import { fileURLToPath } from "node:url";

const require = createRequire(import.meta.url);
/** The binary for this platform. */
const { default: WORKERD }: { default: string } = require("workerd");

const freePort = async (): Promise<number> => {
  const server = createServer().listen(0, "127.0.0.1");
  await once(server, "listening");
  const address = server.address();
  server.close();
  return typeof address === "object" && address !== null ? address.port : 0;
};

export interface LocalWorker {
  fetch(path: string, init?: RequestInit): Promise<Response>;
  /** What it wrote to its log so far. */
  log(): string;
  stop(): Promise<void>;
}

/** Bundles `entry`, the text of a TypeScript module in the repository's root, and serves it. */
export const serveWorker = async (entry: string): Promise<LocalWorker> => {
  const folder = mkdtempSync(join(tmpdir(), "telos-workerd-"));
  const root = fileURLToPath(new URL("../..", import.meta.url));
  const source = join(root, `.worker-${process.pid}-${made++}.ts`);
  writeFileSync(source, entry);
  try {
    const flags = ["--target", "browser", "--format", "esm", "--external", "cloudflare:*"];
    execFileSync("bun", ["build", source, ...flags, "--outfile", join(folder, "worker.js")], {
      cwd: root,
      stdio: ["ignore", "ignore", "inherit"],
    });
  } finally {
    rmSync(source);
  }
  const port = await freePort();
  writeFileSync(
    join(folder, "config.capnp"),
    `using Workerd = import "/workerd/workerd.capnp";
const config :Workerd.Config = (
  services = [(name = "main", worker = .worker)],
  sockets = [(name = "http", address = "127.0.0.1:${port}", http = (), service = "main")]
);
const worker :Workerd.Worker = (
  modules = [(name = "worker", esModule = embed "worker.js")],
  compatibilityDate = "2026-10-04"
);
`,
  );
  let log = "";
  const child: ChildProcess = spawn(WORKERD, ["serve", "config.capnp"], {
    cwd: folder,
    stdio: ["ignore", "pipe", "pipe"],
  });
  child.stdout?.on("data", (text) => (log += String(text)));
  child.stderr?.on("data", (text) => (log += String(text)));
  const worker: LocalWorker = {
    fetch: (path, init) => fetch(`http://127.0.0.1:${port}${path}`, init),
    log: () => log,
    stop: async () => {
      if (child.exitCode === null && child.signalCode === null) {
        child.kill("SIGTERM");
        await once(child, "exit");
      }
      rmSync(folder, { recursive: true, force: true });
    },
  };
  for (let tries = 0; ; tries++) {
    try {
      await worker.fetch("/");
      return worker;
    } catch (error) {
      if (tries === 100 || child.exitCode !== null) {
        await worker.stop();
        throw new Error(`workerd doesn't answer: ${log}`, { cause: error });
      }
      await sleep(100);
    }
  }
};
let made = 0;
