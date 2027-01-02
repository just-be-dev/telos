# Telos UI prototype

A small UI library written in Telos (`lib/ui/telos/ui.telos`) and a task list demo
built with it (`lib/ui/telos/tasks.telos` and `lib/ui/telos/tasks/`). Components, state,
event handlers and messages are all Telos. The host (TypeScript with Effect) draws
trees and reports DOM events. Nothing else crosses the boundary.

This is a prototype, and it isn't published as a package. The UI lessons of the
[language tour](../../site/tour/ui.ts) teach it on the site, where their programs run in a
[live view](../../site/tour/live/protocol.ts) beside the code. The task list isn't on the site, and the REPL can't
import `ui`.

```sh
mise run ui:serve     # build dist/ui and serve it on http://127.0.0.1:4180/
mise run ui:e2e       # build, then drive the demo in headless Chromium (CHROME=path to override)
npx vitest run test/ui-tasks.test.ts   # the demo through a headless Dom port (part of mise run test:js)
npx vitest run test/ui-components.test.ts   # independent children and cancellation
npx vitest run test/ui-work.test.ts   # work beside the view
npx vitest run test/ui-explore.test.ts   # trying everything in a component
npx vitest run test/ui-pages.test.ts   # pages as HTML
npx vitest run test/ui-renderer.test.ts   # what the renderer does to the focus, if there is a Chrome
npx vitest run test/tour-live.test.ts   # the lessons of the tour, in Chrome too if there is one
npx vitest run test/ui-islands.test.ts   # islands, in Chrome too if there is one (CHROME names it)
blood/out/telos check lib/ui/telos/tasks.telos   # check the whole module graph
```

## Layout

| Path                            | What                                                                      |
| ------------------------------- | ------------------------------------------------------------------------- |
| `telos/ui.telos`                | The library: views, handlers, `Step`, child wiring, the `Dom` effect, `mount` |
| `telos/ui/explore.telos`        | Tries everything that can be done in a component                          |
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
pub fn view(model: Model, ...props) -> Unit requires ui.View<Message>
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
          ui.on_toggle(ToggledDone)
      }
      ui.button {
          ui.on_click(ClickedRemove)
          ui.text("Delete")
      }
  }
  ```

  The bodies are trailing closures (spec §3.1.1): `ui.li { ... }` is
  `ui.li(fn { ... })`, and `ui.on_key |key| { ... }` is
  `ui.on_key(fn(key) { ... })`. The root view (`tasks.telos`) is written this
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
  `on_toggle(fn(Bool) -> M)`, `on_choose(fn(String) -> M)`, `on_key(fn(String) -> M?)` (return `None` to ignore a
  key), `on_submit`, `on_blur`, or `on(event, fn(Event) -> M?)`. A handler with the
  wrong message type makes the program fail to check when it loads. The error
  is at the call that is wrong.
- **A child only knows its own messages.** The parent draws it with `ui.embed`, which
  makes each of them one of the parent's. `SentRow(key, _)` adds the key of the row:

  ```telos nofmt (part of a view)
  ui.embed(SentComposer) { composer.view(model.composer) }
  ui.embed(SentRow(key, _)) { task_row.view(row, task) }
  ```

  A view without messages of its own, like `filter_bar.view`, can take what its controls send as arguments instead.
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

### Fields and dialogs

What a field shows is in the model: `ui.value` for an `input`, a `textarea` and a `select`, and `ui.checked` for a checkbox and
a radio button. `on_choose` gives the value of what somebody chose. It goes on the `select`, or once around the radio buttons:

```telos nofmt (part of a view)
ui.select {
    ui.value(attempt.people)
    ui.on_choose(ChosePeople)
    ui.option("1", "Only me")
    ui.option("2", "Two of us")
}
ui.fieldset {
    ui.on_choose(ChoseAgain)
    ui.legend {
        ui.text("Would you make it again?")
    }
    again("yes", "Yes", attempt)
    again("no", "No", attempt)
}
```

A dialog is open for as long as the view draws it, so there's nothing to open or close:

```telos nofmt (part of a view)
ui.dialog(.Closed) {
    ui.aria("labelledby", "title")
    form(attempt)
} ?> model.asking
```

It's the browser's own `<dialog>`: the rest of the page can't be used meanwhile, the focus goes in and stays in, and it returns
to where it was when the dialog goes. Escape, and the back button of an Android phone, send the message, here `Closed`. The dialog goes
once `update` leaves it out. `ui.attr("closedby", "any")` has a click next to it do the same, in the browsers that know that.
[islands/attempt.telos](../../examples/islands/islands/attempt.telos) has both.

### State that is only a value

A component whose next state is known at the event needs no message type and no `update`. With `ui.local` a handler gives the
next state itself:

```telos
import ui

