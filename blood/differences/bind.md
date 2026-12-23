# `telos bind`: where the port differs from Rust

`tools/parity_bind.py` compares the two and leaves out what is listed here; anything else it reports is a mistake. The tests are in
`bind/bind_tests.blood` and `bind/command_tests.blood`.

## Left out

- The target `rust` (telos-bindgen-rust and telos-host). `--target rust` is an unknown target (64), and `--list-targets` does not show it.
  With it went the reserved words and the case conventions only it used, and the program's sources in a target's input.

## Bugs of the Rust version, fixed here

| Program | Rust | Port | Test |
|---|---|---|---|
| A type with the name of an error or effect of its module (`type Log`, `effect Log`) | both are `Log_2` in TypeScript, a module that does not compile | `Log` and `Log_2` | "a type and an error or effect of one name have two host names" |
| A union that spreads another (`type More = \| ..Shape \| Star`), when no entry reaches `Shape` itself | internal error (70): the contract does not hold the constructor's owner | binds; the owner is only a name in the generated code | "a constructor may come from a union the contract does not hold" |
| An effect's row as a type argument (`requires Protocol<Store>`) | internal error (70) for the whole program | that entry has no host binding | "an effect's row as a type argument has no host value" |
| A fixed-width integer (`UInt8`) in an entry's interface | internal error (70): `fixed_int` is unknown | a `bigint`, whose range the runtime checks | "a fixed-width integer is a bigint whose range the runtime checks" |
| A type nested more than about 120 levels deep | internal error (70): the JSON reader's limit | binds | "a contract nests as deep as the program's types" |
| Empty standard input | internal error (70) | "the entry module has no functions to bind" (64), as for an empty file | `parity_bind.py arguments` |
| No `--entry`, and entries the target cannot bind though the contract can describe them (a function as result, an open record) | the whole program is refused (69) | they are skipped with a note and the rest is bound, as docs/telos-bind.md says; with `--entry`, or when nothing is left, 69 | `parity_bind.py programs`, against Rust binding the rest by name |
| A file named `m².telos`, `½.telos`: numbers no identifier may hold | names that do not parse in TypeScript | `_` in their place, as for any other character | "a module's name cannot break the outline's heading or the names of a module's interface" |
| A line break or control character in the file's name | ends the outline's heading | escaped as everywhere else | the same test |
| `--=x` | ends the flags, as `--` | an unknown flag | "a bad command line says what is wrong" |

## Not bugs

- Letters added to Unicode after version 16 have a case here and none in Rust 1.90, so they can split a name into words. Only a file's name can hold one.
- The usage text after an error lists the commands the port has.
- A document that is no contract is refused with other words than serde's. The command never reads one.
- Until the checker has the fixed-width integers, programs that use them are rejected before `bind` sees them.

## The same in both, and worth knowing

- An `effect-ts` bind of entries that use one generic effect at two instances is refused as a whole (69), also without `--entry`, as documented.
- A run stopped between its steps is finished by the next one without `--force`. If it stopped after removing the last file of a directory, the
  empty directory stays.
