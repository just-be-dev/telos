// Work beside a view (lib/ui, `mount_with`): the component goes on while something is asked, in a headless port.
// ./ui-cancel.test.ts has what stops it.
import { Effect } from "effect";
import { readFileSync } from "node:fs";
import { afterEach, beforeAll, describe, expect, it } from "vitest";
import { Page } from "../lib/ui/host/testing.ts";
import { memoryModules, type Program } from "../src/wasm/index.ts";
import { loadTelosWasm } from "../src/wasm/node.ts";

const SHOP = `import ui
import ui {HostNode, Start, Step, View, Work}

effect Prices =
    | Of(name: String) -> Int

type Model = { name: String, price: Int?, clicks: Int }

type Message =
    | Typed(String)
    | Clicked
    | Found(name: String, price: Int)

type Job =
    | Ask(String)

fn update(model: Model, message: Message) -> Step<Model, Work<Job>> {
    match message {
        Typed(name) => ui.set({ ..model, name, price: None }) |> ui.emit(Start(Ask(name)))
        Clicked => ui.set({ ..model, clicks: model.clicks + 1 })
        Found(name, price) => ui.set(name == model.name ? { ..model, price: Some(price) } ?? model)
    }
}

fn work(job: Job) -> Message requires Prices {
    match job {
        Ask(name) => Found(name, Prices.Of(name))
    }
}

fn view(model: Model) -> Unit requires View<Message> {
    ui.input {
        ui.id("name")
        ui.value(model.name)
        ui.on_input(Typed)
    }
    ui.button {
        ui.on_click(.Clicked)
        ui.text("Count")
    }
    ui.text(match model.price {
        Some(price) => "{model.name} is {price}, {model.clicks} clicks"
        None => "looking for {model.name}, {model.clicks} clicks"
    })
}

fn shop(name: String) requires { ui.Dom, Prices } {
    let model = { name, price: None, clicks: 0 }
    ui.mount_with(ui.set(model) |> ui.emit(Start(Ask(name))), update, view, work)
}

fn main() {
    shop("lamp")
}

fn drawn() -> List<HostNode> requires Prices {
    ui.first_drawing {
        shop("lamp")
    }
}
`;

let program: Program;
let page: Page | undefined;
/** The prices that were asked for, by name, each with what gives the answer. */
const asked = new Map<string, (price: bigint) => void>();
const others = {
  Prices: {
    Of: (name: unknown) =>
      Effect.promise(() => new Promise<bigint>((resolve) => void asked.set(String(name), resolve))),
  },
};

beforeAll(async () => {
  const ui = readFileSync(new URL("../lib/ui/telos/ui.telos", import.meta.url), "utf8");
  program = (await loadTelosWasm()).loadModulesSync("shop", memoryModules({ shop: SHOP, ui }));
});
afterEach(async () => {
  await page?.close();
  page = undefined;
  asked.clear();
});

const answer = async (on: Page, name: string, price: bigint): Promise<void> => {
  await expect.poll(() => asked.has(name)).toBe(true);
  const drawn = on.answered();
  asked.get(name)?.(price);
  await drawn;
};

describe("work beside a view", () => {
  it("starts with what the first step asks for, and the component goes on meanwhile", async () => {
    page = await Page.open(program, "main", others);
    expect(page.text).toBe("Countlooking for lamp, 0 clicks");
    await page.click("Count");
    await page.click("Count");
    expect(page.text).toBe("Countlooking for lamp, 2 clicks");
    await answer(page, "lamp", 30n);
    expect(page.text).toBe("Countlamp is 30, 2 clicks");
    await page.click("Count");
    expect(page.text).toBe("Countlamp is 30, 3 clicks");
  });

  it("does several at once, and `update` can leave out what comes too late", async () => {
    page = await Page.open(program, "main", others);
    await page.type("name", "vase");
    await page.type("name", "bowl");
    await answer(page, "bowl", 7n);
    expect(page.text).toBe("Countbowl is 7, 0 clicks");
    await answer(page, "lamp", 30n);
    await answer(page, "vase", 12n);
    expect(page.text).toBe("Countbowl is 7, 0 clicks");
  });

  it("doesn't start before the page is in a browser", async () => {
    const nodes = await program.run("drawn", [], {
      Prices: {
        Of: () => {
          throw new Error("asked while a page was drawn");
        },
      },
    });
    expect(nodes).toHaveLength(3);
  });
});
