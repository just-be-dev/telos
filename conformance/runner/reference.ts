// The reference runner: execute a case's inputs on the TypeScript interpreter
// and checker at this commit and record what they do, in fixture form.
//
// `observe` turns a draft (inputs, maybe expectations) into a complete case
// holding the observed expectations. Capturing writes that case; verifying
// compares it with the stored one (see compare.ts).

import * as Effect from "effect/Effect";
import * as Schema from "effect/Schema";
import { TelosError, type Program, type State, type Suspended } from "telos-js/reference";
import * as Telos from "telos-js/reference/effect";
import * as Check from "telos-js/reference/check";
import * as Fixture from "./fixture.ts";
import { display, fromTelos, portableMessage, toFixtureLoc, toHost } from "./values.ts";

/** The case or the harness is wrong (not a Telos outcome). */
export class HarnessError extends Schema.TaggedError<
  HarnessError,
  { readonly brand: unique symbol }
>()("HarnessError", { message: Schema.String }) {}

type Attempt<A> = { readonly ok: A } | { readonly failure: Fixture.Failure };

const failureOf = (
  source: string,
  kind: Fixture.FailureKind,
  reason: string,
  loc: { readonly line: number; readonly col: number } | null | undefined,
): Fixture.Failure => {
  const message = portableMessage(reason);
  return {
    kind,
    loc: toFixtureLoc(source, loc),
    ...(message === undefined ? {} : { message }),
  };
};

const KIND = {
  TelosSyntaxError: "syntax",
  TelosRuntimeError: "runtime",
  TelosHostError: "host",
} as const satisfies Record<Telos.TelosFailure["_tag"], Fixture.FailureKind>;

const fromFailure = (source: string, f: Telos.TelosFailure): Fixture.Failure =>
  failureOf(source, KIND[f._tag], f.reason, f.loc);

/** Run an Effect API operation; a Telos failure becomes data. */
const attemptEffect = <A>(
  source: string,
  effect: Effect.Effect<A, Telos.TelosFailure>,
): Effect.Effect<Attempt<A>> =>
  effect.pipe(
    Effect.map((ok): Attempt<A> => ({ ok })),
    Effect.catch((f) => Effect.succeed<Attempt<A>>({ failure: fromFailure(source, f) })),
  );

/** Run a synchronous token operation; a thrown `TelosError` becomes data. */
const attemptSync = <A>(source: string, f: () => A): Attempt<A> => {
  try {
    return { ok: f() };
  } catch (error) {
    if (error instanceof TelosError) {
      return { failure: failureOf(source, error.kind, error.reason, error.loc) };
    }
    throw error;
  }
};

const valueOutcome = (v: Parameters<typeof fromTelos>[0]): Fixture.Outcome => ({
  value: fromTelos(v),
  display: display(v),
});

const requestOf = (s: Suspended): Fixture.Request => ({
  effect: s.request.effect,
  op: s.request.op,
  args: s.request.args.map(fromTelos),
});

// --- runs ----------------------------------------------------------------------------

interface Observed {
  readonly script: ReadonlyArray<Fixture.Exchange>;
  readonly expect: Fixture.Outcome;
}

type Phase =
  | { readonly at: "state"; readonly state: State }
  | { readonly at: "cancelled" }
  | { readonly at: "failed"; readonly failure: Fixture.Failure };

/** Drive `start` with the one-shot token API, following the draft script. */
const observeStart = (
  id: string,
  source: string,
  program: Program,
  run: Fixture.DraftRun,
): Effect.Effect<Observed, HarnessError> =>
  Effect.gen(function* () {
    const fail = (message: string) =>
      Effect.fail(new HarnessError({ message: `${id} / ${run.name}: ${message}` }));
    const args = (run.args ?? []).map(toHost);
    const started = attemptSync(source, () =>
      program.start(run.entry, args, { capabilities: run.capabilities ?? [] }),
    );
    let phase: Phase =
      "ok" in started
        ? { at: "state", state: started.ok }
        : { at: "failed", failure: started.failure };
    let previous: Suspended | null = null;
    const script: Array<Fixture.Exchange> = [];

    for (const [i, step] of (run.script ?? []).entries()) {
      if ("reuse" in step) {
        if (previous === null) return yield* fail(`step ${i}: no consumed token to reuse`);
        const token: Suspended = previous;
        const answer = step.answer;
        const reused = attemptSync(source, () =>
          step.reuse === "resume" ? token.resume(toHost(answer ?? "unit")) : token.cancel(),
        );
        if ("ok" in reused) return yield* fail(`step ${i}: reusing a token succeeded`);
        script.push({
          reuse: step.reuse,
          ...(answer === undefined ? {} : { answer }),
          expect: reused.failure,
        });
        continue;
      }
      if (phase.at !== "state" || phase.state.status !== "suspended") {
        return yield* fail(`step ${i}: the script expects a request, but the execution ended`);
      }
      const token: Suspended = phase.state;
      const request = requestOf(token);
      previous = token;
      if ("cancel" in step) {
        script.push({ request, cancel: true });
        token.cancel();
        phase = { at: "cancelled" };
        continue;
      }
      script.push({ request, resume: step.resume });
      const resumed = attemptSync(source, () => token.resume(toHost(step.resume)));
      phase =
        "ok" in resumed
          ? { at: "state", state: resumed.ok }
          : { at: "failed", failure: resumed.failure };
    }

    const expect: Fixture.Outcome =
      phase.at === "failed"
        ? { failure: phase.failure }
        : phase.at === "cancelled"
          ? { cancelled: true }
          : phase.state.status === "done"
            ? valueOutcome(phase.state.value)
            : { pending: requestOf(phase.state) };
    return { script, expect };
  });

