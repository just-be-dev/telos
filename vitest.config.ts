import { defineConfig } from "vitest/config";

export default defineConfig({
  // Only workerd has it. The tests in workerd bundle it themselves.
  resolve: {
    alias: {
      "cloudflare:workers": new URL("test/support/workers.ts", import.meta.url).pathname,
    },
  },
  test: {
    include: ["test/**/*.test.ts"],
    globalSetup: ["test/support/build-wasm.ts"],
  },
});
