// A Worker in workerd, the runtime that Cloudflare runs, on this machine. alchemy brings the binary.

import { execFileSync, spawn, type ChildProcess } from "node:child_process";
import { once } from "node:events";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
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
  /**
   * Ends it at once, as a crash would, and starts it again, or a Worker with another `entry`. What its objects stored is
   * still there.
   */
  restart(entry?: string): Promise<void>;
  stop(): Promise<void>;
}

/**
 * Bundles `entry`, the text of a TypeScript module in the repository's root, and serves it. `objects` are the classes of
 * Durable Objects that it exports, each bound under its name.
 */
export const serveWorker = async (
  entry: string,
  objects: ReadonlyArray<string> = [],
): Promise<LocalWorker> => {
  const folder = mkdtempSync(join(tmpdir(), "telos-workerd-"));
  const bundle = (text: string): void => {
    const root = fileURLToPath(new URL("../..", import.meta.url));
    const source = join(root, `.worker-${process.pid}-${made++}.ts`);
    writeFileSync(source, text);
    try {
      const flags = ["--target", "browser", "--format", "esm", "--external", "cloudflare:*"];
      execFileSync("bun", ["build", source, ...flags, "--outfile", join(folder, "worker.js")], {
        cwd: root,
        stdio: ["ignore", "ignore", "inherit"],
      });
    } finally {
      rmSync(source);
    }
  };
  bundle(entry);
  const port = await freePort();
  writeFileSync(
    join(folder, "config.capnp"),
    `using Workerd = import "/workerd/workerd.capnp";
const config :Workerd.Config = (
  services = [(name = "main", worker = .worker), (name = "disk", disk = (path = "disk", writable = true))],
  sockets = [(name = "http", address = "127.0.0.1:${port}", http = (), service = "main")]
);
const worker :Workerd.Worker = (
  modules = [(name = "worker", esModule = embed "worker.js")],
  compatibilityDate = "2026-10-04",
  bindings = [${objects.map((o) => `(name = "${o}", durableObjectNamespace = "${o}")`).join(", ")}],
  durableObjectNamespaces = [${objects.map((o) => `(className = "${o}", uniqueKey = "${o}", enableSql = true)`).join(", ")}],
  durableObjectStorage = (localDisk = "disk")
);
`,
  );
  mkdirSync(join(folder, "disk"));
  let log = "";
  let child: ChildProcess;
  const url = (path: string) => `http://127.0.0.1:${port}${path}`;
  const end = async (signal: NodeJS.Signals): Promise<void> => {
    if (child.exitCode !== null || child.signalCode !== null) return;
    child.kill(signal);
    await once(child, "exit");
  };
  const stop = async (): Promise<void> => {
    await end("SIGTERM");
    rmSync(folder, { recursive: true, force: true });
  };
  const start = async (): Promise<void> => {
    child = spawn(WORKERD, ["serve", "config.capnp"], {
      cwd: folder,
      stdio: ["ignore", "pipe", "pipe"],
    });
    child.stdout?.on("data", (text) => (log += String(text)));
    child.stderr?.on("data", (text) => (log += String(text)));
    for (let tries = 0; ; tries++) {
      try {
        await fetch(url("/"));
        return;
      } catch (error) {
        if (tries === 100 || child.exitCode !== null) {
          await stop();
          throw new Error(`workerd doesn't answer: ${log}`, { cause: error });
        }
        await sleep(100);
      }
    }
  };
  await start();
  return {
    fetch: (path, init) => fetch(url(path), init),
    log: () => log,
    restart: async (text) => {
      await end("SIGKILL");
      if (text !== undefined) bundle(text);
      await start();
    },
    stop,
  };
};
let made = 0;
