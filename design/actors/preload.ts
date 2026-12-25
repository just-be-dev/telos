Bun.plugin({ name: "cf", setup(b) { b.module("cloudflare:workers", () => ({ exports: { DurableObject: class { constructor(public ctx: any, public env: any) {} } }, loader: "object" })); } });
