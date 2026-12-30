// Trying everything in a component (`ui/explore`): what it can do, what it can't, and the way to a failure that it reports.
import { readFileSync } from "node:fs";
import { beforeAll, describe, expect, it } from "vitest";
import { uiModules } from "telos-js/ui/build";
import { formatValue, memoryModules } from "../src/wasm/index.ts";
import { loadTelosWasm } from "../src/wasm/node.ts";

const read = (path: string): string => readFileSync(new URL(`../${path}`, import.meta.url), "utf8");

let telos: Awaited<ReturnType<typeof loadTelosWasm>>;
beforeAll(async () => {
  telos = await loadTelosWasm();
});

/** What `main` of `source` gives. */
const answer = (source: string, modules: Readonly<Record<string, string>> = {}): string => {
  const program = telos.loadModulesSync(
    "main",
    memoryModules({ ...uiModules, ...modules, main: source }),
  );
  return formatValue(program.call("main"));
};

/** A search of `steps` steps in a component with a text for its model, which it draws with `view`. */
const search = (steps: number, view: string, rule: string, tries = "explore.usual()"): string =>
  answer(`import std/test {expect}
import ui
import ui {Queue, Replace, Start, Step, Stop, View, Work}
import ui/explore

fn update(model: String, message: String) -> Step<String, Work<String>> {
    match message {
        "ask" => ui.set("asked") |> ui.emit(Start("q"))
        "ask again" => ui.set("asked") |> ui.emit(Replace("k", "again"))
        "ask then" => ui.set("asked") |> ui.emit(Queue("k", "then"))
        "stop" => ui.set("stopped") |> ui.emit(Stop("k"))
        _ => ui.set(model == "stopped" ? "late {message}" ?? message)
    }
}

fn view(model: String) -> Unit requires View<String> {
    ${view}
}

fn main() -> explore.Search {
    explore.search_with(${tries}, ${steps}, ui.set("start"), update, view) fn(model) {
        ${rule}
    }
}
`);

const button = (text: string, message: string): string => `ui.button {
        ui.on_click("${message}")
        ui.text("${text}")
    }`;
const never = (text: string) => `expect(model != "${text}", "it is ${text}")`;

