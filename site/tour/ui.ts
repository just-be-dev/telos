// The lessons on UI programs. Each draws in a live view beside its code (LiveWorkbench.ts) and can import `ui` (lib/ui).
import type { Lesson } from "./lessons.ts";

export const ui: ReadonlyArray<Lesson> = [
  {
    slug: "ui",
    group: "UI",
    title: "Drawing a page",
    live: true,
    intro:
      "A UI program draws a page and keeps it up to date while somebody uses it. `import ui` brings in the library. Each element is a function, and what you write in its braces goes inside that element.",
    explanation:
      "`ui.local(0)` starts with the value `0` and draws what the closure says for it. `ui.on_click(loaves + 1)` gives the next value. When somebody clicks, that becomes the current value and the closure draws the page again. A view is ordinary Telos, so the sentence can come from a `match`.",
    challenge:
      "Add a few loaves, then change the text of the button. Your new program starts again at `0`. Then add a second button with `ui.on_click(0)` that empties the basket.",
    source: `import ui

fn main() {
    ui.local(0) |loaves| {
        ui.h2 {
            ui.text("Bread")
        }
        ui.p {
            ui.text(match loaves {
                0 => "Nothing in the basket yet."
                1 => "1 loaf in the basket."
                _ => "{loaves} loaves in the basket."
            })
        }
        ui.button {
            ui.on_click(loaves + 1)
            ui.text("Add a loaf")
        }
    }
}`,
  },
  {
    slug: "messages",
    group: "UI",
    title: "Messages",
    live: true,
    intro:
      "Once a page has more than one thing to remember, it helps to keep the rules in one place. `Message` lists everything that can happen. `update` takes what the page knows and a message, and gives what it knows next.",
    explanation:
      "`view` draws a `Table` and sends messages. It can’t change anything itself, so every change is in `update`. `ui.set` gives the next `Table`, and `ui.mount` puts the three together. The first button is disabled at one seat, so `update` never gets to zero.",
    challenge:
      "Add `| Cancelled` to `Message`. What does Telos say? Add an arm that sets `booked` back to `false`, and a button that sends `Cancelled` once the table is booked.",
    source: `import ui
import ui {Step, View}

type Table = { seats: Int, booked: Bool }

type Message =
    | Added
    | Removed
    | Booked

fn update(table: Table, message: Message) -> Step<Table, Never> {
    match message {
        Added => ui.set({ ..table, seats: table.seats + 1 })
        Removed => ui.set({ ..table, seats: table.seats - 1 })
        Booked => ui.set({ ..table, booked: true })
    }
}

fn view(table: Table) -> Unit requires View<Message> {
    ui.h2 {
        ui.text("A table for {table.seats}")
    }
    match {
        table.booked => ui.p {
            ui.text("It's yours. See you tonight!")
        }
        _ => ui.div {
            ui.button {
                ui.disabled(table.seats == 1)
                ui.on_click(Removed)
                ui.text("One fewer")
            }
            ui.button {
                ui.on_click(Added)
                ui.text("One more")
            }
            ui.button {
                ui.on_click(Booked)
                ui.text("Book it")
            }
        }
    }
}

fn main() {
    ui.mount(ui.set({ seats: 2, booked: false }), update, view)
}`,
  },
  {
    slug: "forms",
    group: "UI",
    title: "Forms",
    live: true,
    intro:
      "What is in a field belongs to the model, like everything else on the page. `ui.value` says what the field shows, and `ui.on_input(Typed)` sends the new text with every change.",
    explanation:
      "`ui.on_submit` is on the whole form, so the button and the Enter key do the same. `add` decides what happens next. Without a name it leaves a problem to show, and otherwise the guest joins the list and the field is empty again. `ui.focus` puts the cursor back in the field. The label and `describedby` are there for people who use a screen reader: they hear what the field is for and what went wrong.",
    challenge:
      "Press Add with nothing in the field, then add someone with Enter. Then write another arm in `add` that refuses names longer than 12 letters. `String.length(guest)` counts them.",
    source: `import std/string
import ui
import ui {Step, View}

type Model = { name: String, problem: String, guests: List<String> }

type Message =
    | Typed(String)
    | Sent

fn update(model: Model, message: Message) -> Step<Model, Never> {
    match message {
        Typed(name) => ui.set({ ..model, name, problem: "" })
        Sent => add(model, string.trim(model.name)) |> ui.focus("guest")
    }
}

fn add(model: Model, guest: String) -> Step<Model, Never> {
    match {
        guest == "" => ui.set({ ..model, problem: "Write a name first." })
        _ => ui.set({ name: "", problem: "", guests: [..model.guests, guest] })
    }
}

fn view(model: Model) -> Unit requires View<Message> {
    ui.form {
        ui.on_submit(Sent)
        ui.label {
            ui.attr("for", "guest")
            ui.text("Who is coming?")
        }
        ui.input {
            ui.id("guest")
            ui.attr("autocomplete", "off")
            ui.aria("describedby", "problem")
            ui.value(model.name)
            ui.on_input(Typed)
        }
        ui.button {
            ui.attr("type", "submit")
            ui.text("Add")
        }
        ui.p {
            ui.id("problem")
            ui.attr("role", "alert")
            ui.text(model.problem)
        }
    }
    ui.ul {
        for guest in model.guests {
            ui.li {
                ui.text(guest)
            }
        }
    }
}

fn main() {
    ui.mount(ui.set({ name: "", problem: "", guests: ["Ada"] }), update, view)
}`,
  },
  {
    slug: "components",
    group: "UI",
    title: "Components",
    live: true,
    intro:
      "A component has a model, messages, an `update` and a `view` of its own, and it can be part of a bigger one. Each guest here is a component, and the table is a list of them.",
    explanation:
      "`update_guest` and `view_guest` only know their own guest. `ui.embed` puts a guest in the table’s view, and `ToGuest` adds the name of whoever a message is from. `ui.forward` takes it back to that guest and leaves the others as they are. The table doesn’t look inside the guests, and the guests don’t know where they sit. `ui.key` tells the browser which line is whose, so each one moves as a whole when the order changes.",
    challenge:
      'Serve Bo twice, then turn the table. Whose plates move? Then add `"Di"` to the names in `main`, and give every guest one plate to start with.',
    source: `import ui
import ui {Child, Step, View}

// A guest: a component with a model of its own.
type Guest = { plates: Int, full: Bool }

type GuestMessage =
    | Served
    | Thanked

fn update_guest(guest: Guest, message: GuestMessage) -> Step<Guest, Never> {
    match message {
        Served => ui.set({ ..guest, plates: guest.plates + 1 })
        Thanked => ui.set({ ..guest, full: true })
    }
}

fn view_guest(name: String, guest: Guest) -> Unit requires View<GuestMessage> {
    ui.li {
        ui.key(name)
        ui.p {
            ui.text("{name}, plates: {guest.plates}")
        }
        ui.button {
            ui.disabled(guest.full)
            ui.on_click(Served)
            ui.text("Serve {name}")
        }
        ui.button {
            ui.disabled(guest.full)
            ui.on_click(Thanked)
            ui.text("{name} is full")
        }
    }
}

// The table: it keeps the guests.
type Table = List<Child<Guest>>

type Message =
    | Turned
    | ToGuest(name: String, message: GuestMessage)

fn update(table: Table, message: Message) -> Step<Table, Never> {
    match message {
        Turned => match table {
            [first, ..rest] => ui.set([..rest, first])
            [] => ui.set([])
        }
        ToGuest(name, message) => ui.forward(table, name) |guest| {
            update_guest(guest, message)
        }
    }
}

fn view(table: Table) -> Unit requires View<Message> {
    ui.ul {
        for seat in table {
            ui.embed(ToGuest(seat.key, _)) {
                view_guest(seat.key, seat.model)
            }
        }
    }
    ui.button {
        ui.on_click(Turned)
        ui.text("Turn the table")
    }
}

fn main() {
    let table = ui.keep([], ["Ada", "Bo", "Cy"]) |_| {
        { plates: 0, full: false }
    }
    ui.mount(ui.set(table), update, view)
}`,
  },
  {
    slug: "waiting",
    group: "UI",
    title: "Work that takes a while",
    live: true,
    intro:
      "An answer from a server takes time, and the page has to keep working until it’s there. So `update` doesn’t ask for it itself. It says what it wants with `ui.emit`, and `ui.mount_with` has `work` do that beside the page. What `work` gives is the next message.",
    explanation:
      "This page has no server, so `SlowCookbook` stands in for one. It waits, then looks in a list. `ui.Replace` stops the search before this one, and `ui.Stop` stops it when you press Cancel. Work that is stopped never sends its message, so an old answer can’t show up late. In an app, `Cookbook` would ask your server, and stopping would also cut off the request. It doesn’t undo what the server has done by then.",
    challenge:
      'Type `pea` without a pause. The short words take 4 seconds, but their answers never come. Now change `ui.Replace("search", Look(word))` to `ui.Start(Look(word))`, type `pea` again and wait. What does the list end up showing?',
    source: `import std/list
import std/string
import ui
import ui {Step, View, Work}

effect Cookbook =
    | Find(word: String) -> List<String>

// Stands in for a server. One or two letters take longer.
impl SlowCookbook for Cookbook {
    Find(word) => {
        Wait.Sleep(String.length(word) < 3 ? 4 ?? 1)
        let dishes = ["apple pie", "penne", "pea soup", "pepper stew"]
        let (found, _) = list.partition(dishes) |dish| {
            string.contains(dish, word)
        }
        found
    }
}

type Model = { word: String, dishes: List<String>, looking: Bool }

type Message =
    | Typed(String)
    | Found(List<String>)
    | Cancelled

type Job = Look(word: String)

fn update(model: Model, message: Message) -> Step<Model, Work<Job>> {
    match message {
        Typed(word) => ui.set({ ..model, word, looking: true })
            |> ui.emit(ui.Replace("search", Look(word)))
        Found(dishes) => ui.set({ ..model, dishes, looking: false })
        Cancelled => ui.set({ ..model, looking: false }) |> ui.emit(ui.Stop("search"))
    }
}

// Runs beside the page.
fn work(job: Job) -> Message requires Cookbook {
    match job {
        Look(word) => Found(Cookbook.Find(word))
    }
}

fn view(model: Model) -> Unit requires View<Message> {
    ui.label {
        ui.attr("for", "word")
        ui.text("Find a dish")
    }
    ui.input {
        ui.id("word")
        ui.attr("type", "search")
        ui.value(model.word)
        ui.on_input(Typed)
    }
    ui.button {
        ui.disabled(model.looking == false)
        ui.on_click(Cancelled)
        ui.text("Cancel")
    }
    ui.p {
        ui.attr("role", "status")
        ui.text(model.looking ? "Looking it up…" ?? "")
    }
    ui.ul {
        for dish in model.dishes {
            ui.li {
                ui.text(dish)
            }
        }
    }
}

fn main() {
    let start = { word: "", dishes: [], looking: false }
    ui.mount_with(ui.set(start), update, view, work) given SlowCookbook
}`,
  },
];
