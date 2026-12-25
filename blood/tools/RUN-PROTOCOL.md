# The run protocol

Newline-delimited JSON commands to one loaded program, and a line of JSON for the event that answers each. `blood/cli/run.blood`
answers them in the interpreter, for `tools/golden.py` and the tests, and `tools/run-js.mjs` in compiled JavaScript.

## Rules

- One event line per command.
- Several executions run one after another, on the one loaded program. A `call` while an execution is suspended drops that
  execution.
- Ignore unknown keys in a command. An unparsable command: `{"failed": {"kind": "host", ...}}`.
- Anything the engine doesn't do: `{"unsupported": "<what>"}`. Never a wrong value, never a silent default.

## Commands

| command                                                   | meaning                                                                                                                                                                |
| --------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `{"call": name, "args": [v...]}`                          | `Program::call`: run the entry with no host. An entry with a non-empty requirement row is refused (host failure); an operation that reaches the host is a host failure |
| `{"call": name, "args": [v...], "grant": ["Effect"...]}`  | `Program::start` + `run` with these capabilities, `[]` included. Host failure for a name that is not an effect of the program or a requirement not granted             |
| `{"resume": v}`                                           | answer the pending request                                                                                                                                             |
| `{"cancel": true}`                                        | cancel the pending request                                                                                                                                             |
| `{"reuse": "resume", "resume": v}`, `{"reuse": "cancel"}` | use the token consumed last again. Always a host failure; it changes nothing else                                                                                      |

## Events

| event                                                                                    | when                                                                                                                                              |
| ---------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------- |
| `{"done": v, "display": "..."}`                                                          | the entry returned; an entry that fails returns an `err` value. `display` is optional: the value rendered as Telos text (`HostValue`'s `Display`) |
| `{"failed": {"kind": "runtime", "code": "...", "message": "...", "span": [start, end]}}` | a defect. `span` holds byte offsets as in the artifact, `null` if there is none                                                                   |
| `{"failed": {"kind": "host", "code": "host", "message": "...", "span": null}}`           | the host broke the contract: unknown entry, argument count or type, missing grant, reused token, answer that does not fit                         |
| `{"suspended": {"effect": "E", "op": "Op", "args": [v...]}}`                             | waits for the host. After `cancel` it means that cleanup issued a request                                                                         |
| `{"cancelled": true}`                                                                    | the execution ended by cancellation                                                                                                               |
| `{"unsupported": "..."}`                                                                 | the engine doesn't do that                                                                                                                        |

`kind` may be left out and then means `runtime`.

## Values

Exactly the encoding of the case files (`blood/conformance/format.blood`):

| Telos                                  | JSON                                                                                                                 |
| -------------------------------------- | -------------------------------------------------------------------------------------------------------------------- |
| `Int`                                  | `{"int": "-12"}`: decimal text of any size, `-?(0\|[1-9][0-9]*)`                                                     |
| `Float`                                | `{"float": "1.5"}`: text of a finite binary64, compared by value; `-0.0` differs from `0.0`                          |
| `Bool`, `String`, `()`                 | `{"bool": true}`, `{"string": "a"}`, `"unit"`                                                                        |
| tuple, `List`                          | `{"tuple": [v...]}`, `{"list": [v...]}`                                                                              |
| `Range`                                | `{"range": {"first": "1", "last": "3"}}`, both included                                                              |
| `Ok(v)`, `Err(v)`                      | `{"ok": v}`, `{"err": v}`                                                                                            |
| error value                            | `{"error": {"name": "NotFound", "fields": [v...]}}`                                                                  |
| any other constructor                  | `{"variant": {"family": "Door", "tag": "Open", "fields": [v...]}}`; `Option` is family `"Option"` with `Some`/`None` |
| record                                 | `{"opaque": "<its display>"}`: the format has no record form                                                         |
| function, handler, operation, instance | `{"opaque": "<its display>"}`; refused as an argument                                                                |

Strings use JSON escapes; read `\uXXXX` with surrogate pairs. Key order does not matter.

## Example

    > {"call": "main", "args": [{"int": "2"}], "grant": ["Log"]}
    < {"suspended": {"effect": "Log", "op": "Write", "args": [{"string": "hi"}]}}
    > {"resume": "unit"}
    < {"done": {"ok": {"int": "4"}}, "display": "Ok(4)"}
