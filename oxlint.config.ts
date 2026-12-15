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
      // The interpreter core stays free of the effect package so that
      // `call()` and `start()` remain synchronous; only the host boundary uses it.
      files: [
        "src/ast.ts",
        "src/errors.ts",
        "src/lexer.ts",
        "src/parser.ts",
        "src/requirements.ts",
        "src/values.ts",
        "src/interpreter.ts",
        "src/execution.ts",
      ],
      rules: {
        "no-restricted-imports": [
          "error",
          {
            patterns: [
              {
                regex: "^effect(?:/|$)",
                message:
                  "The interpreter core is synchronous and Effect-free; use src/failures.ts, src/driver.ts or src/effect.ts.",
              },
            ],
          },
        ],
      },
    },
  ],
});
