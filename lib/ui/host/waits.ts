// Answers the prelude's `Wait` in a browser, for an island that needs it (./build.ts).

/** `module` is the compiled program, which has a unit of its own. */
export const waits = (module: { readonly UNIT: unknown }) => ({
  Wait: {
    Sleep: (seconds: unknown): Promise<unknown> =>
      new Promise((resolve) => setTimeout(resolve, Number(seconds) * 1000, module.UNIT)),
    Receive: (source: unknown): never => {
      throw new Error(`Nothing sends an island messages, so it can't wait for one from ${source}`);
    },
  },
});
