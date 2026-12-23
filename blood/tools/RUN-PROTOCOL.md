# The run protocol of `telos-run`

`telos-run FILE.telosc` loads a checked artifact, then reads newline-delimited JSON commands
on stdin and writes newline-delimited JSON events on stdout. `tools/conformance.py` drives a
binary with it and judges the result as `blood/conformance/runner.blood` does. The Rust reference,
`tools/reference/run-ref/target/release/telos-run-ref`, speaks the same protocol: when this text
is unclear, run a command through it.

    blood build telos.runtime.main -o out/telos-run        # whatever namespace your main is in
    REF=tools/reference/run-ref/target/release/telos-run-ref
    python3 -I tools/conformance.py --bin out/telos-run                  # 543 normative runs, 20 signatures
    python3 -I tools/conformance.py --bin out/telos-run patterns/ calls/ # only these ids
    python3 -I tools/conformance.py --bin out/telos-run --against $REF   # also code, message, span, display
    python3 -I tools/conformance.py --bin out/telos-run --against $REF --sweep test/lang/
                                       # 255 pure entries of test/, std/, examples/, bench/

The reference passes all of them. An `unsupported` event counts as pending, so partial ports get
a true score; the harness lists the reasons by frequency.

(Blood 0.0.19 refuses any `main` with `needs` other than the manifest's `entry:`, with the
misleading `[solve] unsupported generics`. Delete the `entry:` line from `package.blood` and
every `main` builds by name.)

## Rules

- One event line per command, flushed before reading the next command. Nothing else on stdout;
  stderr is free. End of input ends the process with status 0.
- An artifact that does not load: one line `{"refused": "<message>"}`, then exit status 1.
- A file that does not start with the artifact magic is a source: `telos-run FILE.telos` checks and
  compiles it in memory and then speaks this protocol unchanged. A source it refuses gives one
  `refused` line with the text `telos compile FILE` prints, and that command's exit status;
  `unported: <construct>` and status 3 for what the port's checker does not support. (The Rust
  reference reads artifacts only. `conformance.py --source` runs the corpus this way.)
- Several executions run in one process, one after another, on the one loaded program. A
  `call` while an execution is suspended drops that execution.
- Ignore unknown keys in a command. An unparsable command: `{"failed": {"kind": "host", ...}}`.
- Anything not ported: `{"unsupported": "<what>"}`. Never a wrong value, never a silent default.
  A trap or crash loses only the current run: the harness counts it as `crash` and restarts.

## Commands

| command | meaning |
|---|---|
| `{"call": name, "args": [v...]}` | `Program::call`: run the entry with no host. An entry with a non-empty requirement row is refused (host failure); an operation that reaches the host is a host failure |
| `{"call": name, "args": [v...], "grant": ["Effect"...]}` | `Program::start` + `run` with these capabilities, `[]` included. Host failure for a name that is not an effect of the program or a requirement not granted |
| `{"resume": v}` | answer the pending request |
| `{"cancel": true}` | cancel the pending request |
| `{"reuse": "resume", "resume": v}`, `{"reuse": "cancel"}` | use the token consumed last again. Always a host failure; it changes nothing else. (4 steps in the corpus) |
| `{"signature": name}` | the entry's parameter names and requirement row, in order (20 in the corpus). Optional: `unsupported` counts as pending |

## Events

| event | when |
|---|---|
| `{"done": v, "display": "..."}` | the entry returned; an entry that fails returns an `err` value. `display` is optional: the value rendered as Telos text (`HostValue`'s `Display`), compared only with `--informative` or `--against` |
| `{"failed": {"kind": "runtime", "code": "...", "message": "...", "span": [start, end]}}` | a defect. `span` holds byte offsets as in the artifact, `null` if there is none. Normative: `kind` and where `span` starts |
| `{"failed": {"kind": "host", "code": "host", "message": "...", "span": null}}` | the host broke the contract: unknown entry, argument count or type, missing grant, reused token, answer that does not fit |
| `{"suspended": {"effect": "E", "op": "Op", "args": [v...]}}` | waits for the host. After `cancel` it means that cleanup issued a request |
| `{"cancelled": true}` | the execution ended by cancellation |
| `{"signature": {"params": ["n"], "requirements": ["Log"]}}` | answers `signature` |
| `{"unsupported": "..."}` | not implemented |

`kind` may be left out and then means `runtime`.

## Values

Exactly the encoding of the case files (`blood/conformance/format.blood`):

| Telos | JSON |
|---|---|
| `Int` | `{"int": "-12"}`: decimal text of any size, `-?(0\|[1-9][0-9]*)` |
| `Float` | `{"float": "1.5"}`: text of a finite binary64, compared by value; `-0.0` differs from `0.0` |
| `Bool`, `String`, `()` | `{"bool": true}`, `{"string": "a"}`, `"unit"` |
| tuple, `List` | `{"tuple": [v...]}`, `{"list": [v...]}` |
| `Range` | `{"range": {"first": "1", "last": "3"}}`, both included |
| `Ok(v)`, `Err(v)` | `{"ok": v}`, `{"err": v}` |
| error value | `{"error": {"name": "NotFound", "fields": [v...]}}` |
| any other constructor | `{"variant": {"family": "Door", "tag": "Open", "fields": [v...]}}`; `Option` is family `"Option"` with `Some`/`None` |
| record | `{"opaque": "<its display>"}`: the format has no record form |
| function, handler, operation, instance | `{"opaque": "<its display>"}`; refused as an argument |

Strings use JSON escapes; read `\uXXXX` with surrogate pairs. Key order does not matter.

## Example

    > {"call": "main", "args": [{"int": "2"}], "grant": ["Log"]}
    < {"suspended": {"effect": "Log", "op": "Write", "args": [{"string": "hi"}]}}
    > {"resume": "unit"}
    < {"done": {"ok": {"int": "4"}}, "display": "Ok(4)"}
