// Answers the prelude's `Wait` in a browser, for an island that needs it (./build.ts).

/** `module` is the compiled program, which has a unit of its own. */
export const waits = (module: { readonly UNIT: unknown }) => ({
  Wait: {
    Sleep: (seconds: unknown, { signal }: { readonly signal: AbortSignal }): Promise<unknown> =>
      new Promise((resolve) => {
        const timer = setTimeout(resolve, Number(seconds) * 1000, module.UNIT);
        signal.addEventListener("abort", () => clearTimeout(timer));
      }),
    Receive: (source: unknown): never => {
      throw new Error(`Nothing sends an island messages, so it can't wait for one from ${source}`);
    },
  },
});
