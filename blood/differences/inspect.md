# `telos inspect`: what the port adds to Rust

Without `--host` the output is Rust's. The tests are in `cli/hosts_tests.blood`.

## `--host NAME=EFFECT,EFFECT,...`

Give it once for each host. In place of the JSON contract, it prints where each entry can run:

    $ telos inspect --host page=Dom,Clock --host worker=Visits,Clock app.telos
    banner   nowhere: page has no Visits, worker has no Dom
    clock    page
    count    worker

- **Entries** are those of the contract: every function of the file, or each `--entry NAME`. A helper that only runs below a handler
  needs that handler's effect and fits no host, so a check in CI should name its entries. A function no host can call, because it takes
  a function for example, is skipped with a note, as `telos bind` does; asked for by name it is refused (69).
- **The status** is 1 when an entry fits no host.
- **Effects** are named as for `--grant`: `Log` for the program's own, `util/words.Log`, `words.Log` or `Log@util/words` for an
  imported one. One the program does not declare in any module is a note and not an error, because one list of hosts may serve several
  programs. A name that leaves a choice, or lacks its module, is an error (64).
- **`NAME=`** is a host that provides nothing.
- **An effect is one label.** With `effect Browser = ..Dom | ..Clock`, a host with `Dom` and `Clock` does not provide `Browser`. A host fits
  exactly when `embed.Program.start`, granted its effects, finds none missing.
- **Hosts are flags only.** A script or a task keeps a long list, and a file format can be added if one is missed.