// Each search compiles `lib/ui` again, which takes a second or two.
describe("trying everything in a component", { timeout: 60_000 }, () => {
  it("takes the shortest way to a failure", () => {
    const view = `match model {
        "start" => {
            ${button("Long way", "one")}
            ${button("Short way", "two")}
        }
        "one" => ${button("On", "two")}
        "two" => ${button("Go", "bad")}
        _ => ()
    }`;
    expect(search(5, view, never("bad"))).toBe(
      'Broken(["click \\"Short way\\"", "click \\"Go\\""], "it is bad")',
    );
    expect(search(1, view, never("bad"))).toBe("Held(3, false)");
    expect(search(5, view, never("worse"))).toBe("Held(4, true)");
  });

  it("does only what the page lets somebody do", () => {
    const form = (disabled: string) => `ui.form {
        ui.on_submit("sent")
        ui.input {
            ui.disabled(${disabled})
            ui.on_input fn(text) { "typed {text}" }
        }
        ui.button {
            ui.attr("type", "submit")
            ui.disabled(${disabled})
            ui.on_click("clicked")
        }
    }`;
    expect(search(2, form("true"), never("x"))).toBe("Held(1, true)");
    expect(search(1, form("false"), never("sent"))).toBe(
      'Broken(["submit the form"], "it is sent")',
    );
    expect(search(1, form("false"), never("typed a"))).toBe(
      'Broken(["type \\"a\\" in the input"], "it is typed a")',
    );
  });

  it("ticks boxes, presses keys and leaves fields", () => {
    const view = `ui.input {
        ui.attr("type", "checkbox")
        ui.aria("label", "Done")
        ui.checked(model == "true")
        ui.on_toggle fn(on) { "{on}" }
    }
    ui.input {
        ui.id("title")
        ui.on_key fn(key) { key == "Escape" ? key ?? None }
        ui.on_blur("left")
    }`;
    expect(search(2, view, never("false"))).toBe(
      'Broken(["tick \\"Done\\"", "tick \\"Done\\""], "it is false")',
    );
    expect(search(1, view, never("Escape"))).toContain("press Escape in #title");
    expect(search(1, view, never("Enter"))).toBe("Held(4, false)");
    expect(search(1, view, never("left"))).toContain("leave #title");
  });

  it("chooses what there is to choose", () => {
    const view = `ui.el("select") {
        ui.value(model)
        ui.on("change") fn(event) { Some(event.value) }
        for (value, name) in [("start", "First"), ("next", "Second")] {
            ui.el("option") {
                ui.attr("value", value)
                ui.text(name)
            }
        }
    }`;
    expect(search(1, view, never("next"))).toBe('Broken(["choose \\"Second\\""], "it is next")');
    expect(search(5, view, never("a"))).toBe("Held(2, true)");
  });

  it("chooses among radio buttons for what's around them", () => {
    const view = `ui.fieldset {
            ui.on_choose fn(value) { value }
            for value in ["yes", "no"] {
                ui.input {
                    ui.attr("type", "radio")
                    ui.value(value)
                    ui.checked(model == value)
                }
            }
        }`;
    expect(search(5, view, never("no"))).toBe('Broken(["choose \\"no\\""], "it is no")');
    expect(search(5, view, never("x"))).toBe("Held(3, true)");
  });

  it("does nothing behind a dialog", () => {
    const view = `${button("Behind", "behind")}
    ui.dialog("closed") {
        ${button("In front", "in front")}
    } ?> model == "behind"`;
    expect(search(5, view, never("closed"))).toBe(
      'Broken(["click \\"Behind\\"", "close on the dialog"], "it is closed")',
    );
    expect(search(5, view, never("x"))).toBe("Held(4, true)");
  });

  it("answers what is under way in every order", () => {
    const view = button("Ask", "ask");
    const tries = `{ ..explore.usual(), answers: fn(q) { ["yes", "no"] } }`;
    expect(search(3, view, never("no"), tries)).toBe(
      'Broken(["click \\"Ask\\"", "get the answer no"], "it is no")',
    );
    // Without an answer it isn't waited for.
    expect(search(3, view, never("no"))).toBe("Held(2, true)");
  });

  describe("knows which jobs can answer", () => {
    const tries = "{ ..explore.usual(), answers: fn(job) { [job] } }";
    const after = (text: string) => `match model {
        "start" => ${button("ask again", "ask again")}
        "asked" => ${button(text, text)}
        _ => ()
    }`;

    it("one that waits its turn", () => {
      expect(search(4, after("ask then"), never("then"), tries)).toBe(
        'Broken(["click \\"ask again\\"", "click \\"ask then\\"", "get the answer again", "get the answer then"], "it is then")',
      );
    });

    it("one that was stopped", () => {
      expect(search(5, after("stop"), never("late again"), tries)).toBe("Held(4, true)");
    });
  });

  describe("the search island", () => {
    const islands = (change: (text: string) => string = (text) => text) => ({
      finding: read("examples/islands/finding.telos"),
      posts: read("examples/islands/posts.telos"),
      "islands/search": change(read("examples/islands/islands/search.telos")),
    });
    const test = read("examples/islands/search_test.telos");

    it("holds, whichever answer comes first", () => {
      expect(answer(test, islands())).toContain("1 passed, 0 failed");
    });

    it.each([
      ["a new question", 'Replace("search", Find(words))', "Start(Find(words))", "rye for beans"],
      ["an empty box", ' |> ui.emit(Stop("search"))', "", "rye for "],
    ])("fails if %s doesn't stop the one before", (_, stops, instead, shown) => {
      const without = islands((text) =>
        text.replace(stops, instead).replace("import ui {", "import ui {Start, "),
      );
      expect(without["islands/search"]).not.toContain(stops);
      expect(answer(test, without)).toContain(`it shows ${shown}`);
    });
  });
});
