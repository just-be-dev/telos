// The worker around a Telos function: a page is what it answers for a path, and each effect it requires
// is a bucket with the same name.
import program, { UNIT, Variant } from "./program.mjs";
import { entry } from "./entry.mjs";

const files = (bucket) => ({
  async Get(key) {
    const object = await bucket.get(key);
    return object === null
      ? new Variant("Option", "None", [])
      : new Variant("Option", "Some", [await object.text()]);
  },
  async Put(key, text) {
    await bucket.put(key, text);
    return UNIT;
  },
});

export default {
  async fetch(request, env) {
    const path = new URL(request.url).pathname.slice(1);
    const effects = program.signature(entry).requirements;
    const handlers = Object.fromEntries(effects.map((name) => [name, files(env[name])]));
    return new Response(await program.run(entry, [path], handlers));
  },
};
