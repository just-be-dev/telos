# Telos UI prototype

A small UI library written in Telos (`lib/ui/telos/ui.telos`) and a task list demo
built with it (`lib/ui/telos/tasks.telos` and `lib/ui/telos/tasks/`). Components, state,
event handlers and messages are all Telos. The host (TypeScript with Effect) draws
trees and reports DOM events. Nothing else crosses the boundary.

This is a prototype. It is not linked from the site or the REPL, and nothing here
is published.

```sh
mise run ui:serve     # build dist/ui and serve it on http://127.0.0.1:4180/
mise run ui:e2e       # build, then drive the demo in headless Chromium (CHROME=path to override)
npx vitest run test/ui-tasks.test.ts   # the demo through a headless Dom port (part of mise run test:js)
npx vitest run test/ui-components.test.ts   # independent children and cancellation
npx vitest run test/ui-pages.test.ts   # pages as HTML
npx vitest run test/ui-islands.test.ts   # islands, in Chrome too if there is one (CHROME names it)
blood/out/telos check lib/ui/telos/tasks.telos   # check the whole module graph
```

## Layout

| Path                            | What                                                                      |
| ------------------------------- | ------------------------------------------------------------------------- |
| `telos/ui.telos`                | The library: views, handlers, `Step`, child wiring, the `Dom` effect, `mount` |
| `telos/component.telos`         | Independent instances with private state and local delivery                |
| `telos/independent.telos`       | A headless example with two counters and the existing task composer        |
| `telos/component_test.telos`    | Lifecycle probes used by `test/ui-components.test.ts`                      |
| `telos/tasks.telos`             | The root component (`TaskList`) and `main`                                |
| `telos/tasks/composer.telos`    | `TaskComposer`: a child with its own Model, reports `Submitted`           |
| `telos/tasks/task_row.telos`    | `TaskRow`: a keyed child per task, with in-place editing                  |
| `telos/tasks/filter_bar.telos`  | `FilterBar`: a stateless view function                                    |
| `telos/tasks/task.telos`        | The domain: `Task`, `Filter`, `shows` with its case-insensitive search    |
| `host/protocol.ts`              | Schemas for what crosses `Dom`, and Telos values to plain data            |
| `host/mount.ts`                 | `mount(program, entry, port)`: answers `Dom` with a `DomPort`             |
| `host/nodes.ts`                 | What may be drawn, for the browser and for a server                       |
| `host/renderer.ts`              | The browser port: keyed reconciliation, delegated events                 |
| `host/html.ts`                  | A page as HTML (`telos-js/ui`)                                            |
| `host/build.ts`, `decoders.ts`  | Compiles the islands of a site for the browser (`telos-js/ui/build`)      |
| `host/islands.ts`, `wake.ts`    | What wakes an island in the browser                                       |
| `host/main.ts`                  | Browser entry: fetch and check the runtime, link the modules, mount       |
| `host/testing.ts`               | A headless `DomPort` for tests (`Page`)                                   |
| `build.ts`, `serve.ts`, `e2e.ts`| Bundle, loopback server, browser smoke test                               |

## The model

A component is a Model type, a message type, an event type (what it reports to its
parent), and pure functions:

```telos nofmt (signatures only)
pub fn init(...) -> Model
pub fn update(model: Model, message: Message, ...props) -> Step<Model, Event>
pub fn view<M>(model: Model, ...props, send: fn(Message) -> M) -> Unit requires ui.View<M>
```

- **Views are written in an embedded DSL** (the style of spec §11). An element
  function takes a body, and each statement in the body adds an attribute, a handler
  or a child to the nearest enclosing element:

  ```telos
  ui.li {
      ui.key(domain.key_of(task))
      ui.class(task.done ? "task done" ?? "task")
      ui.input {
          ui.attr("type", "checkbox")
          ui.checked(task.done)
          ui.on_toggle fn(done) {
              send(ToggledDone(done))
          }
      }
      ui.button {
          ui.on_click(send(ClickedRemove))
          ui.text("Delete")
      }
  }
  ```

  The bodies are trailing closures (spec §3.1.1): `ui.li { ... }` is
  `ui.li(fn { ... })`, and `ui.on_toggle fn(done) { ... }` is
  `ui.on_toggle(fn(done) { ... })`. The root view (`tasks.telos`) is written this
  way; the child components still spell out `fn { ... }`, which means the same.

  The statements are requests of the `View<M>` effect. Each element installs a
  handler (`building`) that collects its own body's requests into an `Element<M>`, so
  ordinary control flow and function calls work in a view. Write
  `ui.text("Saving") ?> saving` or `saving ? ui.text("Saving")` for an optional
  child. Both test the condition before issuing a child request. A false
  condition adds no node. Use `for` for lists and `match` for several branches.
  `ui.build(body)` runs a view and returns the value it drew, a `Node<M>` tree.
  A repeated attribute replaces the earlier one, so `ui.attr("type", "submit")`
  overrides `ui.button`'s default `type="button"`.
