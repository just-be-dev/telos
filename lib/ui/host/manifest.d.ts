// What buildIslands writes beside a site, for a checkout where it hasn't run yet. `*.telos.js` of lib/worker/telos.d.ts fits it
// too, and TypeScript takes the first of the two, which is this one.
declare module "*/islands.telos.js" {
  export const manifest: import("./html.ts").Manifest;
}
