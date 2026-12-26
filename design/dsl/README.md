# Actors and machines as libraries

An experiment: `actor` (pull request 205) and `machine` (spec §6.5) written as ordinary Telos, to see how far libraries get
without new syntax or macros. Nothing here is meant to be merged as it is.

- `machine.telos`: a machine is a state and a function from a state and a request to the next state and the answer.
- `actor.telos`: the same for something with a name, whose state is saved after each message. `memory.telos` runs actors in
  the program, and `durable.ts` as Durable Objects.
- `atm.telos`, `machines.telos` (tests) and `checkers.telos` are the machines of `examples/` and `test/lang/machines.telos`.
  `rooms.telos`, `actors.telos` (tests) and `seats.telos` are the actors of 205 and 206.
- `mistakes/`: what `telos check` says about the same mistakes in both.

```sh
telos test design/dsl/machines.telos
telos test design/dsl/actors.telos
bun design/dsl/durable.check.ts   # Durable Objects in the local workerd
```
