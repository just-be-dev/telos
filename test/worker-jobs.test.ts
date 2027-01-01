// The jobs of an actor in a Durable Object (lib/worker/jobs.ts), in the runtime that Cloudflare has.

import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";
import { fileURLToPath } from "node:url";
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { buildWorker } from "telos-js/worker/build";
import type { Failed } from "telos-js/worker/actors";
import { serveWorker, type LocalWorker } from "./support/workerd.ts";

const SOURCE = `import actor {Actor, ActorContext, Actors, At, History, Interrupted, Letter, Work, append, cancel, notify, perform, receive, send, start}
import http
import http {Request, Response}
import std/protocol {Protocol}

// A request that can be sent again, one that can't and says so, and one that can't.
effect Model = Ask(question: String) -> String

effect Shell = Run(command: String) -> Result<String, Interrupted>

effect Till = Charge(n: Int) -> ()

type Job =
    | Chain(left: Int)
    | Hearing(source: String)
    | Impatient(source: String, seconds: Int)
    | Asking(question: String)
    | Paying(n: Int)
    | Dividing(n: Int)
    | Spinning(times: Int)

effect Boss =
    | Do(id: String, job: Job)
    | Done(what: String, left: Int)
    | Tell(id: String, source: String, text: String)
    | Drop(id: String)
    | Seen -> List<String>

let bosses = Actor<Boss>([]) fn(seen, message) {
    match message {
        Boss.Do(id, job) => (seen, start(id, job))
        Boss.Done(what, left) => {
            left > 0 ? start("chain", Chain(left))
            append(what)
            ([..seen, what], ())
        }
        Boss.Tell(id, source, text) => (seen, notify(id, source, text))
        Boss.Drop(id) => (seen, cancel(id))
        Boss.Seen => (seen, seen)
    }
}

effect Count =
    | Add
    | Sum -> Int

let counts = Actor<Count>(0) fn(sum, message) {
    match message {
        Count.Add => (sum + 1, ())
        Count.Sum => (sum, sum)
    }
}

fn do_job(job: Job, lost: Bool) -> Effect<Boss> requires { Model, Shell, Till, Wait, Actors, History } {
    match job {
        Chain(left) => {
            let answer = Model.Ask("chain {left}")
            let ran = match Shell.Run("command {left}") {
                Ok(text) => text
                Err(Interrupted) => "interrupted"
            }
            send("Count", "", Effect<Count>.Add)
            let _ = Model.Ask("after {left}")
            let length = History.Length
            Effect<Boss>.Done("{length} {answer} {ran}", left - 1)
        }
        Hearing(source) => {
            send("Count", source, Effect<Count>.Add)
            let first = Wait.Receive(source)
            let second = Wait.Receive(source)
            Effect<Boss>.Done("{first} {second} lost {lost}", 0)
        }
        Impatient(source, wait) => {
            let text = Effect.perform(Effect<Wait>.Choose([
                Effect<Wait>.Receive(source),
                Effect<Wait>.Map(Effect<Wait>.Sleep(seconds(wait)), fn(_) { "too late" }),
            ]))
            Effect<Boss>.Done(text, 0)
        }
        Asking(question) => {
            let answer = Model.Ask(question)
            Effect<Boss>.Done("{answer} lost {lost}", 0)
        }
        Paying(n) => {
            Till.Charge(n)
            Effect<Boss>.Done("paid", 0)
        }
        Dividing(n) => {
            let part = lost ? 0 ?? 1 / n
            Effect<Boss>.Done("part {part}", 0)
        }
        Spinning(times) => {
            mut left = times
            loop {
                left == 0 ? break
                left -= 1
            }
            Effect<Boss>.Done("dizzy", 0)
        }
    }
}

pub fn boss_object(letter: Letter) requires { ActorContext, History } {
    receive(Protocol<Boss>.request, letter) given bosses
}

pub fn boss_work(work: Work) requires { Model, Shell, Till, Wait, Actors, History } {
    perform(do_job, work)
}

pub fn count_object(letter: Letter) requires ActorContext {
    receive(Protocol<Count>.request, letter) given counts
}

pub fn fetch(request: Request) -> Response {
    let id = http.find(request.query, "id") ?? ""
    let what = request.body
    {
        match request.path {
            "/chain" => Boss.Do("chain", Chain(12))
            "/hearing" => Boss.Do(id, Hearing("post"))
            "/impatient" => Boss.Do(id, Impatient("post", 2))
            "/asking" => Boss.Do(id, Asking(what))
            "/paying" => Boss.Do(id, Paying(5))
            "/dividing" => Boss.Do(id, Dividing(0))
            "/spinning" => Boss.Do(id, Spinning(100000000000))
            "/tell" => Boss.Tell(id, "post", what)
            "/drop" => Boss.Drop(id)
            "/count" => {
                let sum = Count.Sum given At<Count>("Count", id)
                return http.text("{sum}")
            }
            _ => ()
        }
        http.text(String.join(Boss.Seen, "\\n"))
    } given At<Boss>("Boss", http.find(request.query, "boss") ?? "")
}
`;

