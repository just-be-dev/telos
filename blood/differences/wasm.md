# Where the WebAssembly module's messages differ from Rust on purpose

- **A limit of 0 frames fails every run.** With `limits: {"maxFrames": 0}` Rust fails a function that calls nothing only when the
  step has a small budget, and finishes it otherwise. Here it fails either way. Test: "a limit of 0 is a limit".
- **Of several wrong answers in one `complete_together`, the first is reported.** Rust checks answers to the built-in `Wait` last.
  The batch is refused and nothing changes in both.
