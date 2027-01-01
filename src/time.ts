// The host side of `std/time` for the plain JS API: answers for its two effects,
// `Clock` and `Zones`, from the machine's clock and `Temporal`'s zone data.
//
//   import { timeHost } from "telos-js/time";
//   const program = telos.loadModulesSync("main", modules);   // imports std/time
//   await program.run("main", [], { ...timeHost() });
//
// The effects are declared in a module, so their host names are the linked ones,
// `Clock@std/time` and `Zones@std/time` (docs/module-loading.md, "Linking").
//
// `Zones.Rules` needs `Temporal` (Node 26 has it). Elsewhere pass a polyfill as
// `temporal`, or answer `Zones@std/time` yourself with `rulesValue` and a table of your own.

import { TelosError } from "./errors.ts";
import { UNIT, Variant, type Unit, type Value } from "./values.ts";
import { RecordValue, none, some } from "./wasm/runtime.ts";

/** From `at` on, clocks are `offset` ahead of UTC. Both in seconds; `at` is since 1970 UTC. */
export interface Transition {
  readonly at: bigint;
  readonly offset: bigint;
}

/** `std/time`'s `ZoneRules`. */
export interface ZoneRules {
  /** The zone data's version, such as `2026f`. */
  readonly version: string;
  /** The offset before the first transition, in seconds. */
  readonly first: bigint;
  /** In ascending order, all before `until`. */
  readonly transitions: ReadonlyArray<Transition>;
  /** Where the table ends, in seconds since 1970 UTC: later questions are `OutsideRules`. */
  readonly until: bigint;
}

interface ZonedTime {
  readonly epochMilliseconds: number;
  readonly offsetNanoseconds: number;
  getTimeZoneTransition(direction: "next"): ZonedTime | null;
}

/** The part of `Temporal` used here: the global one, or a polyfill's. */
export interface TemporalLike {
  readonly Instant: {
    fromEpochMilliseconds(ms: number): { toZonedDateTimeISO(zone: string): ZonedTime };
  };
}

export interface ZoneRulesOptions {
  /** Default: the global `Temporal`. */
  readonly temporal?: TemporalLike;
  /** Where tables end. Default: 2100-01-01T00:00Z. */
  readonly until?: Date;
  /** The zone data's version. Default: Node's `process.versions.tz`, else `unknown`. */
  readonly version?: string;
}

const DEFAULT_UNTIL = Date.UTC(2100, 0, 1);
/** The earliest instant JS can hold. */
const EARLIEST = -8.64e15;
/** The longest delay `setTimeout` takes; a longer one would fire at once. */
const LONGEST_TIMEOUT = 2 ** 31 - 1;
const NANOS_PER_MS = 1_000_000n;

const hostError = (message: string): TelosError => new TelosError("host", message);

function dataVersion(): string {
  return typeof process === "undefined" ? "unknown" : (process.versions?.["tz"] ?? "unknown");
}

/**
 * Whether `id` names a zone. `Temporal` alone also takes an offset (`-05:00`) or a whole
 * timestamp (`2026-01-01T00:00Z`) for a zone; neither says when clocks change.
 */
function isZoneName(id: string): boolean {
  if (!/^[A-Za-z]/.test(id)) return false;
  try {
    new Intl.DateTimeFormat("en", { timeZone: id });
    return true;
  } catch (error) {
    if (error instanceof RangeError) return false;
    throw error;
  }
}

/** The rules of the zone named `id`, up to `until`, or `null` if there is no such zone. */
export function zoneRules(id: string, options: ZoneRulesOptions = {}): ZoneRules | null {
  const temporal: TemporalLike | undefined =
    options.temporal ?? (typeof Temporal === "undefined" ? undefined : Temporal);
  if (temporal === undefined) {
    throw hostError(
      "Zones.Rules needs Temporal, which this platform lacks (Node has it from 26): " +
        "pass a polyfill as `temporal`, or answer Zones@std/time with your own rules",
    );
  }
  const end = options.until?.getTime() ?? DEFAULT_UNTIL;
  if (Number.isNaN(end)) throw hostError("`until` is an invalid Date");
  const until = Math.floor(end / 1000);
  if (!isZoneName(id)) return null;
  const start = temporal.Instant.fromEpochMilliseconds(EARLIEST).toZonedDateTimeISO(id);
  const transitions: Array<Transition> = [];
  for (
    let next = start.getTimeZoneTransition("next");
    next !== null && next.epochMilliseconds < until * 1000;
    next = next.getTimeZoneTransition("next")
  ) {
    transitions.push({ at: BigInt(next.epochMilliseconds / 1000), offset: offsetOf(next) });
  }
  return {
    version: options.version ?? dataVersion(),
    first: offsetOf(start),
    transitions,
    until: BigInt(until),
  };
}

const offsetOf = (time: ZonedTime): bigint => BigInt(time.offsetNanoseconds / 1e9);

/** `rules` as the answer to `Zones.Rules`: `Some` of the record, or `None` for `null`. */
export function rulesValue(rules: ZoneRules | null): Variant {
  if (rules === null) return none;
  return some(
    new RecordValue({
      version: rules.version,
      first: rules.first,
      transitions: rules.transitions.map(({ at, offset }) => new RecordValue({ at, offset })),
      until: rules.until,
    }),
  );
}

/** The `Instant` of a JS `Date`, to the millisecond it holds. Refuses an invalid `Date`. */
export function instantValue(date: Date): Variant {
  const ms = date.getTime();
  if (Number.isNaN(ms)) throw hostError("An invalid Date is no Instant");
  return new Variant("Instant@std/time", "Instant", [BigInt(ms) * NANOS_PER_MS]);
}

/** Wait at least `length`, a `Duration`; not at all when it is zero or negative. */
async function sleep(length: Value): Promise<Unit> {
  const nanos = length instanceof Variant && length.tag === "Duration" ? length.fields[0] : null;
  if (typeof nanos !== "bigint") throw hostError("Clock.Sleep takes a Duration");
  // Rounded up to a millisecond, and in steps `setTimeout` can take.
  let left = (nanos + NANOS_PER_MS - 1n) / NANOS_PER_MS;
  while (left > 0n) {
    const step = left > BigInt(LONGEST_TIMEOUT) ? LONGEST_TIMEOUT : Number(left);
    await new Promise<void>((done) => {
      setTimeout(done, step);
    });
    left -= BigInt(step);
  }
  return UNIT;
}

export interface TimeHost {
  readonly "Clock@std/time": {
    readonly Now: () => Variant;
    readonly Sleep: (length: Value) => Promise<Unit>;
  };
  readonly "Zones@std/time": {
    readonly Rules: (id: Value) => Variant;
    readonly Local: () => string;
  };
}

/**
 * Handlers for `std/time`'s effects, to spread into the table given to `Program.run`.
 * `Now` is the machine's wall clock, to the millisecond. Zone rules are read when a
 * script asks for them. A `Sleep` whose task was cancelled keeps its timer until it ends.
 */
export function timeHost(options: ZoneRulesOptions = {}): TimeHost {
  return {
    "Clock@std/time": { Now: () => instantValue(new Date()), Sleep: sleep },
    "Zones@std/time": {
      Rules: (id) => {
        if (typeof id !== "string") throw hostError("Zones.Rules takes a String");
        return rulesValue(zoneRules(id, options));
      },
      Local: () => new Intl.DateTimeFormat().resolvedOptions().timeZone,
    },
  };
}
