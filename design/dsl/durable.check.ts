// `bun design/dsl/durable.check.ts`: the checks of test/worker-actors.test.ts on `worker-actors`, for seats.telos.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { copyFileSync, mkdtempSync, rmSync } from "node:fs";
import { join } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";
import { serveWorker } from "../../test/support/workerd.ts";

// With the compiler of this checkout (`mise run build:telos`), since the released one lacks a fix that this needs (#253).
const here = import.meta.dirname;
const folder = mkdtempSync(join(here, ".check-"));
for (const name of ["actor", "machine", "rooms", "seats"]) copyFileSync(join(here, `${name}.telos`), join(folder, `${name}.telos`));
copyFileSync(join(here, "../../lib/worker/http.telos"), join(folder, "http.telos"));
const file = join(folder, "seats.telos");
execFileSync(join(here, "../../blood/out/telos"), ["compile", "--js", "--out", `${file}.js`, file]);
const served = await serveWorker(
  `import { worker } from "./lib/worker/host.ts";
import { actor, places } from "./design/dsl/durable.ts";
import * as app from ${JSON.stringify(`${file}.js`)};
export class Jobs extends actor(app, "jobs_object") {}
export class Seat extends actor(app, "seat_object") {}
export default worker(app, places);`,
  ["Jobs", "Seat"],
);
const ask = async (path: string, body?: string) =>
  (await served.fetch(path, body === undefined ? {} : { method: "POST", body })).text();
const is = async (path: string, body: string | undefined, want: string) =>
  assert.equal(await ask(path, body), want, path);
try {
  await is("/put", "one", "sent");
  await is("/take", undefined, "one");
  const early = ask("/take");
  await sleep(200);
  await ask("/put", "two");
  assert.equal(await early, "two");
  await ask("/put", "three");
  await served.restart();
  await is("/take", undefined, "three");
  console.log("ok   a queue answers when it can, and keeps its jobs across a kill");
  // Someone who waited when the object died no longer does, and the job isn't lost to them.
  const lost = ask("/take").catch(() => "gone");
  await sleep(200);
  await served.restart();
  await lost;
  await ask("/put", "four");
  await is("/take", undefined, "four");
  console.log("ok   a job isn't given to someone who left");
  await is("/hold?id=B", "ada", "held");
  await is("/hold?id=B", "bob", "taken by ada");
  await is("/holder?id=C", undefined, "nobody");
  console.log("ok   one for each name, with the machine that it holds");
  await is("/hold?id=D", "ada", "held");
  await served.restart();
  await is("/holder?id=D", undefined, "ada");
  for (let i = 0; i < 40 && (await ask("/holder?id=D")) !== "nobody"; i++) await sleep(100);
  await is("/holder?id=D", undefined, "nobody");
  await is("/held?id=D", undefined, "1");
  console.log("ok   a timer goes off across a restart");
  await is("/hold?id=E", "ada", "held");
  await is("/break?id=E", undefined, "Internal error");
  await is("/held?id=E", undefined, "1");
  console.log("ok   a crash changes nothing that was saved");
  await is("/hold?id=F", "ada", "held");
  await ask("/forget?id=F");
  await is("/held?id=F", undefined, "0");
  await is("/holder?id=F", undefined, "nobody");
  console.log("ok   it starts anew after it stops");
} finally {
  await served.stop();
  rmSync(folder, { recursive: true });
}
