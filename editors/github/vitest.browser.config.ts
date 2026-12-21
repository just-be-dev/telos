// The extension in Chromium (test/browser.test.ts); `npm run test:browser` builds first.
import { defineConfig } from "vitest/config";

export default defineConfig({
  test: {
    include: ["test/browser.test.ts"],
    environment: "node",
    testTimeout: 120_000,
    hookTimeout: 60_000,
    fileParallelism: false,
  },
});
