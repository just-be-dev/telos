// The program the landing page shows. test/site.test.ts runs it, so the page
// never claims output the interpreter does not produce.
export const LANDING_SOURCE = `effect Counter =
    | Next -> Int

impl counting_from(start: Int) for Counter {
    mut current = start

    Next => {
        let value = current
        current = current + 1
        value
    }
}

fn pair() -> (Int, Int) {
    (Counter.Next, Counter.Next)
}

fn main() {
    (pair(), pair()) given counting_from(10)
}`;

/** What \`main()\` prints for LANDING_SOURCE. */
export const LANDING_RESULT = "((10, 11), (12, 13))";

export const GITHUB_URL = "https://github.com/just-be-dev/telos";
export const REPL_PATH = "/repl/";