fn main() {
    ui.local(0) |count| {
        ui.button {
            ui.on_click(count + 1)
            ui.text("{count} likes")
        }
    }
}
```

Reach for `ui.mount` once an event has a rule to it (a blank title is refused), or a parent wants to know.

### Work that takes a while

`update` is a function of the model and a message, so it can't ask a server for something itself. It emits an event that says
what it wants, as a child does for its parent. The root of a component has no parent, and `ui.mount_with` takes one more function
for its events. That one may need any effect. It runs in a task of its own and gives the message that `update` gets once it's
done:

```telos
import ui
import ui {Replace, Step, View, Work}

effect Prices =
    | Of(name: String) -> Int

type Model = { name: String, price: Int? }

type Message =
    | Typed(String)
    | Found(Int)

type Job =
    | Ask(String)

fn update(model: Model, message: Message) -> Step<Model, Work<Job>> {
    match message {
        Typed(name) => ui.set({ name, price: None }) |> ui.emit(Replace("price", Ask(name)))
        Found(price) => ui.set({ ..model, price: Some(price) })
    }
}

fn work(job: Job) -> Message requires Prices {
    match job {
        Ask(name) => Found(Prices.Of(name))
    }
}

fn view(model: Model) -> Unit requires View<Message> {
    ui.input {
        ui.value(model.name)
        ui.on_input(Typed)
    }
    ui.text(match model.price {
        Some(price) => "{price}"
        None => "Looking"
    })
}

fn main() {
    ui.mount_with(ui.set({ name: "", price: None }), update, view, work)
}
```

The component goes on meanwhile. An event also says what happens to the work before it:

| | |
| --- | --- |
| `Start(job)` | does it at once, whatever else is under way |
| `Replace(key, job)` | stops what has this key and does this one instead, as for a search while somebody types |
| `Queue(key, job)` | starts it after earlier jobs with this key finish in this component |
| `Stop(key)` | stops everything with this key, also what is still in the queue |

Above, each letter stops the question that the one before it asked, so `Found` is always the price of what's in the field.

**What is stopped gives no message.** That holds even if it was done at that moment, and `update` just hadn't heard of it yet. It
ends where it waits. What it holds with `bracket` is released, and only then the next one with its key starts, so two of them
never overlap. All of it stops when the component goes, like an island that is taken out of its page.

**Its requests are cut off too.** A handler that takes one more parameter than its operation has gets `{ signal }` there, and
`signal` is aborted once nobody wants the answer. `fetchWire` gives it to `fetch`.

An error has to become a message too, because `work` gives a `Message` and nothing else. And a test needs no server: what
`update` asks for is in the `events` of the step that it gives.

### Trying everything

`ui/explore` does what somebody could do in a component, in every order, and looks for a model that breaks a rule. It goes by the
view: what's drawn says what can be clicked, typed and sent.

```telos
import std/test {TestsFailed, expect, run, suite, test}
import ui
import ui {Step, View}
import ui/explore

type Message =
    | Added
    | Removed

fn update(count: Int, message: Message) -> Step<Int, Never> {
    match message {
        Added => ui.set(count + 1)
        Removed => ui.set(count - 1)
    }
}

fn view(count: Int) -> Unit requires View<Message> {
    ui.button {
        ui.on_click(.Added)
        ui.text("More")
    }
    ui.button {
        ui.disabled(count == 0)
        ui.on_click(.Removed)
        ui.text("Less")
    }
}

fn main() -> Result<String, TestsFailed> {
    run([
        suite("the counter", [
            test("never goes below zero") {
                explore.check(6, ui.set(0), update, view) |count| {
                    expect(count >= 0, "it's {count}")
                }
            },
        ]),
    ])
}
```

This one passes, because a disabled button can't be clicked. Nor can what's behind a dialog. Without `ui.disabled` it says
`click "Less": it's -1`. There's no shorter way to a failure than the one it reports, since it takes the ways by their length.

`check_with` is for a component with `ui.mount_with`, and says what else to try: texts for the fields, keys, and what `work` could
answer to each job. Answers come in every order that they can, together with everything the visitor does meanwhile, and what was
stopped has none. So it finds what goes wrong when an old one comes last.
[`search_test.telos`](../../examples/islands/search_test.telos) does that for the search island. With `Start` in `search.telos` in
place of `Replace`, it says:

