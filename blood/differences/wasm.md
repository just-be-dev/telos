# Where the WebAssembly module's messages differ from Rust on purpose

- **Of several wrong answers in one `complete_together`, the first is reported.** Rust checks answers to the built-in `Wait` last.
  The batch is refused and nothing changes in both.
