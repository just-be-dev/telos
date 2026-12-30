// Durable Objects in this process, for `actor` of lib/worker/actors.ts. Their process can be lost at every place where that
// can be: before each write, and before and after what a handler does.

import { setImmediate as soon } from "node:timers/promises";

/** What the tests use of an object of `actor`. */
interface Actor {
  send(operation: string, args: string): Promise<string | null>;
  alarm(): void;
  failed(): ReadonlyArray<{ readonly id: string; readonly job?: string; readonly reason: string }>;
  retry(id: string): boolean;
  log(): ReadonlyArray<unknown>;
}
type Classes = Readonly<Record<string, new (ctx: ObjectState, env: never) => Actor>>;

/** What one object has on disk. */
interface Disk {
  // oxlint-disable-next-line typescript/no-explicit-any -- as `ObjectStorage` has it, whoever reads it says what it is
  readonly rows: Map<string, any>;
  alarm: number | undefined;
}

type Range = NonNullable<Parameters<SyncStorage["list"]>[0]>;

const compare = (a: string, b: string): number => (a < b ? -1 : a > b ? 1 : 0);
const never = (): Promise<never> => new Promise(() => undefined);

/** Everything outside of a process: what the objects stored, and what their handlers did. */
export class World {
  readonly did: Array<string> = [];
  /** The process is lost at this place, once. */
  left = Infinity;
  places = 0;
  lost = 0;
  #disks = new Map<string, Disk>();
  #objects = new Map<string, Actor>();
  #classes: (life: Life) => Classes;
  #life: Life;
  /** Tells whoever waits for an answer that the process is lost. */
  readonly #waiting = new Set<() => void>();
  #timers = new Set<NodeJS.Timeout>();

  constructor(classes: (life: Life) => Classes) {
    this.#classes = classes;
    this.#life = new Life(this);
  }

  /** Another program from here on, as after a deploy. */
  deploy(classes: (life: Life) => Classes): void {
    this.#classes = classes;
    this.lose();
  }

