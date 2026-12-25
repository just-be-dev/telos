// Answers the effects of cloudflare_api.telos with distilled's own operations. TypeScript holds the two
// against each other: when an operation gets another field, or can't fail with one of the errors below any
// more, this doesn't compile until generate.ts and `telos bind` have run again.
import * as Effect from "effect/Effect";
import * as Layer from "effect/Layer";
import * as Option from "effect/Option";
import * as Cloudflare from "@distilled.cloud/cloudflare/r2";
import * as Scripts from "@distilled.cloud/cloudflare/workers";
import type * as SchemaAST from "effect/SchemaAST";
import { fieldsOf } from "../schema.ts";
import * as App from "./bindings/index.ts";

export const accountId = "a".repeat(32);

/** An optional field of distilled is an `Option` in the bindings. */
type Asked<I> = {
  readonly [K in keyof I as K extends "accountId" ? never : K]-?: undefined extends I[K]
    ? Option.Option<Exclude<I[K], undefined>>
    : I[K];
};
type Answered<O> = O extends void
  ? void
  : {
      readonly [K in keyof O]-?: undefined extends O[K]
        ? Option.Option<Exclude<O[K], undefined | null>>
        : O[K];
    };

type Failure = { readonly _tag: string; readonly message: string };

// TypeScript can't follow a record that is built from its fields. The types on both sides of `serve`
// say what goes in and what comes out.
const record = (fields: ReadonlyArray<ReadonlyArray<unknown>>) => Object.fromEntries(fields);

/** `operation` as a Telos program asks it. `known` are the errors that the program can tell apart. */
const serve = <I extends { accountId: string }, O, E extends Failure, R, K extends object>(
  operation: Effect.Effect<(input: I) => Effect.Effect<O, E>, never, R> & {
    readonly output: { readonly ast: SchemaAST.AST };
  },
  known: K & {
    readonly [T in keyof K]: T extends E["_tag"]
      ? new (fields: { message: string }) => { readonly _tag: T }
      : never;
  },
) =>
  Effect.gen(function* () {
    const call = yield* operation;
    const answer = fieldsOf(operation.output);
    const errors: object = known;
    type Err = {
      [T in keyof K]: K[T] extends new (...args: never) => infer X ? X : never;
    }[keyof K];
    return (input: Asked<I>): Effect.Effect<Answered<O>, Err | App.CloudflareError> => {
      const given = Object.entries(input).flatMap(([name, value]) => {
        if (!Option.isOption(value)) return [[name, value]];
        return Option.isSome(value) ? [[name, value.value]] : [];
      });
      return call(record([["accountId", accountId], ...given])).pipe(
        Effect.map((out) => {
          const values = new Map(Object.entries(out ?? {}));
          return answer.length === 0
            ? undefined
            : record(
                answer.map(({ name, optional }) => {
                  const value = values.get(name);
                  return [name, optional ? Option.fromNullishOr(value) : value];
                }),
              );
        }),
        Effect.mapError((e) => {
          const { _tag, message } = e;
          if (!Object.hasOwn(errors, _tag))
            return new App.CloudflareError({ message: `${_tag}: ${message}` });
          const Own: new (fields: { message: string }) => Err = Reflect.get(errors, _tag);
          return new Own({ message });
        }),
      );
    };
  });

const { InvalidRoute, NoSuchBucket, WorkerNotFound } = App;

export const R2 = Layer.effect(
  App.R2,
  Effect.all({
    getBucket: serve(Cloudflare.getBucket, { NoSuchBucket, InvalidRoute }),
    createBucket: serve(Cloudflare.createBucket, {
      BucketAlreadyExists: App.BucketAlreadyExists,
      BucketRecreationBlocked: App.BucketRecreationBlocked,
      InvalidBucketName: App.InvalidBucketName,
      InvalidRoute,
    }),
    patchBucket: serve(Cloudflare.patchBucket, { NoSuchBucket, InvalidRoute }),
    deleteBucket: serve(Cloudflare.deleteBucket, {
      BucketNotEmpty: App.BucketNotEmpty,
      InvalidRoute,
      NoRoute: App.NoRoute,
      NoSuchBucket,
    }),
  }),
);

export const Workers = Layer.effect(
  App.Workers,
  Effect.gen(function* () {
    const getSubdomain = yield* serve(Scripts.getSubdomain, {
      Forbidden: App.Forbidden,
      InvalidRoute,
      SubdomainNotFound: App.SubdomainNotFound,
    });
    return {
      getSubdomain: getSubdomain({}),
      createScriptSubdomain: yield* serve(Scripts.createScriptSubdomain, { WorkerNotFound }),
      deleteScript: yield* serve(Scripts.deleteScript, {
        QueueConsumerConflict: App.QueueConsumerConflict,
        ServiceBindingConflict: App.ServiceBindingConflict,
        WorkerNotFound,
      }),
    };
  }),
);
