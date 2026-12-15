import { defineConfig } from "oxlint";
import effect from "@mpsuesser/oxlint-plugin-effect";

export default defineConfig({
  plugins: ["typescript"],
  jsPlugins: [...effect.configs.recommended.jsPlugins],
  ignorePatterns: ["node_modules/**", "tree-sitter-telos/**", "editors/**"],
  rules: {
    "effect/avoid-non-null-assertion": "error",
    "effect/no-chained-type-assertions": "error",
    "effect/no-module-mocking": "error",
    "typescript/no-explicit-any": "error",
    "typescript/consistent-type-assertions": ["error", { assertionStyle: "never" }],
    "no-unused-vars": [
      "error",
      {
        argsIgnorePattern: "^_",
        varsIgnorePattern: "^_",
        caughtErrorsIgnorePattern: "^_",
        destructuredArrayIgnorePattern: "^_",
      },
    ],
  },
  overrides: [
    {
      // The value and error model is shared by the synchronous API and the
      // Effect API, so it stays free of the effect package.
      files: ["src/errors.ts", "src/values.ts", "src/wasm/runtime.ts"],
      rules: {
        "no-restricted-imports": [
          "error",
          {
            patterns: [
              {
                regex: "^effect(?:/|$)",
                message:
                  "The synchronous API is Effect-free; use src/failures.ts or src/wasm/effect.ts.",
              },
            ],
          },
        ],
      },
    },
  ],
});
