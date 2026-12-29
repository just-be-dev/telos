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
| [meadow.telos](meadow.telos) | The program: eleven components, thirteen systems, and what the page needs to draw |
| [ecs_test.telos](ecs_test.telos) | What both promise |
| [host/](host/) | The page. It draws dots on a canvas and says where someone clicked |
| [bench.telos](bench.telos), [bench.js](bench.js) | The same balls in Telos and in JavaScript |

## A system

An entity is an id, a component is any type, and a system is a function. It takes components and gives the new value of
the first:

```telos nofmt (a part of meadow.telos)
fn drift(Position(x, y), Velocity(dx, dy)) {
    Position(x + dx, y + dy)
}
```

`update(drift)` runs it on every entity that has both. A frame is a list of those:

```telos nofmt (a part of bench.telos)
update(blow)
update(fall)
update(drift)
```

A system that does more than that, like spawning or drawing, is a loop. Its pattern says which components it's about:

```telos nofmt (a part of meadow.telos)
for (grass, Burnt(left)) in query() {
    left <= 0 ? {
        Writes<Burnt>.Remove(grass)
    }
}
```

`grass` is the entity here: an entity counts as one of its own components, so ask for it where you need it.

Nobody writes down what either touches. Telos infers it:

```telos nofmt (what the checker infers for update(drift))
requires { Reads<Position>, Writes<Position>, Reads<Velocity> }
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

Four things to know when you write one:

- Make each component a type with a constructor, such as `type Falls = Falls(Int)`. Two records with the same fields are
  the same type, so they'd share a store.
- An id has the slot of its entity and how often that slot was used, so an old id never reaches a new entity.
- A step or the body of a loop may spawn, despawn and write. Both see the entities that were there when they started, and
  `update` doesn't bring back what the step took away.
- `update` and `query` go up to three components. Another number is one more `impl` in [ecs.telos](ecs.telos).

## Which systems could run at the same time

The types of a step say it: `hiss`, `drift`, `burn`, `heal` and `fade` in the meadow each write a component that none of the
others touch, so they could all run at once. For a loop, `telos inspect` lists the effects with their types, so a tool can
compare what two of them read and write. Most loops here spawn or despawn, so they have to take turns. The library does nothing
with this yet. It runs the systems in the order you call them.

## How fast it is

A frame of `bench.telos`: five systems, whole numbers, no drawing. Measured on one core of a cloud machine with Node 24.

| Balls | Telos as JavaScript | Telos natively | JavaScript objects | Typed arrays |
| ---: | ---: | ---: | ---: | ---: |
| 1,000 | 0.08 ms | 0.09 ms | 0.01 ms | 0.01 ms |
| 10,000 | 0.76 ms | 0.94 ms | 0.12 ms | 0.06 ms |
| 30,000 | 3.8 ms | 2.5 ms | 0.82 ms | 0.19 ms |
| 80,000 | 15 ms | 7.3 ms | 2.1 ms | 0.53 ms |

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
  its own. That would name the world first and read from the top. The compiler doesn't have the spread yet.
- **An effect that includes a generic one.** Then one `Has<T>` could stand for `Reads<T>` and `Writes<T>`.
- **Type arguments on a call.** `component<Position>()` would replace the `Kind` values.
