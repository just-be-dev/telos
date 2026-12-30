// What `cloudflare:workers` has, for tests that have the objects in their own process (objects.ts). vitest.config.ts puts it in
// place of that.

export class DurableObject {
  protected readonly ctx: ObjectState;
  protected readonly env: unknown;
  constructor(ctx: ObjectState, env: unknown) {
    this.ctx = ctx;
    this.env = env;
  }
}
