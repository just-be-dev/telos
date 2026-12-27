# A game engine scripted with Telos

The engine, in `host/`, is written in Blood and owns the data: an array of positions and one of
velocities. The rules are in `rules.telos`. The engine calls `drift` for every entity and `bounce`
once a tick, which asks it for what it needs through the `World` effect.

```sh
examples/engine/run.sh              # builds it in target/engine and plays four ticks
examples/engine/run.sh other.telos  # with your own rules
examples/engine/run.sh other.telos 60  # for a minute, while you change them
```

In the last one, save a change and the next tick goes by it. If it has an error, you see where, and the old rules go on.

`host/script/` is generated from the rules
([`telos bind --target blood`](../../docs/telos-bind.md#blood)): `Position` and `Velocity` as Blood
structs, `World` as a service, and a typed function for each rule. `mise run bind:examples` makes it
again after `rules.telos` changes. A script that no longer fits is refused when it's loaded, with
what changed.
