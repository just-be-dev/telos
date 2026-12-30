// What lib/worker uses of `cloudflare:workers`. All its types would replace those of `fetch` and more in the whole
// repository.
interface SyncStorage {
  get<A>(key: string): A | undefined;
  put(key: string, value: unknown): void;
  delete(key: string): boolean;
  list<A>(options?: {
    readonly prefix?: string;
    readonly start?: string;
    /** Not included. */
    readonly end?: string;
  }): Iterable<[string, A]>;
}

interface ObjectStorage {
  readonly kv: SyncStorage;
  transactionSync<A>(run: () => A): A;
  /** Waits until all that was put is on disk. */
  sync(): Promise<void>;
  setAlarm(at: number): Promise<void>;
  deleteAlarm(): Promise<void>;
}

interface ObjectState {
  /** `name`: what `getByName` got. */
  readonly id: { readonly name?: string; toString(): string };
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
