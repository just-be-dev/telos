// Actors as Durable Objects (lib/worker/actors.ts), in the runtime that Cloudflare has.

import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";
import { fileURLToPath } from "node:url";
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { buildWorker } from "telos-js/worker/build";
import { serveWorker, type LocalWorker } from "./support/workerd.ts";

const SOURCE = `import http
import http {Request, Response}

actor Jobs {
    message =
        | Put(job: String)
        | Take -> Result<String, Abandoned>

    state: { jobs: List<String> } = { jobs: [] }
    mut waiting: List<Resolver<String>> = []

    Put(job) => match waiting {
        [reply, ..rest] => {
            let _ = reply(job)
            waiting = rest
        }
        [] => {
            state.jobs = [..state.jobs, job]
        }
    }
    Take, reply => match state.jobs {
        [job, ..rest] => {
            let _ = reply(job)
            state.jobs = rest
        }
        [] => {
            waiting = [..waiting, reply]
        }
    }
}

error Taken(by: String)

effect Holding =
    | Hold(who: String) -> Result<(), Taken>
    | Free -> ()
    | Holder -> String

machine Hold for Holding {
    state =
        | Open
        | Held(by: String)

    initial Open

    Open, Hold(who) => Held(who)
    Held(by), Hold(_) => Taken(by)
    _, Free => Open
    Open as s, Holder => (s, "nobody")
    Held(by) as s, Holder => (s, by)
}

actor Seat(row: Int, id: String) {
    message =
        | Hold(who: String) -> Result<(), Taken>
        | Holder -> String
        | Held -> Int
        | Lapse
        | Forget
        | Break -> Int

    state: Int = 0
    given Hold as seat

    Hold(who) => {
        seat.Hold(who)!
        state += 1
        self.After(1, Lapse)
    }
    Holder => seat.Holder
    Held => state
    Lapse => seat.Free
    Forget => self.Stop
    Break => {
        seat.Free
        state = 0
        1 / state
    }
}

fn fetch(request: Request) -> Response requires { Jobs, Seat } {
    let who = request.body
    let seat = Seat(12, http.find(request.query, "id") ?? "A")
    match request.path {
        "/put" => {
            Jobs.Put(who)
            http.text("sent")
        }
        "/take" => match Jobs.Take {
            Ok(job) => http.text(job)
            Err(Abandoned) => http.text("abandoned")
        }
        "/hold" => match seat.Hold(who) {
            Ok(()) => http.text("held")
            Err(Taken(by)) => http.text("taken by {by}")
        }
        "/holder" => http.text(seat.Holder)
        "/held" => {
            let times = seat.Held
            http.text("{times}")
        }
        "/forget" => {
            seat.Forget
            http.text("sent")
        }
        "/break" => {
            let half = seat.Break
            http.text("{half}")
        }
        _ => http.text("up")
    }
}
`;

const root = fileURLToPath(new URL("..", import.meta.url));

describe("actors in workerd", () => {
  // Below the root, where a bundler finds "telos-js".
  const folder = mkdtempSync(join(root, ".worker-actors-"));
  let served: LocalWorker;
  const ask = async (path: string, body?: string): Promise<string> => {
    const init = body === undefined ? {} : { method: "POST", body };
    return (await served.fetch(path, init)).text();
  };

  beforeAll(async () => {
    const file = join(folder, "app.telos");
    writeFileSync(file, SOURCE);
    await buildWorker(file, { entries: ["fetch"] });
    served = await serveWorker(
      `import { worker } from "telos-js/worker";
import { actor } from "telos-js/worker/actors";
import * as app from ${JSON.stringify(`${file}.js`)};
export class Jobs extends actor(app, "Jobs") {}
export class Seat extends actor(app, "Seat") {}
export default worker(app);`,
      ["Jobs", "Seat"],
    );
  }, 30_000);
  afterAll(async () => {
    await served?.stop();
    rmSync(folder, { recursive: true });
  });

  it("answer when they can, and keep what they haven't handed out", async () => {
    await ask("/put", "one");
    expect(await ask("/take")).toBe("one");
    const early = ask("/take");
    await sleep(200);
    await ask("/put", "two");
    expect(await early).toBe("two");
    await ask("/put", "three");
    await served.restart();
    expect(await ask("/take")).toBe("three");
  });

  it("are one for each name, with the machine that they hold", async () => {
    expect(await ask("/hold?id=B", "ada")).toBe("held");
    expect(await ask("/hold?id=B", "bob")).toBe("taken by ada");
    expect(await ask("/holder?id=C")).toBe("nobody");
  });

  it("send themselves a message later, across a restart", async () => {
    expect(await ask("/hold?id=D", "ada")).toBe("held");
    await served.restart();
    expect(await ask("/holder?id=D")).toBe("ada");
    await expect.poll(() => ask("/holder?id=D"), { timeout: 10_000 }).toBe("nobody");
    expect(await ask("/held?id=D")).toBe("1");
  }, 20_000);

  it("lose what a message did when it crashes, and nothing that was saved", async () => {
    expect(await ask("/hold?id=E", "ada")).toBe("held");
    expect(await ask("/break?id=E")).toBe("Internal error");
    expect(await ask("/held?id=E")).toBe("1");
    expect(served.log()).toMatch(/zero/);
  });

  it("start anew after they stop", async () => {
    expect(await ask("/hold?id=F", "ada")).toBe("held");
    await ask("/forget?id=F");
    expect(await ask("/held?id=F")).toBe("0");
    expect(await ask("/holder?id=F")).toBe("nobody");
  });
});

describe("the example with rooms", () => {
  let served: LocalWorker;
  beforeAll(async () => {
    await buildWorker(join(root, "examples/rooms/app.telos"));
    served = await serveWorker(
      `export * from "./examples/rooms/worker.ts";\nexport { default } from "./examples/rooms/worker.ts";`,
      ["Room"],
    );
  }, 30_000);
  afterAll(() => served?.stop());

  it("keeps a room for each path", async () => {
    const say = async (path: string, body: string) =>
      (await served.fetch(path, { method: "POST", body })).text();
    expect(await say("/lobby", "ada: hi")).toBe("ada: hi\n");
    expect(await say("/lobby", "bob: hello")).toBe("ada: hi\nbob: hello\n");
    expect(await (await served.fetch("/kitchen")).text()).toBe("\n");
    await served.restart();
    expect(await (await served.fetch("/lobby")).text()).toBe("ada: hi\nbob: hello\n");
  });
});
