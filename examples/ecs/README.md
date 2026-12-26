# Fireworks over a dry meadow

A small entity component system written in Telos, and a page that uses it. Click the sky for a rocket. Its sparks set
the grass on fire, the fire spreads with the wind and throws embers, and rain puts it out.

```sh
mise run example:ecs         # writes dist/ecs/index.html, which opens without a server
mise run example:ecs:bench   # the speed table below
blood/out/telos test examples/ecs
```

| File | What |
| --- | --- |
| [ecs.telos](ecs.telos) | The library: entities, components and queries |
| [meadow.telos](meadow.telos) | The program: eleven components, eight systems, and what the page needs to draw |
| [ecs_test.telos](ecs_test.telos) | What both promise |
| [host/](host/) | The page. It draws dots on a canvas and says where someone clicked |
| [bench.telos](bench.telos), [bench.js](bench.js) | The same balls in Telos and in JavaScript |

## A system

An entity is an id, a component is any type, and a system is a function:

```telos nofmt (a part of meadow.telos)
fn drift() {
    update2(fn(Position(x, y), Velocity(dx, dy)) {
        Position(x + dx, y + dy)
    })
}
```

Nobody writes down what it touches. Telos infers it:

```telos nofmt (what the checker infers for drift)
fn drift() -> () requires { Reads<Position>, Writes<Position>, Reads<Velocity> }
```

`component` keeps one component and answers those effects for it, and `world` keeps the entities. A program is piped into
them:

```telos nofmt (a part of bench.telos)
balls(count, frames)
    <- component(position)
    <- component(velocity)
    <- component(falls)
    <- component(light)
    <- component(age)
    <- world
```

Their order doesn't matter, but `world` is last, since each component asks it for entities. Leave out the one for
`Velocity`, and the program doesn't check:

```text
error[requirements]: evening needs ecs.Writes, which its signature doesn't list
    help: write `requires { Stage, Writes<Velocity>, Reads<Velocity> }`, or handle Writes inside evening
```

What isn't an entity is an ordinary effect: the wind, chance, the canvas, and in the tests the time a step takes. A test
answers `Stage` itself and gets the same evening every time, without a browser.

Three things to know when you write one:

- Make each component a type with a constructor, such as `type Falls = Falls(Int)`. Two records with the same fields are
  the same type, so they'd share a store.
- An id has the slot of its entity and how often that slot was used, so an old id never reaches a new entity.
- A step may spawn, despawn and write. The query sees the entities that were there when it started, and doesn't bring
  back what the step took away.

## Which systems could run at the same time

`telos inspect` lists the effects of a function with their types, so a tool can compare what two systems read and write.
It needs `Reads` and `Writes` to be two effects. In the meadow, `grow` can run next to `drift`, `fall` or `blow`, and no
other two can: most of them write `Velocity`, or spawn and despawn. A Telos program can't ask for the effects of a
function that it holds, so a scheduler inside the library isn't possible. This one runs the systems in the order you call
them.

## How fast it is

A frame of `bench.telos`: five systems, whole numbers, no drawing. Measured on one core of a cloud machine with Node 24.

| Balls | Telos as JavaScript | Telos natively | JavaScript objects | Typed arrays |
| ---: | ---: | ---: | ---: | ---: |
| 1,000 | 0.10 ms | 0.10 ms | 0.02 ms | 0.01 ms |
| 10,000 | 1.1 ms | 1.1 ms | 0.24 ms | 0.06 ms |
| 30,000 | 3.8 ms | 3.4 ms | 1.0 ms | 0.20 ms |
| 80,000 | 14.4 ms | 9.2 ms | 2.6 ms | 0.50 ms |

So a frame at 60 FPS has room for about 85,000 of them in JavaScript and 140,000 natively, before anything is drawn. With
`Float` fields it's about 60,000 and 23,000: compiled JavaScript puts every `Float` in an object of its own, and native
code leaves the arithmetic on them to the interpreter.

Lists edited in place make this possible. A list that only one binding holds is changed where it is, so a store is a few
lists and no copies. These are the other layouts I tried, with 10,000 entities and `Float` fields, in nanoseconds for one
entity in one system. The JavaScript column is from before #260 made arithmetic faster, so it's a bit high:

| Layout | JavaScript | Native |
| --- | ---: | ---: |
| An effect operation for each entity | 493 | 577 |
| A sparse set for each component (this one) | 80 | 245 |
| Lists that line up, as in tables of archetypes | 68 | 215 |
| One list with holes, everything filled | 109 | 296 |
| A list for each field | 57 | 118 |

Tables are a little faster to walk, but adding a component moves the entity to another table. Bevy offers both for that
reason. Asking for a whole list once and walking it is what matters most.

## What would make it better

- **`Float` in machine code.** The same system takes 20 ns with `Int` and 189 ns with `Float`.
- **`given` lists that spread.** The spec has `given { ..kept(position), ..kept(velocity) }`, where each `kept` is a list of
  its own. That would name the world first and read from the top. The compiler doesn't have the spread yet, and a named
  `impl` can't ask for a generic effect like `Store<T>`.
- **An effect that includes a generic one.** Then one `Has<T>` could stand for `Reads<T>` and `Writes<T>`.
- **Type arguments on a call.** `component<Position>()` would replace the `Kind` values.