```text
type "beans" in #search, get the answer Answered(Ok([{slug: rye, title: rye}])): it shows rye for beans
```

`search` and `search_with` give the same as data, with the number of models and whether that's all of them. Each step more can take many times
longer: the task list has 135 models within two steps, 732 within three and 2,892 within four, which takes 2 seconds.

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
code. [`examples/islands`](../../examples/islands/README.md) is a small site with four.

An island is a file in `islands/`. Its `main` takes what it starts with:

```telos nofmt (the file islands/likes.telos)
import ui

pub fn main(likes: Int) {
    ui.local(likes) |count| {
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

### Asking the server

An island can ask the server that it came from, with [`std/remote`](../std/README.md) and `ui.mount_with`:

```telos nofmt (part of islands/search.telos)
fn ask(question: Question) -> Message requires { Wire, Wait } {
    match question {
        Find(words) => Answered(find(words))
    }
}

fn find(words: String) -> Result<List<Hit>, Unreachable | TimedOut> requires { Wire, Wait } {
    timeout(8) {
        receive(send("finding", Effect<Finding>.Find(words)))
    }!
}
```

`Finding` is an effect that the page's program answers, so both sides have the same types. `buildIslands` gets the address where it
does:

```ts
await buildIslands("site", { out: "site/public/islands", wire: "/ask" });
```

and the server passes what comes there to an entry that performs it, by [`wireHandler`](../../src/remote.ts):

```ts
const ask = wireHandler((operation, args) => program.run("answer", [operation, args], {}));
```

[`app.telos`](../../examples/islands/app.telos) has such an entry. Anybody can send a request there, so it has to decide what a visitor
may ask. On the server the island only draws, so nothing that it would ask for is asked. The type of the page still says that it
may, and an `impl` for `Wire` around the island settles that.

**Give it a time limit.** A browser can wait for minutes on a connection that is gone. The browser answers the prelude's
`Wait.Sleep`, so `timeout` of [`std/schedule`](../std/README.md) works, and it cuts off the request. `retry` tries again.

**Stopping doesn't undo a save.** `Queue` orders jobs in the component, not writes on the server. Say you queue saves A and B
for the same note. The browser times out on A and starts B. The server can still finish B first, then overwrite it with A.
Neither `TimedOut` nor `Unreachable` tells you whether a write happened.

- **Retrying the same save:** make one ID for that save and reuse it on every try. The server can use it to avoid applying
  the same write twice.
- **Keeping the newer edit:** A and B have different IDs. For a single writer, number the edits and have the server accept
  a save only if its number is newer than the stored one. Check the number and write the note in the same transaction.
  With multiple writers, check the revision each writer edited and report a conflict if it changed.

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

Here is what each costs on a slow phone (1.6 Mbit/s, 150 ms away, a processor 4 times slower), for a page with a button and a form,
on a site without `search`:

| | `Now` | `Seen` | `Used` |
| --- | --- | --- | --- |
| Loaded for a visitor who touches nothing, islands in view | 41 KB | 41 KB | 3 KB |
| The same, islands further down | 41 KB | 3 KB | 3 KB |
| From a tap to the answer, one second after the page | 8 ms | 12 ms | 375 ms |
| From a tap to the answer, right after scrolling to it | 17 ms | 415 ms | 396 ms |

### What it weighs

Minified and gzipped, for the example, whose islands share a file. A page has the first two rows only if there's an island on it:

| | KB |
| --- | --- |
| What wakes them | 0.6 |
| What they share: the Telos runtime, `ui`, the renderer | 40.7 |
| `likes`, a button that counts | 1.4 |
| `choose`, a list with a filter | 3.1 |
| `comments`, a form with rules | 4.6 |
| `attempt`, a dialog with a form | 8.5 |
| `search`, which asks the server | 16.6 |

`ui.mount_with` runs tasks, which is 7.7 KB of what they share. Without `search` it's 33 KB, because the build leaves out what no
island of the site uses.

### Limits

- The browser answers `Dom`, `Wire` and `Wait.Sleep`. An island that needs another effect is refused when it's built.
- A stopped request is cut off in the browser. What the server does then is up to the server, and `wireHandler` doesn't tell the
  program there.
- `work` that only computes can't be stopped before it's done, because it never waits. It also holds up the page.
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
`Focus`. Work that takes a while belongs to the root (`ui.mount_with`), so an instance
can't have any that ends with it.

## The host boundary

```telos
pub effect Dom =
    | Render(nodes: List<HostNode>) -> Unit
    | Next -> DomEvent
    | Perform(command: Command) -> Unit
    | Finished(work: Int) -> Unit
    | Stopped(work: Int) -> Unit
    | Stop(work: Int) -> Unit
