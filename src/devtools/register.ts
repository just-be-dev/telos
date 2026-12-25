// Watch an app without a change to it ("telos-js/devtools/register"):
//
//   bun --preload telos-js/devtools/register app.ts
//   node --import telos-js/devtools/register app.js

import { devtools } from "./node.ts";

const { url } = await devtools();
console.error(`Telos devtools: ${url}`);