/**
 * A script made of answers only must give the same outcome through the
 * Effect driver (`Telos.runWith`) as through the token API.
 */
const crossCheckDriver = (
  id: string,
  source: string,
  program: Program,
  run: Fixture.DraftRun,
  observed: Observed,
): Effect.Effect<void, HarnessError> =>
  Effect.gen(function* () {
    const answers: Array<Fixture.Value> = [];
    for (const step of observed.script) {
      if (!("resume" in step)) return;
      answers.push(step.resume);
    }
    if ("pending" in observed.expect || "cancelled" in observed.expect) return;
    const args = (run.args ?? []).map(toHost);
    let next = 0;
    const result = yield* attemptEffect(
      source,
      Telos.runWith(program, run.entry, args, run.capabilities ?? [], () => {
        const answer = answers[next++];
        return answer === undefined
          ? Effect.die(new Error("the Effect driver asked for more answers than the script has"))
          : Effect.succeed(toHost(answer));
      }),
    );
    const outcome: Fixture.Outcome = "ok" in result ? valueOutcome(result.ok) : result;
    if (JSON.stringify(outcome) !== JSON.stringify(observed.expect)) {
      return yield* new HarnessError({
        message: `${id} / ${run.name}: Telos.runWith gave ${JSON.stringify(outcome)}, the token API ${JSON.stringify(observed.expect)}`,
      });
    }
  });

const observeRun = (
  id: string,
  source: string,
  program: Program,
  run: Fixture.DraftRun,
): Effect.Effect<Fixture.Run, HarnessError> =>
  Effect.gen(function* () {
    const args = run.args ?? [];
    let observed: Observed;
    if (run.mode === "call") {
      if (run.script !== undefined || run.capabilities !== undefined) {
        return yield* new HarnessError({
          message: `${id} / ${run.name}: a call has no script or capabilities`,
        });
      }
      const result = yield* attemptEffect(source, Telos.call(program, run.entry, args.map(toHost)));
      observed = { script: [], expect: "ok" in result ? valueOutcome(result.ok) : result };
    } else {
      observed = yield* observeStart(id, source, program, run);
      yield* crossCheckDriver(id, source, program, run, observed);
    }
    return {
      name: run.name,
      mode: run.mode,
      entry: run.entry,
      args,
      ...(run.capabilities === undefined ? {} : { capabilities: run.capabilities }),
      ...(run.mode === "start" ? { script: observed.script } : {}),
      expect: observed.expect,
      ...classification(run),
    };
  });

const classification = (c: {
  readonly tier?: Fixture.Tier;
  readonly spec?: ReadonlyArray<string>;
  readonly quirk?: string;
  readonly note?: string;
}) => ({
  ...(c.tier === undefined ? {} : { tier: c.tier }),
  ...(c.spec === undefined ? {} : { spec: c.spec }),
  ...(c.quirk === undefined ? {} : { quirk: c.quirk }),
  ...(c.note === undefined ? {} : { note: c.note }),
});

// --- cases ---------------------------------------------------------------------------

const observeCheck = (
  id: string,
  source: string,
): Effect.Effect<Fixture.CheckExpect, HarnessError> =>
  Check.check(source).pipe(
    Effect.map((report): Fixture.CheckExpect => ({
      status: report.status,
      diagnostics: report.diagnostics.map((d) => {
        const message = portableMessage(d.message);
        return {
          code: d.code,
          severity: d.severity,
          loc: toFixtureLoc(source, d.loc),
          ...(message === undefined ? {} : { message }),
        };
      }),
      types: report.types,
    })),
    Effect.mapError(
      (e) =>
        new HarnessError({
          message: `${id}: cannot check a source that does not parse: ${e.message}`,
        }),
    ),
  );

const signatureNames = (draft: Fixture.DraftCase): ReadonlyArray<string> | undefined => {
  const s = draft.signatures;
  if (s === undefined) return undefined;
  return Array.isArray(s) ? s : Object.keys(s);
};

/** Execute every input of `draft` against the reference and return the full case. */
export const observe = Effect.fn("Conformance.observe")(function* (
  id: string,
  draft: Fixture.DraftCase,
  source: string,
) {
  const loaded = yield* attemptEffect(source, Telos.load(source));
  const runs = draft.runs ?? [];
  const names = signatureNames(draft);
  const check = draft.check === undefined ? undefined : yield* observeCheck(id, source);

  let signatures: Record<string, Fixture.Signature> | undefined;
  const observedRuns: Array<Fixture.Run> = [];
  if ("ok" in loaded) {
    const program = loaded.ok;
    if (names !== undefined) {
      signatures = {};
      for (const name of names) {
        const sig = yield* Telos.signature(program, name).pipe(
          Effect.mapError((e) => new HarnessError({ message: `${id}: ${e.message}` })),
        );
        signatures[name] = { params: sig.params, requirements: sig.requirements };
      }
    }
    for (const run of runs) observedRuns.push(yield* observeRun(id, source, program, run));
  } else if (runs.length > 0 || names !== undefined) {
    return yield* new HarnessError({
      message: `${id}: the source does not load, so it has no runs or signatures`,
    });
  }

  const full: Fixture.Case = {
    format: Fixture.FORMAT,
    title: draft.title,
    source: draft.source,
    tier: draft.tier,
    ...(draft.spec === undefined ? {} : { spec: draft.spec }),
    ...(draft.quirk === undefined ? {} : { quirk: draft.quirk }),
    ...(draft.note === undefined ? {} : { note: draft.note }),
    load: "ok" in loaded ? "ok" : { failure: loaded.failure },
    ...(check === undefined ? {} : { check }),
    ...(signatures === undefined ? {} : { signatures }),
    runs: observedRuns,
  };
  return full;
});
