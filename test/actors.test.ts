// The actors of a program on a host that runs them (docs/actors.md): what `Room#wake` asks of it. A program that gives
// its actors itself is in blood/embed/actors_tests.blood, and Durable Objects are in lib/worker.

import { execFileSync } from "node:child_process";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { afterAll, describe, expect, it } from "vitest";
import { compiled } from "telos-js/compiled";
import {
  RecordValue,
  TelosWasm,
  UNIT,
  Variant,
  formatValue,
  none,
  some,
  type Program,
  type Value,
} from "telos-js/wasm";
import { readWasm } from "telos-js/wasm/node";

const SOURCE = `
machine Lamp {
    effect =
        | Press -> Bool

    state =
        | Off
        | On(times: Int)

    initial Off

    Off, Press => (On(1), true)
    On(n), Press => (n > 1 ? Off ?? On(n + 1), n < 2)
}

actor Room(name: String) {
    message =
        | Say(text: String)
        | History -> List<String>
        | Light -> Result<Bool, Abandoned>
        | Clear
        | Gone

    state: { lines: List<String> } = { lines: [] }
    given Lamp as lamp

    Say(text) => {
        state.lines = [..state.lines, "{name}: {text}"]
        self.After(60, Clear)
    }
    History => state.lines
    Light => lamp.Press
    Clear => {
        state.lines = []
    }
    Gone => self.Stop
}

actor Unused {
    message = | Go

    Go => ()
}

fn main() -> List<String> requires Room {
    Room("lobby").Say("hi")
    Room("lobby").History
}

fn talk(room: Room, others: List<Room>) -> List<String> requires Room {
    room.History
}

fn inside() {
    Unused.Go given Unused
}
`;

const folder = mkdtempSync(join(tmpdir(), "telos-actors-"));
afterAll(() => rmSync(folder, { recursive: true }));

const programs: Record<string, () => Promise<Program>> = {
  "compiled to JavaScript": async () => {
    const [source, out] = [join(folder, "app.telos"), join(folder, "app.mjs")];
    writeFileSync(source, SOURCE);
    const telos = fileURLToPath(new URL("../blood/out/telos", import.meta.url));
    execFileSync(telos, ["compile", "--js", "--out", out, source]);
    return compiled(await import(pathToFileURL(out).href));
  },
  "on the module": async () =>
    (await TelosWasm.instantiate(readWasm(process.env["TELOS_WASM"]))).load(SOURCE),
};

const room = (name: string) => new Variant("Room#ref", "Room#new", [name]);
const letter = (op: string, ...fields: Array<Value>) =>
  some(new Variant("Room#letter", `Room#l_${op}`, fields));

/** Runs one room on `letters`, from what `stored` says. What it asked of its host, but for `Next`. Inner names read `Room`. */
const run = async (
  program: Program,
  letters: ReadonlyArray<Value>,
  stored: { readonly state?: Value; readonly lamp?: Value } = {},
): Promise<Array<string>> => {
  const asked: Array<string> = [];
  const queue = [...letters];
  let stopped = false;
  const note =
    (op: string) =>
    (...args: Array<Value>) => {
      asked.push(`${op}(${args.map(formatValue).join(", ")})`);
      if (op === "Stop") stopped = true;
      return UNIT;
    };
  await program.run("Room#wake", [room("lobby")], {
    "Room#desk": {
      Next: () => (stopped ? none : (queue.shift() ?? none)),
      Load: (first: Value) => stored.state ?? first,
      Load_lamp: () => (stored.lamp === undefined ? none : some(stored.lamp)),
      Stopped: () => stopped,
      Save: note("Save"),
      Save_lamp: note("Save_lamp"),
      Answer_History: note("Answer_History"),
      Answer_Light: note("Answer_Light"),
      After: note("After"),
      Stop: note("Stop"),
    },
  });
  return asked;
};

describe.each(Object.entries(programs))("actors %s", (_, load) => {
  it("tell a host which of them it runs", async () => {
    const program = await load();
    expect(program.functions).toEqual(["inside", "main", "talk"]);
    expect(program.actors).toEqual({
      Room: { keyed: true, asks: ["History", "Light"], says: ["Light"] },
    });
  });

  it("are the host's when the program doesn't give them", async () => {
    const program = await load();
    const sent: Array<string> = [];
    const lines = await program.run("main", [], {
      Room: {
        Say: (to: Value, text: Value) => {
          sent.push(`${formatValue(to)} ${formatValue(text)}`);
          return UNIT;
        },
        History: (to: Value) => Object.freeze([formatValue(to)]),
      },
    });
    expect(sent).toEqual(['Room("lobby") "hi"']);
    expect(lines).toEqual(['Room("lobby")']);
  });

  it("are data that a host can give, like any other", async () => {
    const program = await load();
    const handlers = { Room: { History: (to: Value) => Object.freeze([formatValue(to)]) } };
    const others = Object.freeze([room("attic")]);
    expect(await program.run("talk", [room("lobby"), others], handlers)).toEqual(['Room("lobby")']);
    await expect(program.run("talk", ["lobby", others], handlers)).rejects.toThrow(
      /Expected Room for argument room of talk/,
    );
  });

  it("save their state after the messages that change it, and answer by number", async () => {
    const program = await load();
    expect(
      await run(program, [letter("Say", "hi"), letter("History", 1n), letter("Say", "again")]),
    ).toEqual([
      "After(60, Room)",
      'Save({ lines: ["lobby: hi"] })',
      'Answer_History(1, Ok(["lobby: hi"]))',
      "After(60, Room)",
      'Save({ lines: ["lobby: hi", "lobby: again"] })',
    ]);
  });

  it("start from what was saved, with the machine that they hold", async () => {
    const program = await load();
    const state = new RecordValue({ lines: Object.freeze(["before"]) });
    const lamp = new Variant("Room#state_lamp", "Room#lamp_On", [1n]);
    expect(
      await run(program, [letter("History", 1n), letter("Light", 2n)], { state, lamp }),
    ).toEqual([
      'Answer_History(1, Ok(["before"]))',
      "Save_lamp(Room(2))",
      "Answer_Light(2, Ok(true))",
    ]);
  });

  it("take nothing more once they stop", async () => {
    const program = await load();
    expect(await run(program, [letter("Gone"), letter("Say", "hi")])).toEqual(["Stop()"]);
  });
});