const root = fileURLToPath(new URL("..", import.meta.url));

describe("the jobs of actors in workerd", () => {
  // Below the root, where a bundler finds "telos-js".
  const folder = mkdtempSync(join(root, ".worker-jobs-"));
  const file = join(folder, "app.telos");
  let served: LocalWorker;
  const ask = async (path: string, body?: string): Promise<string> => {
    const init = body === undefined ? {} : { method: "POST", body };
    return (await served.fetch(path, init)).text();
  };
  const failed = async (boss: string): Promise<ReadonlyArray<Failed>> =>
    JSON.parse(await ask(`/failed?boss=${boss}`));
  /** What was asked of the world, and how often. */
  const world = async (): Promise<Record<string, number>> => JSON.parse(await ask("/world"));

  /** `version`: another one is another program to a journal. */
  const entry = (version: string) => `import { worker } from "telos-js/worker";
import { DurableObject } from "cloudflare:workers";
import { ok } from "./src/values.ts";
import { actor, places } from "telos-js/worker/actors";
import * as app from ${JSON.stringify(`${file}.js`)};
export class World extends DurableObject {
  async hit(what: string) {
    const n = (this.ctx.storage.kv.get(what) ?? 0) + 1;
    this.ctx.storage.kv.put(what, n);
    await this.ctx.storage.sync();
    return n;
  }
  all() { return Object.fromEntries(this.ctx.storage.kv.list()); }
}
const sleep = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms));
const effects = (env: any) => {
  const hit = (what: string) => env.World.getByName("").hit(what);
  return {
    Model: {
      Ask: async (question: string, { signal }: any) => {
        signal.addEventListener("abort", () => void hit("stopped " + question));
        const n = await hit(question);
        if (question === "flaky" && n < 3) throw new Error("no luck");
        if (question === "hopeless") throw new Error("no luck");
        await sleep(question === "slow" ? 60000 : 20);
        return question;
      },
    },
    Shell: {
      Run: async (command: string) => {
        await hit(command);
        await sleep(20);
        return ok("ran");
      },
    },
    Till: { Charge: async () => { await hit("charge"); await sleep(1500); } },
  };
};
const again = { version: ${JSON.stringify(version)}, class: "observation" } as const;
export class Boss extends actor(app, "boss_object", effects, { work: "boss_work", bindings: { Model: again } }) {
  // For the test, which gets JSON.
  async fetch(request: Request) {
    const id = new URL(request.url).searchParams.get("retry");
    return Response.json(id === null ? this.failed() : this.retry(id));
  }
}
export class Count extends actor(app, "count_object") {}
const program = worker(app, places);
export default {
  async fetch(request: Request, env: any, context: any) {
    const { pathname, searchParams } = new URL(request.url);
    if (pathname === "/world") return Response.json(await env.World.getByName("").all());
    if (pathname === "/failed") return env.Boss.getByName(searchParams.get("boss")).fetch(request);
    return program.fetch(request, env, context);
  },
};`;

  beforeAll(async () => {
    writeFileSync(file, SOURCE);
    await buildWorker(file, {
      entries: ["fetch", "boss_object", "boss_work", "count_object"],
    });
    served = await serveWorker(entry("v1"), ["World", "Boss", "Count"]);
  }, 30_000);
  afterAll(async () => {
    await served?.stop();
    rmSync(folder, { recursive: true });
  });

  it("go on after a crash, and no command runs twice", async () => {
    await ask("/chain?boss=chain", "");
    for (const wait of [40, 170, 60, 230, 110, 90, 150]) {
      // oxlint-disable no-await-in-loop -- one crash after the other
      await sleep(wait);
      await served.restart();
      // The object is there again, so the job is too. One that's lost three times before it got going is given up.
      await ask("/?boss=chain");
      // oxlint-enable no-await-in-loop
    }
    const seen = async () => (await ask("/?boss=chain")).split("\n");
    await expect
      .poll(async () => [(await seen()).length, await failed("chain")], { timeout: 30_000 })
      .toEqual([12, []]);
    const did = await world();
    for (const [i, line] of (await seen()).entries()) {
      const times = did[`command ${12 - i}`] ?? 0;
      // The process may be lost just before a command goes out, and nobody can tell that from just after.
      if (line !== `${i} chain ${12 - i} interrupted`) {
        expect([line, times]).toEqual([`${i} chain ${12 - i} ran`, 1]);
      }
      expect(times).toBeLessThan(2);
    }
    // What a job sends is sent once too.
    expect(await ask("/count")).toBe("12");
    expect(await failed("chain")).toEqual([]);
  }, 60_000);

  it("wait for what their actor tells them, also across a restart", async () => {
    await ask("/hearing?boss=wait&id=a", "");
    // What it sends before that leaves at once.
    await expect.poll(() => ask("/count?id=post")).toBe("1");
    await ask("/tell?boss=wait&id=a", "one");
    await served.restart();
    await ask("/tell?boss=wait&id=nobody", "none");
    await ask("/tell?boss=wait&id=a", "two");
    await expect.poll(() => ask("/?boss=wait")).toBe("one two lost false");
  });

  it("wait for some time, also across a restart, and not for what came first", async () => {
    await ask("/impatient?boss=time&id=a", "");
    await ask("/impatient?boss=time&id=b", "");
    await ask("/tell?boss=time&id=b", "in time");
    await served.restart();
    expect(await ask("/?boss=time")).toBe("in time");
    await expect.poll(() => ask("/?boss=time"), { timeout: 5000 }).toBe("in time\ntoo late");
  }, 10_000);

  it("stop when they're cancelled, or started again", async () => {
    await ask("/asking?boss=stop&id=a", "slow");
    await expect.poll(async () => (await world())["slow"]).toBe(1);
    await ask("/asking?boss=stop&id=a", "quick");
    await expect.poll(() => ask("/?boss=stop")).toBe("quick lost false");
    await expect.poll(async () => (await world())["stopped slow"]).toBe(1);
    await ask("/asking?boss=stop&id=a", "slow");
    await expect.poll(async () => (await world())["slow"]).toBe(2);
    await ask("/drop?boss=stop&id=a", "");
    await expect.poll(async () => (await world())["stopped slow"]).toBe(2);
    expect(await ask("/?boss=stop")).toBe("quick lost false");
  });

  it("send a request again that failed, three times at most", async () => {
    await ask("/asking?boss=fail&id=a", "flaky");
    await ask("/asking?boss=fail&id=b", "hopeless");
    await expect.poll(() => ask("/?boss=fail"), { timeout: 20_000 }).toBe("flaky lost false");
    await expect
      .poll(() => failed("fail"), { timeout: 5000 })
      .toMatchObject([
        { job: "b", args: '{"Asking":"hopeless"}', reason: "Model.Ask was sent 3 times: no luck" },
      ]);
  }, 30_000);

  it("are put aside if they crash, and can be tried again", async () => {
    await ask("/dividing?boss=crash&id=a", "");
    await expect.poll(async () => (await failed("crash")).length).toBe(1);
    const [left] = await failed("crash");
    expect(left?.reason).toMatch(/zero/);
    expect(await ask(`/failed?boss=crash&retry=${left?.id}`)).toBe("true");
    await expect.poll(() => ask("/?boss=crash")).toBe("part 0");
    expect(await failed("crash")).toEqual([]);
  });

  it("are put aside if nobody can tell what they did", async () => {
    await ask("/paying?boss=pay&id=a", "");
    await expect.poll(async () => (await world())["charge"]).toBe(1);
    await served.restart();
    await expect
      .poll(() => failed("pay"))
      .toMatchObject([{ reason: "Till.Charge may have been done, and it can't say so" }]);
    expect((await world())["charge"]).toBe(1);
  });

  it("are put aside if they may be what ends their object", async () => {
    // So that the object is there, and the job is stored at once.
    await ask("/?boss=spin");
    void ask("/spinning?boss=spin&id=a", "").catch(() => undefined);
    await sleep(300);
    // A life only counts if it came as far as the job, and a slow machine may need more time for that than this gives it.
    const left = async (): Promise<ReadonlyArray<Failed>> => {
      await served.restart();
      void ask("/?boss=spin").catch(() => undefined);
      await sleep(300);
      // While the job runs, the object answers nobody.
      return Promise.race([failed("spin"), sleep(1000).then(() => [])]);
    };
    await expect
      .poll(left, { timeout: 30_000 })
      .toMatchObject([{ job: "a", reason: "its object was lost 3 times" }]);
  }, 40_000);

  it("begin anew with another program, and know that they do", async () => {
    await ask("/hearing?boss=deploy&id=a", "");
    await ask("/tell?boss=deploy&id=a", "one");
    await sleep(200);
    await served.restart(entry("v2"));
    await ask("/tell?boss=deploy&id=a", "two");
    await ask("/tell?boss=deploy&id=a", "three");
    await expect.poll(() => ask("/?boss=deploy")).toBe("two three lost true");
  });
});