- **Views are still values.** `View<M>` never reaches the host: `mount` runs the view
  with `ui.build` and lowers the `Node<M>` it returns. The program needs only `Dom`
  from the host (checked in the tests).
- **Handlers are typed.** `on_click(m: M)`, `on_input(fn(String) -> M)`,
  `on_toggle(fn(Bool) -> M)`, `on_key(fn(String) -> M?)` (return `None` to ignore a
  key), `on_submit`, `on_blur`, or `on(event, fn(Event) -> M?)`. A handler with the
  wrong message type makes the program fail to check when it loads. The error
  is at the call that is wrong.
- **Children are embedded by mapping their messages.** A child's `view` takes
  `send: fn(ChildMessage) -> M`. The parent passes a constructor of its own message
  type (`composer.view(model.composer, SentComposer)`) or a closure that adds a key
  (`fn(m) { SentRow(key, m) }`).
- **`update` returns a `Step`**: the next Model, the events for the parent, and
  `Command`s for the host (`ui.set(model) |> ui.emit(Toggled(done)) |> ui.focus("id")`).
- **Parents handle child events in `update`.** `ui.adopt(child_step, parent_model, on_event)`
  keeps the child's commands and folds its events into the parent's step, in order.
- **Keyed children** (`List<Child<S>>`): `ui.keep(children, keys, init)` keeps exactly
  the listed keys, reusing existing Models. `ui.forward(children, key, update)` steps
  one child. `ui.child(children, key)` reads one. A row hidden by a filter keeps its
  Model (try it: start editing a title, switch to Done, back to All).
- **`ui.key(name)`** tells the renderer which DOM element a node is, so focus and the
  caret survive reordering and removal of siblings.

`ui.mount(init, update, view)` runs the root: render, perform commands, wait for an
event, dispatch it to a message, update, repeat.

### State that is only a value

A component whose next state is known at the event needs no message type and no `update`. With `ui.local` a handler gives the
next state itself:

```telos
import ui

fn main() {
    ui.local(0) fn(count) {
        ui.button {
            ui.on_click(count + 1)
            ui.text("{count} likes")
        }
    }
}
```

Reach for `ui.mount` once an event has a rule to it (a blank title is refused), or a parent wants to know.

## Pages

The same views draw a whole page on a server. A page sends no messages, so its body is a `View<Never>` and a handler in it is a
type error:

```telos nofmt (part of a program)
fn home(posts: List<Post>) -> String requires ui.Page {
    ui.page({ title: "Notes", description: "", language: "en", styles: ["/style.css"] }) {
        ui.h1 {
            ui.text("Notes")
        }
        for post in posts {
            ui.link("/posts/{post.slug}") {
                ui.text(post.title)
            }
        }
    }
}
```

```ts
import { pages } from "telos-js/ui";

const html = await program.run("home", [posts], pages());
```

The host prints it, by the same list of tags and attributes as the browser's renderer, and escapes all text. A tree with
anything else in it is refused, and nothing of the page is sent. `ui.link(to)` and `ui.image(source, shows)` take a path or an
address for `http`, `https`, `mailto` or `tel`. Any other address, say `javascript:` in what a visitor wrote, is left out and the
rest is drawn.

## Islands

An island is a component in a page that comes alive in the browser. The rest of the page stays HTML, and only the islands bring
code. [`examples/islands`](../../examples/islands/README.md) is a small site with three.

An island is a file in `islands/`. Its `main` takes what it starts with:

```telos nofmt (the file islands/likes.telos)
import ui

pub fn main(likes: Int) {
    ui.local(likes) fn(count) {
        ui.button {
            ui.on_click(count + 1)
            ui.text("{count} likes")
        }
    }
}
```

The page imports it and says where it goes:

```telos nofmt (part of a program)
import islands/likes

ui.island("likes", likes.main, post.likes)
```

The server runs `main` up to its first wait and puts what it drew in the page, so there's something to read before any code comes,
or if none ever does. The browser calls `main` again with the same value and goes on from the elements that are there. That value
travels as JSON, so it has to be data: the checker asks for a [`Codec`](../std/README.md), and the build refuses a function.
Whoever gets the page can read it.

`buildIslands` compiles them, and `pages` needs what it gives back to find them:

```ts
import { buildIslands, uiModules } from "telos-js/ui/build";

await buildIslands("site", { out: "site/public/islands" }); // also writes site/islands.telos.js
```

```ts
import { pages } from "telos-js/ui";
import { manifest } from "./islands.telos.js";

const html = await program.run("home", [posts], pages(manifest));
```

It runs `bun build`. The islands are one program, checked together, and each gets a file with what only it uses. What they share
is in a file of its own. The names have a hash in them, so they can be cached for good.

### When an island loads

`ui.island` loads the code of an island once it's within 200 pixels of what the visitor sees. `ui.island_when(load, ...)` takes
another moment:

| `load` | The code comes | For |
| --- | --- | --- |
| `Now` | with the page | what most visitors use at once |
| `Seen` | when it's nearly in view | nearly everything |
| `Used` | when someone points at it, focuses it or clicks | what few visitors touch |

What a visitor does before the code is there isn't lost, whichever it is: clicks, a sent form and what they typed reach the
program in order once it runs.

Here is what each costs on a slow phone (1.6 Mbit/s, 150 ms away, a processor 4 times slower), for a page with a button and a form:

| | `Now` | `Seen` | `Used` |
| --- | --- | --- | --- |
| Loaded for a visitor who touches nothing, islands in view | 41 KB | 41 KB | 3 KB |
| The same, islands further down | 41 KB | 3 KB | 3 KB |
| From a tap to the answer, one second after the page | 8 ms | 12 ms | 375 ms |
| From a tap to the answer, right after scrolling to it | 17 ms | 415 ms | 396 ms |

### What it weighs

Minified and gzipped, for the example. A page has the first two rows only if there's an island on it:

| | KB |
| --- | --- |
| What wakes them | 0.6 |
| What they share: the Telos runtime, `ui`, the renderer | 30.7 |
| `likes`, a button that counts | 1.4 |
| `choose`, a list with a filter | 3.3 |
| `comments`, a form with rules | 4.9 |

### Limits

- The browser answers only `Dom`. An island that needs another effect is refused when it's built, so it can't ask a server for
  anything yet.
- Two islands can't talk to each other, and one can't have another in it.
- The name in `ui.island("likes", ...)` is a string, and a wrong one is an error when the page is drawn.
- Tried in Chromium only.

## Children with private state

The task list above keeps child models in its root. A second example,
[`independent.telos`](telos/independent.telos), uses the same views and host
protocol with a different ownership model. Try the headless test above or run
`blood/out/telos check lib/ui/telos/independent.telos`. The browser still serves
the task list.

The root installs an ordinary `component.MemoryRegistry` implementation with
`given`. The `Registry` effect declares operations to allocate a generation
and look up, store, or remove entries by slot. Its implementation owns the
mutable registry; no handler implicitly intercepts variable access.

`component.create(slot, initial, update, view, report)` registers a child.
`component.create_with_cleanup` additionally takes a cleanup callback.
`component.snapshot(slot)` builds the current `Node<Action>`. A handler
constructs a delayed `Run` closure holding an immutable model snapshot.
Running it checks the slot's generation and revision, applies the child's
typed message, explicitly stores the next snapshot, and delivers the
resulting events to `report` in order. The parent sees a published count or
submitted title, not counter clicks or draft edits. The only host capability
is still `Dom@ui`.

