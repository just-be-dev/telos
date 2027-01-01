// `std/time` through its Node host adapter (src/time.ts), and its conversions compared
// with `Temporal`, which supplies the zone rules on both sides: this tests the logic,
// not the data. The Temporal suites are skipped where it is missing (Node before 26).

import { afterEach, assert, beforeEach, describe, it, vi } from "@effect/vitest";
import { execFileSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { pathToFileURL } from "node:url";
import { afterAll } from "vitest";
import { TelosError, Tuple, UNIT, Variant, formatValue, type Value } from "telos-js";
import { compiled } from "telos-js/compiled";
import {
  digest,
  durable,
  DurableRun,
  MemoryStore,
  type Bindings,
  type DurableProgram,
} from "telos-js/journal";
import { instantValue, rulesValue, timeHost, zoneRules } from "telos-js/time";
import { TelosWasm, memoryModules, type Program } from "telos-js/wasm";
import { readWasm } from "telos-js/wasm/node";
import { TELOS } from "../scripts/telos-command.ts";

const SOURCE = `
import std/time
import std/time {Clock, Zones, Instant, Duration, Unique, Skipped, Repeated, InvalidDate, InvalidTime, InvalidDateText, InvalidInstantText, UnknownZone, BadZoneRules, OutsideRules}

pub fn now() -> Instant requires Clock { Clock.Now }
pub fn sleep(n: Int) -> () requires Clock { Clock.Sleep(Duration(n)) }
pub fn local_zone() -> String requires Zones { Zones.Local }
pub fn today() -> Result<String, UnknownZone | BadZoneRules | OutsideRules> requires { Clock, Zones } {
    let here = time.load_zone(Zones.Local)!
    time.format_date(time.date_of(time.to_local(Clock.Now, here)!))
}
pub fn load(id: String) -> Result<String, UnknownZone | BadZoneRules> requires Zones {
    time.zone_id(time.load_zone(id)!)
}

// Each reading (year, month, day, hour, minute, second), resolved: how many meanings,
// then the two instants.
pub fn resolve_all(id: String, readings: List<(Int, Int, Int, Int, Int, Int)>) -> Result<List<(Int, Int, Int)>, UnknownZone | BadZoneRules | OutsideRules | InvalidDate | InvalidTime> requires Zones {
    let zone = time.load_zone(id)!
    mut out = List.filled(List.length(readings), (0, 0, 0))
    mut i = 0
    for (year, month, day, hour, minute, second) in readings {
        let local = time.at_exactly(time.date(year, month, day)!, hour, minute, second, 0)!
        out[i] = match time.resolve(local, zone)! {
            Unique(Instant(a)) => (1, a, a)
            Skipped(Instant(a), Instant(b)) => (0, a, b)
            Repeated(Instant(a), Instant(b)) => (2, a, b)
        }
        i += 1
    }
    out
}

// What a clock in the zone shows at each instant.
pub fn local_all(id: String, instants: List<Int>) -> Result<List<(Int, Int, Int, Int, Int, Int)>, UnknownZone | BadZoneRules | OutsideRules> requires Zones {
    let zone = time.load_zone(id)!
    mut out = List.filled(List.length(instants), (0, 0, 0, 0, 0, 0))
    mut i = 0
    for n in instants {
        let local = time.to_local(Instant(n), zone)!
        let (year, month, day) = time.date_parts(time.date_of(local))
        let (hour, minute, second, _) = time.time_parts(local)
        out[i] = (year, month, day, hour, minute, second)
        i += 1
    }
    out
}

pub fn months(text: String, count: Int) -> Result<String, InvalidDateText | InvalidDate> {
    time.format_date(time.add_months_clamped(time.parse_date(text)!, count))
}
pub fn days(text: String, count: Int) -> Result<String, InvalidDateText | InvalidDate> {
    time.format_date(time.add_days(time.parse_date(text)!, count))
}
pub fn instant(text: String) -> Result<(Int, String), InvalidInstantText | InvalidDate | InvalidTime> {
    let Instant(n) = time.parse_instant(text)!
    (n, time.format_instant(Instant(n)))
}
`;

const loaded: Promise<Program> = TelosWasm.instantiate(readWasm(process.env["TELOS_WASM"])).then(
  (telos) => telos.loadModulesSync("main", memoryModules({ main: SOURCE })),
);

/** The value of `Ok(value)`; fails the test for anything else. */
const unwrap = (result: Value): Value => {
  if (!(result instanceof Variant) || result.tag !== "Ok") {
    throw new Error(`expected Ok, got ${formatValue(result)}`);
  }
  return result.fields[0] ?? null;
};

/** A list of tuples of Ints as plain arrays. */
const rows = (list: Value): ReadonlyArray<ReadonlyArray<bigint>> => {
  if (!Array.isArray(list)) throw new Error(`expected a list, got ${formatValue(list)}`);
  return list.map((row: unknown) => {
    if (!(row instanceof Tuple)) throw new Error("expected a tuple");
    return row.items.map((n) => {
      if (typeof n !== "bigint") throw new Error("expected an Int");
      return n;
    });
  });
};

const HAS_TEMPORAL = typeof Temporal !== "undefined";

describe("Clock", () => {
  beforeEach(() => {
    vi.useFakeTimers();
  });
  afterEach(() => {
    vi.useRealTimers();
  });

  it("Now is the machine's clock as an Instant", async () => {
    vi.setSystemTime(new Date("2026-03-08T14:00:00.123Z"));
    const program = await loaded;
    const now = await program.run("now", [], { ...timeHost() });
    assert.strictEqual(formatValue(now), "Instant(1772978400123000000)");
  });

  const slept = async (nanos: bigint): Promise<number> => {
    const program = await loaded;
    const start = Date.now();
    let took = -1;
    const run = program.run("sleep", [nanos], { ...timeHost() }).then(() => {
      took = Date.now() - start;
    });
    await vi.runAllTimersAsync();
    await run;
    return took;
  };

  it("Sleep waits at least the duration, and not at all for a negative one", async () => {
    assert.strictEqual(await slept(5_000_000_000n), 5000);
    assert.strictEqual(await slept(1n), 1);
    assert.strictEqual(await slept(0n), 0);
    assert.strictEqual(await slept(-5_000_000_000n), 0);
  });

  it("Sleep takes longer than setTimeout can", async () => {
    const days60 = 60 * 86_400_000;
    assert.strictEqual(await slept(BigInt(days60) * 1_000_000n), days60);
  });
});

describe("Zones without Temporal's data", () => {
  it("a table of the host's own answers Rules", async () => {
    const program = await loaded;
    const { "Clock@std/time": Clock, "Zones@std/time": Zones } = timeHost();
    const rules = rulesValue({
      version: "mine",
      first: 0n,
      transitions: [{ at: 0n, offset: 3600n }],
      until: 1000n,
    });
    const answer = await program.run("local_all", ["Mine", [-1n, 0n]], {
      "Clock@std/time": Clock,
      "Zones@std/time": { ...Zones, Rules: () => rules },
    });
    assert.deepStrictEqual(rows(unwrap(answer)), [
      [1969n, 12n, 31n, 23n, 59n, 59n],
      [1970n, 1n, 1n, 1n, 0n, 0n],
    ]);
  });

  it("Local is the machine's zone", async () => {
    const program = await loaded;
    assert.strictEqual(
      await program.run("local_zone", [], { ...timeHost() }),
      new Intl.DateTimeFormat().resolvedOptions().timeZone,
    );
  });

  it("an invalid Date is refused", () => {
    assert.throws(() => instantValue(new Date("nonsense")), TelosError, "invalid Date");
  });

  it.skipIf(HAS_TEMPORAL)("Rules says what it needs where Temporal is missing", () => {
    assert.throws(() => zoneRules("Europe/Paris"), TelosError, "needs Temporal");
  });
});

/** Small deterministic generator (mulberry32), so a failure repeats. */
const random = (seed: number) => (): number => {
  seed = (seed + 0x6d2b79f5) | 0;
  let t = Math.imul(seed ^ (seed >>> 15), 1 | seed);
  t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
  return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
};

describe.skipIf(!HAS_TEMPORAL)("Zones from Temporal", () => {
  it("reads a zone's rules", () => {
    const rules = zoneRules("America/New_York", { version: "v", until: new Date("2027-01-01Z") });
    assert.strictEqual(rules?.version, "v");
    assert.strictEqual(rules?.first, -17762n);
    assert.strictEqual(rules?.until, 1798761600n);
    assert.deepStrictEqual(rules?.transitions.slice(-2), [
      { at: 1772953200n, offset: -14400n },
      { at: 1793512800n, offset: -18000n },
    ]);
    assert.deepStrictEqual(zoneRules("UTC")?.transitions, []);
    assert.strictEqual(zoneRules("UTC")?.version, process.versions["tz"]);
  });

  it("only names are zones", async () => {
    for (const id of ["", "Mars/Base", "+05:00", "-0500", "2026-01-01T00:00Z", "T10Z"]) {
      assert.isNull(zoneRules(id), id);
    }
    const program = await loaded;
    const answer = await program.run("load", ["Mars/Base"], { ...timeHost() });
    assert.strictEqual(formatValue(answer), 'Err(UnknownZone("Mars/Base"))');
  });

  it("today, end to end", async () => {
    const program = await loaded;
    const { "Clock@std/time": Clock, "Zones@std/time": Zones } = timeHost();
    const at = (iso: string) => ({
      "Clock@std/time": { ...Clock, Now: () => instantValue(new Date(iso)) },
      "Zones@std/time": { ...Zones, Local: () => "America/New_York" },
    });
    const before = await program.run("today", [], at("2026-03-08T04:59:59Z"));
    const after = await program.run("today", [], at("2026-03-08T05:00:00Z"));
    assert.strictEqual(unwrap(before), "2026-03-07");
    assert.strictEqual(unwrap(after), "2026-03-08");
  });

  // Whole-hour and half-hour changes, a skipped day (Apia, Kwajalein), changes a
  // few weeks apart (Cairo, Casablanca), odd offsets before standard time.
  const ZONES = [
    "America/New_York",
    "America/Havana",
    "Europe/Paris",
    "Europe/Dublin",
    "Australia/Lord_Howe",
    "Pacific/Apia",
    "Pacific/Kwajalein",
    "Asia/Kathmandu",
    "Africa/Cairo",
    "Africa/Casablanca",
    "America/Argentina/San_Luis",
    "Antarctica/Troll",
    "UTC",
  ];

  it.each(ZONES)("%s agrees with Temporal", async (id) => {
    const program = await loaded;
    const rules = zoneRules(id);
    if (rules === null) throw new Error(`no zone ${id}`);
    const next = random(1);

    // Instants around every transition, and spread over 1850 to 2099.
    const seconds: Array<number> = [];
    for (const { at } of rules.transitions) {
      for (const d of [-86400, -5400, -3600, -1, 0, 1, 1800, 3600, 5400, 86400]) {
        seconds.push(Number(at) + d);
      }
    }
    for (let i = 0; i < 300; i++) seconds.push(Math.floor(-3786912000 + next() * 7889000000));

    const shown = rows(
      unwrap(
        await program.run("local_all", [id, seconds.map((s) => BigInt(s) * 1_000_000_000n)], {
          ...timeHost(),
        }),
      ),
    );
    const readings = seconds.map((s) => {
      const t = Temporal.Instant.fromEpochMilliseconds(s * 1000).toZonedDateTimeISO(id);
      return [t.year, t.month, t.day, t.hour, t.minute, t.second].map(BigInt);
    });
    assert.deepStrictEqual(shown, readings);

    // Those readings, and each an hour on: inside gaps and overlaps too.
    const locals = seconds.flatMap((s) => {
      const t = Temporal.Instant.fromEpochMilliseconds(s * 1000)
        .toZonedDateTimeISO(id)
        .toPlainDateTime();
      return [t, t.add({ hours: 1 }), t.subtract({ minutes: 20 })];
    });
    const resolved = rows(
      unwrap(
        await program.run(
          "resolve_all",
          [
            id,
            locals.map(
              (t) => new Tuple([t.year, t.month, t.day, t.hour, t.minute, t.second].map(BigInt)),
            ),
          ],
          { ...timeHost() },
        ),
      ),
    );
    const expected = locals.map((t) => {
      const earlier = t.toZonedDateTime(id, { disambiguation: "earlier" });
      const later = t.toZonedDateTime(id, { disambiguation: "later" });
      const same = earlier.epochNanoseconds === later.epochNanoseconds;
      const exists = earlier.toPlainDateTime().equals(t);
      return [same ? 1n : exists ? 2n : 0n, earlier.epochNanoseconds, later.epochNanoseconds];
    });
    const wrong = resolved.flatMap((r, i) =>
      String(r) === String(expected[i]) ? [] : [`${locals[i]}: ${r} not ${expected[i]}`],
    );
    assert.deepStrictEqual(wrong, []);
  });
});

describe.skipIf(!HAS_TEMPORAL)("dates and text against Temporal", () => {
  it("day and month arithmetic", async () => {
    const program = await loaded;
    const next = random(2);
    for (let i = 0; i < 400; i++) {
      const start = Temporal.PlainDate.from("0001-01-01").add({
        days: Math.floor(next() * 4_000_000),
      });
      const days = Math.floor((next() - 0.5) * 200_000);
      const months = Math.floor((next() - 0.5) * 2_000);
      const text = start.toString();
      assert.strictEqual(
        unwrap(program.call("days", text, BigInt(days))),
        `${start.add({ days })}`,
      );
      assert.strictEqual(
        unwrap(program.call("months", text, BigInt(months))),
        `${start.add({ months })}`,
      );
    }
  });

  it("instants read and written", async () => {
    const program = await loaded;
    const next = random(3);
    const offsets = ["Z", "+00:00", "-05:00", "+05:45", "-23:59", "+14:00"];
    for (let i = 0; i < 400; i++) {
      const at = Temporal.Instant.fromEpochNanoseconds(
        BigInt(Math.floor((next() - 0.5) * 1e13)) * 1_000_000_000n +
          BigInt(Math.floor(next() * 1e9)),
      );
      const offset = offsets[i % offsets.length] ?? "Z";
      const text = offset === "Z" ? `${at}` : at.toString({ timeZone: offset });
      const answer = unwrap(program.call("instant", text));
      assert.strictEqual(formatValue(answer), `(${at.epochNanoseconds}, "${at}")`, text);
    }
  });
});

// The answers of `Clock` and `Zones` are journaled like any other, so a recovered run
// computes with what it was first told, though the host's clock and zone data moved on.
describe("durable runs", () => {
  const REPORT = `
import std/time
import std/time {Clock, Zones, BadZoneRules, OutsideRules, UnknownZone}

pub fn report() -> Result<(String, String, (Int, Int, Int, Int)), UnknownZone | BadZoneRules | OutsideRules> requires { Clock, Zones } {
    let zone = time.load_zone("America/Havana")!
    let started = Clock.Now
    Clock.Sleep(time.hours(1))
    let local = time.to_local(started, zone)!
    (time.format_instant(started), time.format_date(time.date_of(local)), time.time_parts(local))
}
`;
  const folder = mkdtempSync(join(tmpdir(), "telos-time-"));
  afterAll(() => rmSync(folder, { recursive: true }));

  const bindings: Bindings = {
    "Clock@std/time": { version: "v1", class: "observation" },
    "Zones@std/time": { version: "v1", class: "observation" },
  };

  /** The machine at one moment: its time, and the offset its zone data gives. */
  interface Machine {
    readonly now: string;
    readonly version: string;
    readonly offset: bigint;
  }
  // 11:30 PM the day before under the older data, 12:30 AM the same day under the newer.
  const older: Machine = { now: "2026-12-01T04:30:00Z", version: "2026e", offset: -18000n };
  const newer: Machine = { now: "2026-12-02T04:30:00Z", version: "2026f", offset: -14400n };

  const answer = (machine: Machine, op: string): Value => {
    if (op === "Now") return instantValue(new Date(machine.now));
    if (op === "Sleep") return UNIT;
    assert.strictEqual(op, "Rules");
    const { version, offset } = machine;
    return rulesValue({ version, first: offset, transitions: [], until: 4102444800n });
  };

  const ending = ({ status }: DurableRun): string =>
    status.status === "finished" && status.outcome === "done" ? formatValue(status.value) : "";

  /** Answers from `machine` up to `Clock.Sleep`, or to the end; gives the operations asked. */
  const drive = async (run: DurableRun, machine: Machine, sleeps: boolean) => {
    const asked: Array<string> = [];
    while (run.status.status === "waiting") {
      const { op, correlation } = run.status.operation;
      asked.push(op);
      if (op === "Sleep" && !sleeps) break;
      await run.answer(correlation, answer(machine, op));
    }
    return asked;
  };

  it("replay keeps the recorded time and zone rules", async () => {
    const file = (name: string): string => join(folder, name);
    writeFileSync(file("report.telos"), REPORT);
    execFileSync(TELOS, ["compile", "-o", file("report.telosc"), file("report.telos")]);
    execFileSync(TELOS, ["compile", "--js", "-o", file("report.mjs"), file("report.telosc")]);
    const artifact = new Uint8Array(readFileSync(file("report.telosc")));
    const source = await digest(artifact);
    const engine = await TelosWasm.instantiate(readWasm(process.env["TELOS_WASM"]));
    const module = await import(pathToFileURL(file("report.mjs")).href);
    // The adapter answers a compiled module too.
    const host = timeHost();
    const live = await compiled(module).run("report", [], {
      "Clock@std/time": { ...host["Clock@std/time"], Sleep: () => UNIT },
      "Zones@std/time": { ...host["Zones@std/time"], Rules: () => answer(older, "Rules") },
    });
    assert.include(formatValue(live), "Ok((");

    const programs: ReadonlyArray<() => DurableProgram> = [
      () => durable(engine.loadArtifact(artifact), { source }),
      () => durable(module),
    ];
    for (const program of programs) {
      const start = (store: MemoryStore) =>
        DurableRun.start(program(), store, { run: "r1", entry: "report", args: [], bindings });
      const store = new MemoryStore();
      const first = await start(store);
      assert.deepStrictEqual(await drive(first, older, false), ["Rules", "Now", "Sleep"]);

      // The worker is lost while it sleeps. The next one, a day later with newer zone
      // data, is only asked for the wait.
      const next = await DurableRun.recover(program(), store, { bindings });
      assert.deepStrictEqual(await drive(next, newer, true), ["Sleep"]);
      const recorded = 'Ok(("2026-12-01T04:30:00Z", "2026-11-30", (23, 30, 0, 0)))';
      assert.strictEqual(ending(next), recorded);

      // A finished journal gives the same result with nothing left to ask.
      const again = await DurableRun.recover(program(), store, { bindings });
      assert.strictEqual(ending(again), recorded);

      // A new run at the older moment sees the newer rules: what replay must not show.
      const fresh = await start(new MemoryStore());
      await drive(fresh, { ...newer, now: older.now }, true);
      assert.strictEqual(
        ending(fresh),
        'Ok(("2026-12-01T04:30:00Z", "2026-12-01", (0, 30, 0, 0)))',
      );
    }
  });
});
