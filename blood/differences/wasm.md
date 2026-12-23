# Where the WebAssembly module's messages differ from Rust on purpose

- **A record with two mistakes reports the one written first.** Rust reads a record's fields from the last to the first, so of
  `{"a": wrong, "b": wrong}` it names `b`. Every other value is read in order in both.
- **A limit of 0 is a limit of 1.** `limits: {"maxFrames": 0}` in Rust fails at the first step only when that step has a small
  budget; without one the run goes on unbounded. No run fits in 0 frames or scopes, so 0 now means the least bound.
