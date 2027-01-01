// Actors as Durable Objects (lib/worker/actors.ts), in the runtime that Cloudflare has.

import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";
import { fileURLToPath } from "node:url";
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { buildWorker } from "telos-js/worker/build";
import type { Failed } from "telos-js/worker/actors";
import { serveWorker, type LocalWorker } from "./support/workerd.ts";

const SOURCE = `import actor {Actor, ActorContext, Actors, Answering, At, History, Letter, Reaching, Reply, after, answer, append, entries, receive, send, stop, Upgrading}
import http
import http {Request, Response}
import std/codec {Codec, DecodeError}
import std/json {Json}
import std/machine {or_stay}
import std/protocol {Protocol}

effect Jobs =
    | Put(job: String)
    | Take -> String
    | Drop

type Queue = { jobs: List<String>, waiting: List<Reply<String>> }

let job_queue = Answering<Jobs>({ jobs: [], waiting: [] }) fn(queue, message, reply) {
    match message {
        Jobs.Put(job) => (hand_out({ ..queue, jobs: [..queue.jobs, job] }), Some(()))
        Jobs.Take => (hand_out({ ..queue, waiting: [..queue.waiting, reply] }), None)
        Jobs.Drop => ({ ..queue, waiting: [] }, Some(()))
    }
}

fn hand_out(queue: Queue) -> Queue requires ActorContext {
    match (queue.jobs, queue.waiting) {
        ([job, ..left], [reply, ..rest]) => match answer(reply, job) {
            Delivered => hand_out({ jobs: left, waiting: rest })
            Cancelled => hand_out({ jobs: queue.jobs, waiting: rest })
        }
        _ => queue
    }
}

pub fn jobs_object(letter: Letter) requires ActorContext {
    receive(Protocol<Jobs>.request, letter) given job_queue
}

error Taken(by: String)

// The machine of a seat, which the actor keeps in its own state.
type Place = Open | Held(by: String)

effect Holding =
    | Hold(who: String) -> Result<(), Taken>
    | Free
    | Holder -> String

fn holding<A>(place: Place, request: Effect<Holding, A>) -> (Place, A) {
    match (place, request) {
        (Open, Holding.Hold(who)) => (Held(who), Ok(()))
        (Held(by), Holding.Hold(_)) => (place, Err(Taken(by)))
        (_, Holding.Free) => (Open, ())
        (Open, Holding.Holder) => (place, "nobody")
        (Held(by), Holding.Holder) => (place, by)
    }
}

effect Seat =
    | Hold(who: String) -> Result<(), Taken>
    | Holder -> String
    | Held -> Int
    | Lapse
    | Forget
    | Break -> Int
    | Trip

let seats = Actor<Seat>({ place: Open, times: 0 }) fn(seat, message) {
    match message {
        Seat.Hold(who) => or_stay(seat) {
            let (place, held) = holding(seat.place, Effect<Holding>.Hold(who))
            held!
            after(1, Effect<Seat>.Lapse)
            ({ place, times: seat.times + 1 }, ())
        }
        Seat.Holder => {
            let (_, who) = holding(seat.place, Effect<Holding>.Holder)
            (seat, who)
        }
        Seat.Held => (seat, seat.times)
        Seat.Lapse => {
            let (place, _) = holding(seat.place, Effect<Holding>.Free)
            ({ ..seat, place }, ())
        }
        Seat.Forget => (seat, stop())
        Seat.Break => ({ place: Open, times: 0 }, 1 / 0)
        Seat.Trip => {
            after(1, Effect<Seat>.Break)
            after(3, Effect<Seat>.Lapse)
            (seat, ())
        }
    }
}

pub fn seat_object(letter: Letter) requires ActorContext {
    receive(Protocol<Seat>.request, letter) given seats
}

effect Purse =
    | Add(n: Int)
    // Takes a coin, and has another purse do the same until nothing is left.
    | Pass(left: Int)
    | Tear(n: Int)
    | Coins -> Int
    | WhoAmI -> String

let purses = Actor<Purse>(0) fn(coins, message) {
    match message {
        Purse.Add(n) => (coins + n, ())
        Purse.Pass(left) => {
            let other = ActorContext.Name == "ada" ? "bob" ?? "ada"
            left > 1 ? send("Purse", other, Effect<Purse>.Pass(left - 1))
            (coins + 1, ())
        }
        Purse.Tear(n) => {
            send("Purse", "left", Effect<Purse>.Add(100))
            (coins + 1 / n, ())
        }
        Purse.Coins => (coins, coins)
        Purse.WhoAmI => (coins, ActorContext.Name)
    }
}

pub fn purse_object(letter: Letter) requires { ActorContext, Actors } {
    receive(Protocol<Purse>.request, letter) given purses
}

effect Note =
    | Line(by: String, text: String)
    | Lines -> List<{ by: String, text: String }>

let notes = Actor<Note>([]) fn(lines, message) {
    match message {
        Note.Line(by, text) => ([..lines, { by, text }], ())
        Note.Lines => (lines, lines)
    }
}

// The lines had no names at first.
fn upgrade(_: Int, state: Json) {
    let lines: List<String> = Codec.decode(state)!
    Ok(List.map(lines, fn(text) { { by: "somebody", text } }))
}

pub fn note_object(letter: Letter) requires ActorContext {
    receive(Protocol<Note>.request, letter) given { notes, Upgrading(1, upgrade) }
}

effect Diary =
    | Write(text: String)
    // Adds an entry, and then divides by n.
    | Smudge(n: Int) -> Int
    | Page(from: Int, to: Int) -> List<String>
    | Burn

let diaries = Actor<Diary>(()) fn(_, message) {
    match message {
        Diary.Write(text) => ((), append(text))
        Diary.Smudge(n) => {
            append("a smudge")
            ((), 1 / n)
        }
        Diary.Page(from, to) => ((), page(from, to))
        Diary.Burn => ((), stop())
    }
}

fn page(from: Int, to: Int) -> List<String> requires { ActorContext, History } {
    // It sees its own entries.
    append("read")
    match entries(from, to) {
        Ok(lines) => lines
        Err(DecodeError(reason)) => [reason]
    }
}

pub fn diary_object(letter: Letter) requires { ActorContext, History } {
    receive(Protocol<Diary>.request, letter) given diaries
}

fn diary(path: String, text: String) {
    {
        match path {
            "/write" => Diary.Write(text)
            "/smudge" => {
                let _ = Diary.Smudge(0)
            }
            "/burn" => Diary.Burn
            _ => ()
        }
        http.text(String.join([..Diary.Page(0, 2), "..", ..Diary.Page(2, 1000000000000000000000000)], " "))
    } given At<Diary>("Diary", "")
}

pub fn fetch(request: Request) {
    let id = http.find(request.query, "id") ?? "A"
    respond(request) given { At<Seat>("Seat", id), At<Jobs>("Jobs", "") }
}

fn respond(request: Request) -> Response {
    let who = request.body
    match request.path {
        "/put" => {
            Jobs.Put(who)
            http.text("sent")
        }
        "/take" => match http.text(Jobs.Take) given Reaching<Jobs>("Jobs", "") {
            Ok(answer) => answer
            Err(Abandoned) => http.text("abandoned")
        }
        "/drop" => {
            Jobs.Drop
            http.text("dropped")
        }
        "/pass" => {
            send("Purse", "ada", Effect<Purse>.Pass(4000))
            http.text("sent")
        }
        "/tear" => {
            send("Purse", who, Effect<Purse>.Tear(0))
            send("Purse", who, Effect<Purse>.Add(5))
            http.text("sent")
        }
        "/stuck" => {
            send("Stuck", "", Effect<Purse>.Add(5))
            http.text("sent")
        }
        "/unstuck" => {
            let coins = Purse.Coins given At<Purse>("Stuck", "")
            http.text("{coins}")
        }
        "/write" | "/smudge" | "/burn" => diary(request.path, who)
        // The actor has no such message.
        "/unknown" => {
            send("Purse", who, Effect<Seat>.Forget)
            http.text("sent")
        }
        "/coins" => {
            let coins = Purse.Coins given At<Purse>("Purse", who)
            http.text("{coins}")
        }
        "/name" => http.text(Purse.WhoAmI) given At<Purse>("Purse", who)
        "/lost" => match http.text(Jobs.Take) given Reaching<Jobs>("Job", "") {
            Ok(answer) => answer
            Err(Abandoned) => http.text("abandoned")
        }
        "/hold" => match Seat.Hold(who) {
            Ok(()) => http.text("held")
            Err(Taken(by)) => http.text("taken by {by}")
        }
        "/holder" => http.text(Seat.Holder)
        "/held" => {
            let times = Seat.Held
            http.text("{times}")
        }
        "/forget" => {
            Seat.Forget
            http.text("sent")
        }
        // A seat from before the actor counted.
        "/old" => {
            let times = Seat.Held
            let who = Seat.Holder
            http.text("{who} {times}")
        } given At<Seat>("Old", "")
        "/line" => {
            Note.Line("ada", who)
            http.text("sent")
        } given At<Note>("Note", "")
        "/lines" => {
            let lines = Note.Lines given At<Note>("Note", "")
            http.text(String.join(List.map(lines, fn(line) { "{line.by}: {line.text}" }), ", "))
        }
        "/trip" => {
            let _ = Seat.Hold("ada")
            Seat.Trip
            http.text("sent")
        } given At<Seat>("Tired", "")
        "/tired" => http.text(Seat.Holder) given At<Seat>("Tired", "")
        "/break" => {
            let half = Seat.Break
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
    await buildWorker(file, {
      entries: [
        "fetch",
        "jobs_object",
        "seat_object",
        "purse_object",
        "note_object",
        "diary_object",
      ],
    });
    served = await serveWorker(
      `import { worker } from "telos-js/worker";
