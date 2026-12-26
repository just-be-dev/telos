// What buildIslands writes beside a site, for a checkout where it hasn't run yet.
declare module "*/islands.js" {
  export const manifest: import("./html.ts").Manifest;
}