```

`render` lowers a `Node<M>` to `HostNode`s, which hold no functions. Each handler
becomes a number (its position in a list that stays inside Telos), and the host sends
that number back in `DomEvent`. The host never sees a closure or a message.
A number outside the current range and a key the handler ignores do nothing.
`Finished` is asked by a task of `ui.mount_with` when its work is done. The host gives an event
for the handler `0 - work` in its turn, which is how the loop hears of it between two clicks. Each
piece of work also has a task that asks `Stopped`, which the host answers once the loop asks `Stop` for
the same number. That task ends then, and the work with it.
A render never uses the numbers of an earlier one again. So the browser port looks a number up when
the program asks for the event, and several things that happen at once all arrive. The program
links with `Dom@ui` as its only capability (checked in the tests).

On the TypeScript side, `mount(program, entry, port)` (`host/mount.ts`) answers the
four operations with an Effect `DomPort`. Trees and commands are decoded with Schema
before the port sees them, and a malformed tree fails the run with
`HostProtocolError`. The browser port (`host/renderer.ts`):

- **renders safely.** Text becomes `Text` nodes and is never parsed. Only listed tags,
  attributes (plus `aria-*`) and events are drawn: no `script`, no `on*`, no `style`.
  Any other tree is refused whole (`UnsafeTree`) before the document changes. An
  address that isn't a path or for one of a few schemes is left out.
- **reconciles by key, then by tag and position**, counted from both ends, so a line that
  comes or goes above a field leaves the field alone. `value` and `checked` are written
  only when they differ, so typing is never interrupted. A `select` gets its value after its
  options, since it can only hold one that it has.
- **opens a `dialog` that is drawn**, with `showModal`, and closes it before it goes, which is
  what gives the focus back. `cancel` is prevented and reported as `close`.
- **keeps the focus.** The element that has it is never moved when a list gets another
  order: its siblings move around it. Keys that go to an input method, as for Japanese,
  aren't reported.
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
| Children called in the view with `{ key, props }`      | The parent holds child Models (`keep`/`forward`/`adopt`) and draws the child with `ui.embed` |
| `events` reported to the parent                        | `Step.events`, folded by `ui.adopt`                                                  |
| Schemas for messages and Models                        | Telos types, checked when the program loads; Schema only at the host boundary        |
| `Mount` + `BrowserHost`                                | `ui.mount` + the `Dom` effect, answered by `host/mount.ts` and the Renderer           |
| `@effect/ui/testing`                                   | `host/testing.ts` (`Page`): fire events, read trees and commands, without a DOM       |
| `Story.explore`, `Story.check`                         | `ui/explore`, which takes its steps from the view                                    |
| `Command.Service` run in the instance's Scope          | The root's events, each done by `work` in a task of its own (`ui.mount_with`). Its modes `concurrent`, `switch` and `queue` are `Start`, `Replace` and `Queue`, and `interrupt` is `Stop`. `Focus` is performed by the host after the render |
| `UiRpc`                                                | An effect that the page's program answers, asked with `std/remote`                   |
| `Subscription`, `Query`, `Router`, `Head`              | Not built                                                                            |

The task list uses one Model field or `List<Child<S>>` and a message case per
kind of child. The [independent example](#children-with-private-state) keeps
those types inside each instance and leaves its lifetime to the caller.

## Language notes

The prototype needed no runtime or language changes. It ran into one limit: a view's
escaping closures cannot capture local mutable bindings (§5.2). Copy it into a `let`
first, as `ui.mount` does with the model.

Capabilities that would make the library closer to Effect UI:

- **Keyed instance management** would let a view declare children by key and
  props. The independent example can already hold heterogeneous children
  through closures, but the caller still creates and disconnects each one.
- **Markup of its own.** Trailing closures (`ui.li { ... }`) already give views
  their shape. A custom grammar (spec §11 defers these) could go further,
  toward JSX-like markup.
- **Subscriptions.** `ui.mount_with` does one piece of work for one message. Something that
  sends many, like a clock or a socket, has to ask for the next one with each.
- **Preemption or a step budget.** The demo runs the runtime on the page's thread,
  as `Program.run` is synchronous between host requests. A long `update` blocks the
  page. The live view of the tour (`site/tour/live/`) has the program in a worker for this reason, and
  the renderer stays on the page. An island or `host/main.ts` could do the same.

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