import { actor, places } from "telos-js/worker/actors";
import * as app from ${JSON.stringify(`${file}.js`)};
export class Jobs extends actor(app, "jobs_object") {}
export class Seat extends actor(app, "seat_object") {}
export class Old extends actor(app, "seat_object") {
  constructor(ctx: ConstructorParameters<typeof Seat>[0], env: unknown) {
    super(ctx, env);
    if (ctx.storage.kv.get("state") === undefined) ctx.storage.kv.put("state", '{"place":{"Held":"ada"}}');
  }
}
export class Note extends actor(app, "note_object") {
  constructor(ctx: ConstructorParameters<typeof Seat>[0], env: unknown) {
    super(ctx, env);
    if (ctx.storage.kv.get("state") === undefined) ctx.storage.kv.put("state", '["hi"]');
  }
}
export class Diary extends actor(app, "diary_object") {}
export class Tired extends actor(app, "seat_object") {}
export class Purse extends actor(app, "purse_object") {
  // For the test, which gets JSON.
  async fetch(request: Request) {
    const id = new URL(request.url).searchParams.get("retry");
    return Response.json(id === null ? this.failed() : this.retry(id));
  }
}
// Its state is from another program, until the test mends it.
export class Stuck extends actor(app, "purse_object") {
  constructor(ctx: ConstructorParameters<typeof Purse>[0], env: unknown) {
    super(ctx, env);
    if (ctx.storage.kv.get("state") === undefined) ctx.storage.kv.put("state", '"rags"');
  }
  async fetch(request: Request) {
    if (request.url.endsWith("mend")) this.ctx.storage.kv.put("state", "1");
    return Response.json(this.failed());
  }
}
const program = worker(app, places);
export default {
  fetch: (request: Request, env: any, context: any) =>
    request.url.includes("/failed")
      ? env.Purse.getByName("torn").fetch(request)
      : request.url.includes("/held-up")
        ? env.Stuck.getByName("").fetch(request)
        : program.fetch(request, env, context),
};`,
      ["Jobs", "Seat", "Old", "Note", "Diary", "Tired", "Purse", "Stuck"],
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

  it("tell whoever they forget, and a caller of one that isn't there", async () => {
    const waits = ask("/take");
    await sleep(200);
    await ask("/drop");
    expect(await waits).toBe("abandoned");
    expect(await ask("/lost")).toBe("abandoned");
    // The log comes by another way than the answer, so it may be later.
    await expect.poll(served.log).toMatch(/nothing is bound as Job\n/);
  });

  it("don't give a job to someone who waited before a crash", async () => {
    const lost = ask("/take").catch(() => "gone");
    await sleep(200);
    await served.restart();
    expect(await lost).toBe("gone");
    await ask("/put", "four");
    expect(await ask("/take")).toBe("four");
  });

  it("are one for each name", async () => {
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

  it("go on with their other timers after one that always crashes", async () => {
    await ask("/trip");
    expect(await ask("/tired")).toBe("ada");
    await expect.poll(() => ask("/tired"), { timeout: 10_000 }).toBe("nobody");
    await expect.poll(served.log, { timeout: 20_000 }).toMatch(/seat_object gave up on Break/);
  }, 40_000);

  it("know their name", async () => {
    expect(await ask("/name", "ada")).toBe("ada");
  });

  it("do each message that was sent once, however often the runtime is killed", async () => {
    // In the meantime nobody hears what they asked, because the runtime is busy or gone.
    const poke = (path: string, body: string) => void ask(path, body).catch(() => undefined);
    // Only what was answered is sent for sure, and the first crash can come before that on a slow machine.
    expect(await ask("/pass", "")).toBe("sent");
    for (const wait of [150, 60, 90, 70, 120]) {
      // oxlint-disable no-await-in-loop -- one crash after the other
      await sleep(wait);
      await served.restart();
      // oxlint-enable no-await-in-loop
      poke("/coins", "ada");
      poke("/coins", "bob");
    }
    const coins = async () => [await ask("/coins", "ada"), await ask("/coins", "bob")];
    await expect.poll(coins, { timeout: 40_000 }).toEqual(["2000", "2000"]);
    await sleep(500);
    expect(await coins()).toEqual(["2000", "2000"]);
  }, 60_000);

  it("put a message aside that always crashes, and send nothing of it", async () => {
    const left = await ask("/coins", "left");
    await ask("/tear", "torn");
    await expect.poll(() => ask("/coins", "torn")).toBe("5");
    // How often it was tried is stored too.
    await served.restart();
    const failed = async (): Promise<ReadonlyArray<Failed>> => JSON.parse(await ask("/failed"));
    await expect.poll(async () => (await failed()).length, { timeout: 20_000 }).toBe(1);
    const [tear] = await failed();
    expect(tear).toMatchObject({ operation: "Tear", args: '{"n":0}' });
    expect(tear?.reason).toMatch(/zero/);
    expect(await ask("/coins", "torn")).toBe("5");
    expect(await ask("/coins", "left")).toBe(left);
    expect(await ask(`/failed?retry=${tear?.id}`)).toBe("true");
    expect(await failed()).toEqual([]);
  }, 40_000);

  it("put a message aside at once that they can't read", async () => {
    await ask("/unknown", "torn");
    await expect.poll(() => ask("/failed")).toMatch(/"operation":"Forget"/);
  });

  it("keep what is sent to them until they can read their state again", async () => {
    await ask("/stuck");
    await expect.poll(served.log).toMatch(/purse_object can't go on/);
    for (let start = 0; start < 4; start++) {
      // oxlint-disable no-await-in-loop -- one start after the other
      await served.restart();
      expect(await ask("/held-up")).toBe("[]");
      await sleep(200);
      // oxlint-enable no-await-in-loop
    }
    await ask("/held-up?mend");
    await served.restart();
    await expect.poll(() => ask("/unstuck")).toBe("6");
  }, 20_000);

  it("lose what a message did when it crashes, and nothing that was saved", async () => {
    expect(await ask("/hold?id=E", "ada")).toBe("held");
    expect(await ask("/break?id=E")).toBe("Internal error");
    expect(await ask("/held?id=E")).toBe("1");
    await expect.poll(served.log).toMatch(/zero/);
  });

  it("get the fields that their state didn't have when it was stored", async () => {
    expect(await ask("/old")).toBe("ada 0");
    await served.restart();
    expect(await ask("/old")).toBe("ada 0");
  });

  it("upgrade a state of an older shape once", async () => {
    expect(await ask("/lines")).toBe("somebody: hi");
    await ask("/line", "hello");
    await served.restart();
    expect(await ask("/lines")).toBe("somebody: hi, ada: hello");
  });

  it("keep a log beside their state", async () => {
    expect(await ask("/write", "one")).toBe("one read .. read");
    expect(await ask("/smudge")).toBe("Internal error");
    await served.restart();
    expect(await ask("/write", "two")).toBe("one read .. read two read read");
    expect(await ask("/burn")).toBe("read ..");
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
