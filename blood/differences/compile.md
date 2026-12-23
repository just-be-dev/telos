# `telos compile`: what the port adds to Rust

Without `--standalone` the output is Rust's. The tests are in `cli/bundle_tests.blood` and `cli/macho_tests.blood`, and `tools/check_standalone.py` runs whole files.

## `--standalone`: a program as one executable file

    $ telos compile --standalone -o calc examples/cli/calc.telos
    $ ./calc sum 1 2 3
    6

The file is the runtime, `telos-standalone`, with the program's artifact at its end. It runs without `telos`, Node or the sources. `telos`
looks for `telos-standalone` in its own folder; build it with `blood build telos.standalone.main -o out/telos-standalone`. Without `--out` the
file is FILE without its extension.

- **`main`** takes the arguments, a `List<String>`, and returns the `Output` of `std/cli`: `{ code: Int, stdout: String, stderr: String }`.
  Anything else is refused (69; 64 when there is no `main`).
- **Effects.** A `main` that requires any is refused (69), and the message names them. A standalone file has no host to answer an effect, and
  one that quietly provided files or the network would undo what the requirement row promises. Effects handled inside `main` are fine.
- **A damaged file.** The file ends with the artifact's length and a mark, and the artifact has its version and checksum. A file that was
  cut or changed there, or whose artifact is of another version, says so and exits with 70 before anything runs. The runtime's own code has
  no checksum.
- **Status.** The program's own, and as for `telos run`: 4 when a defect ended it, 64 for an argument that is not UTF-8, 70 for an `Output`
  with an exit code outside 0 to 255, 74 when the output could not be written.
- **Where it runs.** Where `telos-standalone` does: on Linux a processor with AVX2 (Blood's default, x86-64-v3) and glibc 2.34 or newer. It reads
  itself through `/proc`.
- **On a Mac** the program lies before the executable's code signature, so that the signature covers it, and the file is signed again, ad hoc as
  Blood signs everything it builds (`cli/macho.blood`). `codesign --force --sign IDENTITY` can then replace that signature, and the program is still
  found. Checked on Linux only: files made from an arm64 runtime have the right layout and hashes, but no Mac has run or signed one yet. To try it,
  with Blood 0.0.19 on an Apple silicon Mac, in `blood/`:

      blood build telos.standalone.main -o out/telos-standalone
      blood build telos.compile.main -o out/compile
      out/compile --standalone -o out/calc ../examples/cli/calc.telos
      out/calc sum 1 2 3                                   # 6
      codesign --verify --strict --verbose=2 out/calc      # valid on disk, satisfies its Designated Requirement
      codesign --force --sign - out/calc                   # replacing existing signature
      codesign --verify --strict --verbose=2 out/calc      # the same two lines
      out/calc sum 1 2 3                                   # 6
