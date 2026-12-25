# Moving crates/telos-check to Blood

Rust code lines below exclude blanks, comments and unit tests (17,180 in `src/`).

## Modules in dependency order

| Rust module                               | code lines | kind                                                            | Blood                                                   | state                |
| ----------------------------------------- | ---------- | --------------------------------------------------------------- | ------------------------------------------------------- | -------------------- |
| codes.rs                                  | 33         | data                                                            | codes.blood                                             | done                 |
| requirements.rs                           | 281        | algorithm over index arenas; `BTreeSet<String>` order is output | requirements.blood, names.blood                         | done, with its tests |
| lift.rs                                   | 1,144      | AST rewrite                                                     | lift, lift_expressions, install, visit .blood           | done                 |
| lift/rows.rs, lift/constructors.rs        | 644        | AST rewrite                                                     | lift_rows, lift_constructors .blood                     | done                 |
| checker/kinds.rs                          | 254        | walk                                                            | kinds.blood                                             | done                 |
| checker/mod.rs                            | 2,055      | state holding `&'p` AST references; SCCs                        | checker, resolve, effect_args, full_rows, groups .blood | done                 |
| types.rs, types/data.rs                   | 1,714      | algorithm; `Rc` tables; snapshot by clone                       | types, format, types_data .blood                        | done, with its tests |
| report.rs, interface.rs                   | 377        | data                                                            | report, interface .blood                                | done                 |
| checker/data.rs                           | 682        | walk + unification                                              | data.blood                                              | done                 |
| checker/coverage.rs                       | 485        | pure algorithm over `Vec<Vec<&Pattern>>`                        | coverage.blood                                          | done                 |
| checker/pattern.rs                        | 608        | walk + unification                                              | pattern, request .blood                                 | done                 |
| checker/complete.rs, rows.rs              | 395        | trial unification; callbacks taking `&mut Self`                 | complete.blood                                          | done                 |
| checker/body.rs                           | 700        | walk                                                            | body.blood                                              | done                 |
| checker/expr.rs                           | 2,369      | the centre; `&'p` AST + `&mut self` everywhere                  | expr, call, request, provision_check .blood             | done                 |
| capture/*                                 | 1,797      | separate walk; `Rc<Callable>`, a stored `dyn Fn`                | capture, capture_task, capture_value .blood             | done                 |
| checker/canonical.rs                      | 1,885      | typed evidence search, decided per group                        | canonical, evidence, evidence_types .blood              | done                 |
| checker/conditional.rs, members.rs        | 802        | member rows: re-check to a fixed point, AST rewrite             | conditional, members .blood                             | done                 |
| checker/task.rs, wait.rs                  | 254        | walk                                                            | task.blood                                              | done                 |
| labels.rs, provisions.rs, gate.rs, lib.rs | 340        | elaboration of the program                                      | labels, provisions, provision_check, pipeline .blood    | done                 |
| checker/export.rs, compile.rs             | 340        | signatures and interfaces; the checked program                  | export, compile .blood                                  | done                 |

## What was expected to resist, and how it maps

- **`&'p` into the AST held in checker state.** A Blood struct may hold `view ast.Program`, but then
  no call may take `mut` of that struct together with a node of the tree (see NOTES-checker.md).
  State holds declaration indices or owned copies; nodes are passed as separate read parameters.
- **`&mut self` with a borrowed `Ty`.** `Store.prune` returns an owned type, as in Rust, so matching on
  it leaves the store free. No arena of type handles was needed.
- **BTreeMap/BTreeSet order.** `std.Map` keeps insertion order. Sorted `Vec`s replace the sets whose
  order is printed (error rows, requirement rows, record fields).
- **Rc.** The declaration tables were shared only to make snapshots cheap: `Store.trial` leaves them out. `Rc<Callable>` became an index into an arena, and `Rc::ptr_eq` index equality.
- **Closures over `&mut Self`** (`scoped_req(|c| ..)`, `at_site(.., |c| ..)`): opened by hand into
  enter/leave pairs.