Call `component.disconnect(slot)` on removal. It removes the entry before
calling cleanup once. A disconnected slot draws nothing; saved actions from
a removed, replaced, or superseded revision do nothing. If a report removes
or replaces the instance, remaining reports and commands are dropped.
`component.mount(release, draw)` runs `release` through `bracket` when the
loop exits, including host cancellation. The example explicitly disconnects
its live slots there.

This prototype redraws the whole tree. Each frame, here and in `ui.mount`, gets
fresh listener numbers, so queued events from *any* earlier frame are ignored,
even for an unchanged child. Lifetimes are explicit. There is no automatic
reconciliation of component instances by key. The only command is synchronous
`Focus`. A future asynchronous command or subscription would need its own
task scope and cancellation followed by a join (§11.2).

## The host boundary

```telos
pub effect Dom =
    | Render(nodes: List<HostNode>) -> Unit
    | Next -> DomEvent
    | Perform(command: Command) -> Unit
```

`render` lowers a `Node<M>` to `HostNode`s, which hold no functions. Each handler
becomes a number (its position in a list that stays inside Telos), and the host sends
that number back in `DomEvent`. The host never sees a closure or a message.
A number outside the current range and a key the handler ignores do nothing.
A render never uses the numbers of an earlier one again. The program
links with `Dom@ui` as its only capability (checked in the tests).

On the TypeScript side, `mount(program, entry, port)` (`host/mount.ts`) answers the
three operations with an Effect `DomPort`. Trees and commands are decoded with Schema
before the port sees them, and a malformed tree fails the run with
`HostProtocolError`. The browser port (`host/renderer.ts`):

- **renders safely.** Text becomes `Text` nodes and is never parsed. Only listed tags,
  attributes (plus `aria-*`) and events are drawn: no `script`, no `on*`, no `style`.
  Any other tree is refused whole (`UnsafeTree`) before the document changes. An
  address that isn't a path or for one of a few schemes is left out.
- **reconciles by key, then by position and tag.** `value` and `checked` are written
  only when they differ, so typing is never interrupted.
- **delegates events.** There is one capture listener per event type on the root.
  The nearest drawn element with a handler for the type answers. `submit` and
  `Escape` have their default prevented.

## Accessibility

