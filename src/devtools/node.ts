// The devtools page for a host on Node or Bun ("telos-js/devtools/node"), on this computer only.
//
//   GET /             the page
//   GET /events       every run as it changes, as server-sent events
//   GET /runs/3.json  the recording of run 3, for `telos debug --replay`

import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { createServer, type IncomingMessage, type ServerResponse } from "node:http";
import { join } from "node:path";
import { Recorder, type TimelineRun } from "./recorder.ts";

export interface DevtoolsOptions {
  /** Default: `TELOS_DEVTOOLS_PORT`, or 4770, or the next one that is free. 0 takes any. */
  readonly port?: number;
  /** A folder for the recording of every run that ends. Default: `TELOS_DEVTOOLS_SAVE`, or none. */
  readonly save?: string;
}

export interface Devtools {
  readonly url: string;
  readonly recorder: Recorder;
  stop(): Promise<void>;
}

const DEFAULT_PORT = 4770;
/** How often a page hears of a run that changes all the time, in ms. */
const EVERY = 100;

const PAGE = `<!doctype html>
<html lang="en">
<meta charset="utf-8">
<meta name="viewport" content="width=device-width">
<title>Telos devtools</title>
<style>html, body { height: 100%; margin: 0; } #app { height: 100%; }</style>
<div id="app"></div>
<script type="module">
import { mount } from "/page.js";
const listeners = new Set();
mount(document.getElementById("app"), {
  runs: [],
  subscribe(listener) { listeners.add(listener); return () => listeners.delete(listener); },
  recording: async (id) => (await fetch("/runs/" + id + ".json")).json(),
});
new EventSource("/events").onmessage = (e) => { for (const l of listeners) l(JSON.parse(e.data)); };
</script>
</html>
`;

/** Watch every Telos program of this process, and serve the page. */
export async function devtools(options: DevtoolsOptions = {}): Promise<Devtools> {
  const recorder = new Recorder().start();
  const save = options.save ?? process.env["TELOS_DEVTOOLS_SAVE"];
  if (save !== undefined && save !== "") saveInto(save, recorder);
  const asked = options.port ?? Number(process.env["TELOS_DEVTOOLS_PORT"] ?? DEFAULT_PORT);
  const server = createServer((request, response) => answer(recorder, request, response));
  const port = await listen(server, asked, options.port === undefined);
  // The app ends when it would without this.
  server.unref();
  return {
    url: `http://localhost:${port}/`,
    recorder,
    stop: () => {
      recorder.stop();
      server.closeAllConnections();
      return new Promise((resolve) => server.close(() => resolve()));
    },
  };
}

function saveInto(folder: string, recorder: Recorder): void {
  mkdirSync(folder, { recursive: true });
  const saved = new Set<number>();
  recorder.subscribe(({ id, entry, status }) => {
    if (status === "running" || saved.has(id)) return;
    saved.add(id);
    saveRun(folder, entry, id, JSON.stringify(recorder.recording(id), null, 1));
  });
}

/** Save it under the first free number, from the run's own on: each process counts its runs from 1. */
function saveRun(folder: string, entry: string, from: number, text: string): void {
  for (let n = from; ; n += 1) {
    try {
      return writeFileSync(join(folder, `${entry}-${n}.telos-run.json`), text, { flag: "wx" });
    } catch (error) {
      if (!(error instanceof Error && "code" in error && error.code === "EEXIST")) throw error;
    }
  }
}

function listen(server: ReturnType<typeof createServer>, port: number, search: boolean) {
  return new Promise<number>((resolve, reject) => {
    let next = port;
    server.on("error", (error: NodeJS.ErrnoException) => {
      if (error.code !== "EADDRINUSE" || !search || next >= port + 20) return reject(error);
      next += 1;
      server.listen(next, "127.0.0.1");
    });
    server.on("listening", () => {
      const address = server.address();
      resolve(typeof address === "object" && address !== null ? address.port : next);
    });
    server.listen(next, "127.0.0.1");
  });
}

function answer(recorder: Recorder, request: IncomingMessage, response: ServerResponse): void {
  const send = (status: number, type: string, body: string): void => {
    response.writeHead(status, { "content-type": type, "cache-control": "no-store" });
    response.end(body);
  };
  // A site that points its own name at this computer could read the runs otherwise.
  const host = (request.headers.host ?? "").replace(/:\d+$/, "");
  if (host !== "localhost" && host !== "127.0.0.1")
    return send(403, "text/plain", "Only localhost");
  const path = new URL(request.url ?? "/", "http://localhost").pathname;
  if (path === "/") return send(200, "text/html; charset=utf-8", PAGE);
  if (path === "/page.js") {
    const page = readFileSync(new URL("./page.js", import.meta.url), "utf8");
    return send(200, "text/javascript; charset=utf-8", page);
  }
  if (path === "/events") return events(recorder, response);
  const recording = recorder.recording(Number(/^\/runs\/(\d+)\.json$/.exec(path)?.[1]));
  if (recording === undefined) return send(404, "text/plain", "Not found");
  send(200, "application/json", JSON.stringify(recording));
}

/** Tell a page of the runs there are, then of each that changes, not more than every so often. */
function events(recorder: Recorder, response: ServerResponse): void {
  response.writeHead(200, { "content-type": "text/event-stream", "cache-control": "no-store" });
  response.socket?.unref();
  const changed = new Set<TimelineRun>(recorder.runs);
  let timer: NodeJS.Timeout | undefined;
  const flush = (): void => {
    timer = undefined;
    for (const run of changed) response.write(`data: ${JSON.stringify(run)}\n\n`);
    changed.clear();
  };
  const stop = recorder.subscribe((run) => {
    changed.add(run);
    timer ??= setTimeout(flush, EVERY);
  });
  response.on("close", () => {
    stop();
    clearTimeout(timer);
  });
  response.flushHeaders();
  flush();
}
