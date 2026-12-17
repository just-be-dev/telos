# `telos bind`: host bindings and the generator interface

`telos bind` turns a checked Telos program into code a host application compiles
against: one function per entry, an interface per effect the host implements, and the
types and errors that cross the boundary. It reads the program's
[host contract](host-contract.md) (the document `telos inspect` prints) and hands it to
a **target**, a code generator compiled into the `telos` binary. This page covers the
command, the output directory it manages, and the interface a target implements.

```sh
mise run telos:bind --target outline --out gen/ app/main.telos
mise run telos:bind --target outline --out gen/ --entry checkout app/main.telos
mise run telos:bind --target outline --out gen/ --check app/main.telos   # CI
mise run telos:bind --target rust --out src/gen/ app/main.telos
mise run telos:bind --list-targets
```

Targets in this build:

| Target       | Status                                                                            |
| ------------ | --------------------------------------------------------------------------------- |
| `outline`    | Markdown description of the host surface and its host names; the reference target |
| `rust`       | Rust host bindings over the `telos-host` crate ([below](#the-rust-target))        |
| `typescript` | planned (exits 69 "not available in this build yet")                              |
| `effect-ts`  | planned                                                                           |

## The command

```text
telos bind --target TARGET --out DIR [--entry NAME]... [--option KEY=VALUE]...
           [--force | --check] FILE
telos bind --list-targets
```

`FILE` loads as `telos inspect` loads it (module graph, checker gate; `-` is standard
input); only a verified program is bound, and nothing runs. Flags may come anywhere and
take their value as the next argument or after `=`; `--` ends them.

**Entries.** Without `--entry`, every function of the entry module is bound, except
those the contract marks `unsupported` (a function-typed parameter, say): each of those
is skipped with a note on stderr, and the contract is rebuilt for the rest, so the
bindings hold exactly what the bound entries reach. With `--entry NAME` (repeatable),
just those entries are bound, and one the contract cannot bind is an error (69) rather
than a skip. A name that is not a function of the entry module is 64, as with `inspect`.

**Options.** `--option KEY=VALUE` (repeatable) passes a setting to the target. A key the
target does not declare is refused (64) before the target runs; `--list-targets` lists
each target's keys.

**Output.** `DIR` is created if missing. On success `bind` prints one line per file it
touched, `created`, `updated`, `removed` or `replaced PATH`, and a count of files left
unchanged. A run that changes nothing prints only the count.

**`--check`** writes nothing. It exits 0 when `DIR` holds exactly what `bind` would write
(each file and the manifest, byte for byte) and 1 otherwise, listing each file that is
`missing`, `out of date`, `no longer generated`, or in conflict. Use it in CI to catch
bindings that fell behind their script.

### Exit statuses

| Status | Meaning                                                                        |
| ------ | ------------------------------------------------------------------------------ |
| 0      | bindings written (or `--check`: current)                                       |
| 1      | `FILE` rejected or unreadable; `--check`: stale                                |
| 2      | `FILE` incomplete                                                              |
| 64     | usage: a bad flag, an unknown target, entry or option, an invalid option value |
| 69     | a target not in this build, or an entry or type the target cannot bind         |
| 70     | internal error (a generator broke its contract)                                |
| 73     | files in the way in `DIR`; nothing was written                                 |
| 74     | writing `DIR` failed                                                           |

## The output directory

`bind` owns the files its **manifest**, `DIR/telos-bind.json`, lists, and no others:

```json
{
  "manifest": "telos.bind-manifest",
  "version": 1,
  "target": "outline",
  "module": "main",
  "entries": ["account", "charge", "lines", "peek", "restock"],
  "options": {},
  "contract": { "version": 1, "fingerprint": "fnv1a64:84f551ed7dedfec7" },
  "compatibility": { "implementation": "telos-rust 0.0.0", "std": "0.1.0" },
  "files": [{ "path": "outline.md", "digest": "fnv1a64:227deb99abb65a18" }]
}
```

`contract.fingerprint` identifies the bound interface (see below); each file's `digest`
is that of the bytes `bind` wrote. A run compares the directory with what it would
write:

| Found at a path                                      | Without `--force`     | With `--force` |
| ---------------------------------------------------- | --------------------- | -------------- |
| nothing                                              | created               | created        |
| exactly the new contents                             | unchanged             | unchanged      |
| a file the manifest lists, unedited (digest matches) | updated               | updated        |
| a file the manifest does not list                    | **conflict**: foreign | replaced       |
| a file the manifest lists, edited since              | **conflict**: edited  | replaced       |
| a listed file no longer generated, unedited          | removed               | removed        |
| a listed file no longer generated, edited            | **conflict**: kept    | kept           |
| a symbolic link, a directory, or a path below a file | **conflict**: blocked | **blocked**    |
| any other file in `DIR`                              | left alone            | left alone     |

A manifest that does not parse, or that names a path outside `DIR`, is foreign: nothing
it lists is trusted. On any conflict nothing is written (73). Otherwise each file is
written to a temporary name beside it and renamed into place, removals follow, empty
directories left by removals go, and the manifest is written last. A run interrupted
part way leaves files the next run either recognizes (they match) or reports.

So generated files can be committed and diffed, regenerated freely, and kept apart from
handwritten code in the same directory; a hand edit to a generated file is never lost
silently.

## Fingerprints and compatibility

A contract's **fingerprint** is `fnv1a64:` and 16 hex digits over its canonical JSON
(keys sorted, no whitespace) without the `compatibility` field. It changes when the
interface changes (an entry, a parameter's name or type, an effect, a type, an error)
and not when formatting or the producing implementation does. FNV-1a 64 is a change
detector, not a security boundary. Every generated file starts with a header naming the
target, module, entries, contract version and fingerprint, and the implementation and
`std` versions (`telos_bindgen::header`).

A generator reads contract version 1. A document of another version is refused
(`host contract version N is not supported`), and unknown fields are ignored, so a
field added within a version does not break existing targets; a change existing readers
would misread bumps the version (see [host-contract.md](host-contract.md#format)).

## The rust target

`--target rust` writes one module, `bindings.rs` (`--option module=NAME` writes
`NAME.rs`), for a host to include with `mod bindings;`. It depends on the
`telos-host` crate alone, which re-exports `telos` and holds the shared runtime
support (codecs for primitives and containers, `load`, `call`, `run`, the error
types); the module holds only what is particular to the program.

```rust
mod bindings;
use bindings::{Script, Terminal};
use telos_host::HostResult;

struct Console;

impl Terminal for Console {
    fn read_line(&mut self) -> HostResult<Option<Vec<String>>> { /* ... */ Ok(None) }
    fn write(&mut self, text: String) -> HostResult<()> { print!("{text}"); Ok(()) }
}

let script = Script::load(&[("checkers", include_str!("checkers.telos"))])?;
let outcome = script.play(&mut Console)?;            // bindings::Outcome
let board = script.new_board()?;                      // Vec<Vec<Option<Piece>>>
```

What it writes, from the contract:

| Contract                                          | Rust                                                                                                               |
| ------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------ |
| the program                                       | `Script`: `load(sources)`, `from_program`, `program`; consts `MODULE`, `MODULES`, `ENTRIES`, `FINGERPRINT`         |
| an entry                                          | a `Script` method; with requirements it takes `host: &mut H` where `H` implements each required effect's trait     |
| an effect                                         | a trait, one `&mut self` method per operation returning `HostResult<Answer>`; included operations are flattened in |
| a union                                           | an enum (fieldless, tuple or struct variants); a variant that reaches its own type is `Box`ed                      |
| an opaque type of another module                  | a newtype over the `HostValue`: held and passed back, never built or opened                                        |
| a closed record shape                             | a struct named after the alias that stands for it, or after its fields (`{ x, y }` is `RecordXY`)                  |
| an error                                          | a struct with `Display` and `std::error::Error`                                                                    |
| a set of two or more errors                       | an enum `AOrB` with `From` for each member                                                                         |
| an alias                                          | `pub type`                                                                                                         |
| `Int`, `Float`, `String`, `Bool`, `Unit`, `Never` | `telos_host::Int`, `f64`, `String`, `bool`, `()`, `Infallible`                                                     |
| `List<T>`, `T?`, `Result<T, E>`, tuples, ranges   | `Vec<T>`, `Option<T>`, `Result<T, E>`, tuples (up to 12), `RangeInclusive<Int>`                                    |

Type parameters stay generic (`Store<K, V>`, `Line<T>`, `fn peek<A, B, H: Reader<A, B>>`),
with a `Codec` bound; the runtime still checks every value against the program's types.
A type with no Rust form (a function, an open record) fails generation with
`GenerateError::Unsupported`, naming the entry; nothing is stubbed. Entries the contract
already marks unsupported are skipped as for every target.

**Calls, requests and failure.** An entry without requirements is one `call`. One with
requirements starts an execution granting exactly its effects, and answers each request
in order by decoding its payload and calling the trait method; the answer is encoded
back and the runtime checks it. When a request cannot be answered (the method returns
`Err(HostFailure)`, the payload does not decode, the operation is unknown, or the runtime
refuses the answer), the execution is **cancelled at that request**: its `bracket`
releases run, and requests they make go to the same host. The call returns
`Error::Request { effect, op, failure, cleanup }`, where `cleanup` says whether the
releases completed, were abandoned, or failed. Other failures are `Error::Load`,
`Error::Call` (a defect or a refused call) and `Error::Decode` (a result of another
shape).

**Compatibility.** `Script::load` links and checks the sources through the checker gate,
derives the loaded program's contract for the bound entries, and compares its
fingerprint with `FINGERPRINT`; a difference is `Error::Incompatible { expected, found }`
("run telos bind again"). A body change that keeps the interface still loads. As
everywhere, the fingerprint is a change detector, not an authorization or integrity
check: the runtime type-checks every argument and answer, and each codec refuses a
value of another shape regardless.

**Limits.** Calls are synchronous: a trait method blocks the execution until it
returns, and there is no async trait or executor in the bindings (a host with async
work answers from its own runtime, e.g. `block_on`). One host value implements all
the traits an entry requires; to split them, implement the traits on a tuple or
wrapper that delegates. Names follow [Naming and escaping](#naming-and-escaping): a Rust
keyword gets a trailing `_` (`Game.Move` is `move_`).

## Writing a target

A target is a Rust type implementing `telos_bindgen::Generator`, usually in a crate of
its own (`crates/telos-bindgen-rust`), registered in the `telos` binary. There are no
external or executable plugins: a target is compiled in, reviewed and tested with the
rest.

```rust
use telos_bindgen::{Bindings, GenerateError, Generator, Input, OptionSpec, header};
use telos_bindgen::names::{Case, RUST_RESERVED, identifier};

pub struct Rust;

impl Generator for Rust {
    fn target(&self) -> &'static str { "rust" }
    fn description(&self) -> &'static str { "Rust host bindings on the telos crate" }
    fn options(&self) -> &'static [OptionSpec] {
        &[OptionSpec { name: "module", value: "NAME", description: "the generated module's name" }]
    }
    fn generate(&self, input: &Input<'_>) -> Result<Bindings, GenerateError> {
        let c = input.contract;
        let mut text = header(self.target(), c, "//");
        for entry in &c.entries {
            let name = identifier(&entry.name, Case::Snake, RUST_RESERVED);
            // ... one function per entry, from entry.params, entry.result, entry.requires
        }
        let mut out = Bindings::new();
        out.add("lib.rs", text)?;
        Ok(out)
    }
}
```

Then one line in `crates/telos-cli/src/bind.rs` (`registry()`): add the generator to
`builtins` and remove its name from `PLANNED`.

### What a target is given

`Input` holds:

- `contract: &Contract`, the validated contract of the selected entries
  (`telos_bindgen::model`): `entries` in the contract's order, `effects`, `types` and
  `errors` by id (`BTreeMap`, sorted), each type a `Type` tree. Every entry in it is
  supported. The model is decoded from the JSON document, so a target depends on
  `telos-bindgen` and `serde` only, never on the checker or runtime crates.
- `program: &Program`, the program's sources (entry first, by loader name), for targets
  that embed the script or locate it at run time.
- `options: &Options`, the `--option` settings, already checked against
  `Generator::options`; `Options::flag` parses `true`/`false`.

Useful helpers on the model: `Contract::entry(name)`,
`Contract::operation_owner(effect, op)` (the interface an included operation comes
from), `Param::written_alias(&contract)` (the alias the source wrote, for a nicer host
type name), `Entry::is_supported()`, and `Type`'s `Display` (Telos syntax, for
comments and messages).

### What a target returns

`Bindings`: files by path relative to `DIR`, added with `Bindings::add(path, text)`. A
path is `/`-separated, relative, without `.` or `..` segments, backslashes or `:`, and
not the manifest's name; a path may not also be a directory of another. `add` refuses
others, so a target cannot write outside `DIR`.

### The rules a target keeps

1. **Pure and deterministic.** Read nothing, run nothing, write nothing; the same
   `Input` gives the same bytes. The framework writes the files. Iterate the contract's
   maps in their (sorted) order and entries in contract order.
2. **No placeholders.** A shape the target cannot express yet is
   `GenerateError::Unsupported { what, reason }` (exit 69), never stub code that
   compiles and fails later. Returning no files is an error.
3. **Header.** Each generated file starts with `header(target, contract, comment)` in
   the language's line comment, so a reader sees where it came from and that it is not
   for hand edits.
4. **Names** follow `telos_bindgen::names` (below), so the outline shows the names
   every target uses.

The `outline` target (`crates/telos-bindgen/src/outline.rs`) is the worked example; its
output for the inventory fixture is recorded in
`crates/telos-bindgen/tests/fixtures/inventory.outline.md`.

## Naming and escaping

`telos_bindgen::names` gives every target the same host names for the same Telos
names, so a Rust host and a TypeScript host of one script read alike:

1. **Words.** A name splits into lowercase words at non-alphanumeric characters
   (`_ / @ - . '`) and at case changes: `restock_all`, `RestockAll`, `restockAll` all
   give `restock all`; `HTTPServer` gives `http server`; digits stay with the word
   before them (`utf8`).
2. **Case.** The target joins the words in its convention (`Case::Snake`, `Camel`,
   `Pascal`, `ScreamingSnake`, and `Kebab` for file names). Entries and operations are
   functions (`snake_case` in Rust, `camelCase` in TypeScript); effects, types, errors
   and constructors are `PascalCase`.
3. **Characters.** Anything but letters, digits and `_` becomes `_` (non-ASCII letters
   stay, both languages accept them); an empty name or one starting with a digit gets a
   leading `_`.
4. **Reserved words** (`RUST_RESERVED`, `TYPESCRIPT_RESERVED`) get a trailing `_`:
   `type` is `type_`, `self` is `self_`, `default` is `default_`. One rule for every
   target (Rust's `r#` cannot spell `self` or `crate`).
5. **Collisions** in one host scope go through a `Scope`: the first claim keeps its
   name, later ones get `_2`, `_3`, ..., in contract order.
6. **Other modules.** `DeclarationNames` names each declaration by its own name,
   qualified by its module's words only when another declaration in the contract has
   the same name: `Account@ledger` is `Account`, or `LedgerAccount` beside a local
   `Account`.
7. **Positional fields** are `_0`, `_1`, ... by position; named fields go through
   rules 2 to 4.

## Testing

```sh
cargo test -p telos-bindgen   # the model, names, manifest and overwrite rules
cargo test -p telos-cli       # the command, end to end, on the fixtures
cargo test -p telos-bindgen-rust   # the rust target: recorded output, compiled and run
```

The model is tested against two recorded contracts: the inventory fixture
(`crates/telos-cli/tests/fixtures/inventory/`, with generic and included effects, an
imported opaque type, aliases, errors and an unsupported entry) and the checkers example
(`crates/telos-cli/tests/fixtures/checkers.contract.json`). Both are re-recorded from
`telos inspect` with `TELOS_BLESS=1 cargo test -p telos-cli --test cli inspect`, and the
outline with `TELOS_BLESS=1 cargo test -p telos-bindgen --test output outline`. A new
target should bind both fixtures and compile (or type-check) what it writes.

The rust target records its output for both fixtures and for
`crates/telos-bindgen-rust/tests/fixtures/session.telos` (cleanup after a failed
request, a `Never` answer, a recursive and a generic union, a record result) as
`tests/fixtures/*.rs`; `tests/run.rs` compiles those files as modules and runs them
against their scripts, and `telos-cli`'s `bind_rust_*` test checks that the command
writes exactly those files. Re-record with
`TELOS_BLESS=1 cargo test -p telos-bindgen-rust --test generate`.