The demo has one `h1` and a `main` landmark. Every input has a `label` (the edit
field's label is visually hidden) and every icon-free button has text or an
`aria-label` that names its task ("Delete “Ship it”"). The state filters are a
labelled `group` of `aria-pressed` toggle buttons with counts. The new-task field
gets `aria-invalid` and `aria-describedby` when its title is blank. Changes are
announced in a `role="status"` region.

Focus is managed from `update` with `ui.focus(id)`:
- after adding a task, focus stays in the new-task field;
- Edit moves focus into the title field;
- Escape and Save return it to that row's Edit button;
- Delete moves it to the new-task field.

Everything works from the keyboard: Enter submits, Escape cancels, and Tab order is
document order. `test/ui-tasks.test.ts` checks the labels, and `lib/ui/e2e.ts` checks
focus with real key events.

Not covered: no automated axe-style audit, no live announcement of filter results,
and nothing about reduced motion (there is no motion).

## Correspondence to Effect UI

| `@effect/ui`                                           | Here                                                                                 |
| ------------------------------------------------------ | ------------------------------------------------------------------------------------ |
| `Component.define({ props, model, message, events })`  | A module with a Model, message and event type; props are `update`/`view` arguments    |
| `init`, `update`, `view` (pure)                        | The same, as plain Telos functions                                                   |
| `$.set`, `$.emit`, `$.run(command)`                    | `ui.set`, `ui.emit`, `ui.command` / `ui.focus` on a `Step`                          |
| `h.el("li").on("click", Msg()).children(...)`          | `ui.li { ui.on_click(Msg) ... }`: statements answered by the `View<M>` effect      |
| Children called in the view with `{ key, props }`      | The parent holds child Models (`keep`/`forward`/`adopt`) and calls the child's `view` |
| `events` reported to the parent                        | `Step.events`, folded by `ui.adopt`                                                  |
| Schemas for messages and Models                        | Telos types, checked when the program loads; Schema only at the host boundary        |
| `Mount` + `BrowserHost`                                | `ui.mount` + the `Dom` effect, answered by `host/mount.ts` and the Renderer           |
| `@effect/ui/testing`                                   | `host/testing.ts` (`Page`): fire events, read trees and commands, without a DOM       |
| `Command.Service` run in the instance's Scope          | Only `Focus`, performed by the host after the render                                 |
| `Subscription`, `Query`, `Router`, `Head`              | Not built                                                                            |

The task list uses one Model field or `List<Child<S>>` and a message case per
kind of child. The [independent example](#children-with-private-state) keeps
those types inside each instance and leaves its lifetime to the caller.

## Language notes

The prototype needed no runtime or language changes. It ran into the following
(repros are minimal files that reproduce with `blood/out/telos run`):

1. **A closure pipe body can lose its handler (a bug).** `body <- f()` should mean
   `f(fn { body })` (spec §3.2.3), and the views would read best as
   `{ ... } <- ui.li()`. But a `<-` body inside a conditional or `for` that is itself inside
   another `<-` body fails at run time with "Unhandled operation". In the repro below
   this happens when the inner body makes three requests through a generic helper.
   With two, or with `Build.Add` called directly, it works, and writing `fn { ... }`
   works too, as does a trailing closure (`el() { ... }`, spec §3.1.1), whose
   closure and call get distinct spans. The views use those for that reason. Repro (prints 1 with
   `el(fn { ... })` in place of the inner `<-`):

   ```telos
   effect Build<M> =
       | Add(node: Int) -> Unit
       | Built -> List<Int>
   impl Collecting<M> for Build<M> {
       mut out: List<Int> = []
       Add(n) => {
           out = [..out, n]
       }
       Built => out
   }
   fn group<M>(body: fn() -> Unit requires Build<M>) -> List<Int> {
       {
           body()
           Build.Built
       } given Collecting
   }
   fn el<M>(body: fn() -> Unit requires Build<M>) -> Unit requires Build<M> {
       Build.Add(List.length(group(body)))
   }
   fn add<M>(n: Int) -> Unit requires Build<M> {
       Build.Add(n)
   }
   fn main() -> Int {
       let out = group(fn -> Unit requires Build<Int> {
           {
               Build.Add(0)
               true ? {
                   {
                       add(1)
                       add(2)
                       add(3)
                   } <- el()
               }
           } <- el()
       })
       List.length(out)
   }
   ```

   The parser gives the generated closure and its call the same span, the `<-`
   operator's (`lower_pipe` in `blood/syntax/expressions.blood`). That may be
   the cause, but I have not confirmed it.
2. **A view's escaping closures cannot capture local mutable bindings** (§5.2). Copy it
   into a `let` first, as `ui.mount` does with the model.

Capabilities that would make the library closer to Effect UI:

- **Keyed instance management** would let a view declare children by key and
  props. The independent example can already hold heterogeneous children
  through closures, but the caller still creates and disconnects each one.
- **`ui.map` over `Node<M>`** (Elm's `Html.map`). Nothing stops it, it isn't written.
- **Closure pipes in views** need (1) fixed. Trailing closures (`ui.li { ... }`)
  already give views that shape. A custom grammar (spec §11 defers these) could go further,
  toward JSX-like markup.
- **Host commands with answers.** A `Command` today returns nothing to `update`. A
  `Dom.Perform` that answers with a message, or update running Telos effects directly
  and returning their results as messages, would cover fetches and timers
  (`Subscription`).
- **Preemption or a step budget.** The demo runs the runtime on the page's thread,
  as `Program.run` is synchronous between host requests. A long `update` blocks the
  page. The REPL moves the runtime to a worker for this reason; the same would work
  here, with the renderer staying on the page.

## Limits of the prototype

- Each event renders the whole tree and reconciles it. There is no memoization or
  per-component re-render. That is fast enough for a list of dozens of tasks; no one
  has measured more.
- Every element runs its body under its own `View` handler, so building a view
  costs one handler installation per element plus one request per attribute,
  handler and child. Nobody has measured what that costs.
- The renderer allows a fixed set of tags, attributes and events (see
  `host/nodes.ts`). Adding one means adding it there.
- State is not persisted; a reload starts from the seeded tasks.
- The page CSP allows `'wasm-unsafe-eval'` and `connect-src 'self'` because the
  runtime runs on the page, not in a worker.
