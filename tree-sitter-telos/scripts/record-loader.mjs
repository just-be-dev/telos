const recorder = new URL("./parser-recorder.mjs", import.meta.url).href;

export async function resolve(specifier, context, nextResolve) {
  const result = await nextResolve(specifier, context);
  if (result.url.endsWith("/src/parser.ts") && context.parentURL !== recorder) {
    return { url: recorder, shortCircuit: true };
  }
  return result;
}
