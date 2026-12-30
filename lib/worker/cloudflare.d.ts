// What lib/worker uses of `cloudflare:workers`. All its types would replace those of `fetch` and more in the whole
// repository.
interface SyncStorage {
  get<A>(key: string): A | undefined;
  put(key: string, value: unknown): void;
  delete(key: string): boolean;
  list<A>(options?: { readonly prefix?: string }): Iterable<[string, A]>;
}

interface ObjectStorage {
  readonly kv: SyncStorage;
  transactionSync<A>(run: () => A): A;
  setAlarm(at: number): Promise<void>;
  deleteAlarm(): Promise<void>;
}

/** How often this alarm was tried again. */
interface AlarmInfo {
  readonly retryCount: number;
}

interface ObjectState {
  readonly storage: ObjectStorage;
  waitUntil(promise: Promise<unknown>): void;
}

declare module "cloudflare:workers" {
  export abstract class DurableObject<Env = unknown> {
    protected readonly ctx: ObjectState;
    protected readonly env: Env;
    constructor(ctx: ObjectState, env: Env);
  }
}
