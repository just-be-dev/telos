// The program the landing page shows. test/site.test.ts runs it and each edit the
// page suggests, so the page never claims output the interpreter does not produce.
export const LANDING_SOURCE = `effect Shop =
    | Stock(item: String) -> Int

fn label(item: String) -> String requires Shop {
    match Shop.Stock(item) {
        0 => "{item}: sold out"
        1 => "{item}: last one"
        n => "{item}: {n} left"
    }
}

impl FixedStock(count: Int) for Shop {
    Stock(item) => count
}

fn main() {
    label("tea") given FixedStock(1)
}`;

/** What \`main()\` prints for LANDING_SOURCE. */
export const LANDING_RESULT = '"tea: last one"';

export const GITHUB_URL = "https://github.com/just-be-dev/telos";
export const UI_URL = `${GITHUB_URL}/tree/main/lib/ui#readme`;
export const REPL_PATH = "/repl/";