  /**
   * Sends a message to an object, and gives its answer. If the process is lost in the meantime it's sent again, as a person
   * would.
   */
  async ask<A>(object: string, operation: string, args: unknown): Promise<A> {
    for (;;) {
      const life = this.#life;
      const lost = new Promise<null>((resolve) => this.#waiting.add(() => resolve(null)));
      const answer = this.#object(object).send(operation, JSON.stringify(args));
      // oxlint-disable-next-line no-await-in-loop -- one process after the other
      const text = await Promise.race([lost, answer]);
      if (this.alive(life)) return JSON.parse(text ?? "null");
    }
  }

  failed(object: string): ReturnType<Actor["failed"]> {
    return this.#object(object).failed();
  }

  retry(object: string, id: string): boolean {
    return this.#object(object).retry(id);
  }

  log<A>(object: string): ReadonlyArray<A> {
    return JSON.parse(JSON.stringify(this.#object(object).log()));
  }

  stop(): void {
    for (const timer of this.#timers) clearTimeout(timer);
    this.#life = new Life(this);
    this.#objects.clear();
  }

  /** Counts a place of `life`, which may be its last. */
  place(life: Life): void {
    if (life !== this.#life) return;
    this.places++;
    if (--this.left >= 0) return;
    this.left = Infinity;
    this.lose();
  }

  /**
   * The process is gone. Whatever still runs in it goes on with a copy of the disks, and nobody hears of that. Then the
   * alarms go off, as they do some time after a crash.
   */
  lose(): void {
    this.lost++;
    this.#disks = new Map(
      Array.from(this.#disks, ([name, { rows, alarm }]) => [name, { rows: new Map(rows), alarm }]),
    );
    this.#objects = new Map();
    this.#life = new Life(this);
    const life = this.#life;
    for (const tell of this.#waiting) tell();
    this.#waiting.clear();
    setImmediate(() => {
      for (const [name, disk] of this.#disks) {
        if (disk.alarm === undefined || life !== this.#life) continue;
        disk.alarm = undefined;
        this.#object(name).alarm();
      }
    });
  }

  alive(life: Life): boolean {
    return life === this.#life;
  }

  #disk(name: string): Disk {
    let disk = this.#disks.get(name);
    if (disk === undefined) this.#disks.set(name, (disk = { rows: new Map(), alarm: undefined }));
    return disk;
  }

  /** `Chat/one`: the object `one` of the class `Chat`. */
  #object(name: string): Actor {
    const there = this.#objects.get(name);
    if (there !== undefined) return there;
    const life = this.#life;
    const [kind = "", ...rest] = name.split("/");
    const classes = this.#classes(life);
    const made = classes[kind];
    if (made === undefined) throw new Error(`there is no class ${kind}`);
    const env = Object.fromEntries(
      Object.keys(classes).map((other) => [
        other,
        { getByName: (one: string) => this.#stub(life, `${other}/${one}`) },
      ]),
    );
    const state: ObjectState = {
      id: { name: rest.join("/"), toString: () => name.replaceAll(/[^\w.-]/g, "_") },
      storage: this.#storage(life, name),
      waitUntil: () => undefined,
    };
    const object = Reflect.construct(made, [state, env]);
    if (this.alive(life)) this.#objects.set(name, object);
    return object;
  }

  /** The way from one object to another. A process that's gone reaches nobody. */
  #stub(life: Life, name: string): object {
    const reach =
      (method: "send" | "leave") =>
      async (...args: ReadonlyArray<unknown>): Promise<unknown> => {
        // It gets there after whatever is being done here.
        await soon();
        if (!this.alive(life)) return never();
        const object = this.#object(name);
        const answer = await Reflect.apply(Reflect.get(object, method), object, args);
        return this.alive(life) ? answer : never();
      };
    return { send: reach("send"), leave: reach("leave") };
  }

  #storage(life: Life, name: string): ObjectStorage {
    // A process that's gone keeps this one, and the others have a copy.
    const disk = this.#disk(name);
    /** Whether there's a transaction, and whether it has written. */
    let open: "none" | "clean" | "written" = "none";
    const write = (): void => {
      if (open !== "written") this.place(life);
      if (open === "clean") open = "written";
    };
    return {
      kv: {
        get: (key) => structuredClone(disk.rows.get(key)),
        put: (key, value) => {
          write();
          disk.rows.set(key, structuredClone(value));
        },
        delete: (key) => {
          write();
          return disk.rows.delete(key);
        },
        list: ({ prefix = "", start, end }: Range = {}) =>
          Array.from(disk.rows)
            .filter(([key]) => key.startsWith(prefix))
            .filter(
              ([key]) => (start === undefined || key >= start) && (end === undefined || key < end),
            )
            .toSorted(([a], [b]) => compare(a, b))
            .map(([key, value]) => [key, structuredClone(value)]),
      },
      transactionSync: (run) => {
        // One inside of another is part of it.
        if (open !== "none") return run();
        open = "clean";
        try {
          return run();
        } finally {
          open = "none";
        }
      },
      sync: () => Promise.resolve(),
      setAlarm: (at) => {
        disk.alarm = at;
        if (!this.alive(life)) return Promise.resolve();
        const timer = setTimeout(
          () => {
            this.#timers.delete(timer);
            if (!this.alive(life) || disk.alarm !== at) return;
            disk.alarm = undefined;
            this.#objects.get(name)?.alarm();
          },
          Math.max(0, at - Date.now()),
        );
        this.#timers.add(timer);
        return Promise.resolve();
      },
      deleteAlarm: () => {
        disk.alarm = undefined;
        return Promise.resolve();
      },
    };
  }
}

/** One process. */
export class Life {
  readonly #world: World;
  constructor(world: World) {
    this.#world = world;
  }
  /** What a handler does outside. The process can be lost before and after it. */
  async does(what: string): Promise<string> {
    this.#world.place(this);
    if (!this.#world.alive(this)) return never();
    this.#world.did.push(what);
    this.#world.place(this);
    return this.#world.alive(this) ? what : never();
  }
  /** A place where a handler can lose its process without doing anything. */
  async place(): Promise<void> {
    this.#world.place(this);
    if (!this.#world.alive(this)) await never();
  }
}
