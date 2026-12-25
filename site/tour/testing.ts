// The Writing tests lesson's examples, all with std/test (lib/std/README.md). A test body
// may only make assertions, so none of its expressions can be watched: these show the result.
import type { Section } from "./Explorer.ts";

export const testing: ReadonlyArray<Section> = [
  {
    form: "expect_equal(actual, expected)",
    title: "Compare two values",
    text: "Checks whose names start with `expect` note a failure and carry on, so one run shows everything that is wrong with a case. `expect_equal` compares numbers, strings, lists, records and your own types. For any other condition, `expect(ok, message)` takes a `Bool` and the message to show when it is false.",
    example: {
      inputs: [
        { name: "adult", values: ["4", "5"] },
        { name: "child", values: ["2", "3"] },
      ],
      code: `import std/test {expect_equal, run, suite, test}

fn fare(age: Int) -> Int {
    age < 12 ? 2 ?? 4
}

run([
    suite("fare", [
        test("children pay less") {
            expect_equal(fare(40), $adult)
            expect_equal(fare(8), $child)
        },
    ]),
])`,
    },
  },
  {
    form: "let value = require_some(optional)",
    title: "Stop when there is no point going on",
    text: "Checks whose names start with `require` end the case when they fail. `require_some` also unwraps the optional value, so the lines after it can use what was inside. `require_equal` and `require` are the stricter versions of the checks above.",
    example: {
      inputs: [{ name: "queue", values: ['["Ada", "Bo"]', '["Bo"]', "[]"] }],
      code: `import std/test {expect_equal, require_some, run, suite, test}

run([
    suite("queue", [
        test("Ada is first") {
            let first = require_some(List.get($queue, 0))
            expect_equal(first, "Ada")
        },
    ]),
])`,
    },
  },
  {
    form: "expect_err(result)",
    title: "Expect an error",
    text: "`expect_err` passes when a call returned an error, which is how you test that bad input is refused. Its opposite is `require_ok`, which gives you the value of a call that worked and ends the case if it didn’t. You can’t use `!` in a test body.",
    example: {
      inputs: [{ name: "id", values: ["2", "1"] }],
      code: `import std/test {expect_err, run, suite, test}

error Missing

fn price(id: Int) -> Result<Int, Missing> {
    id == 1 ? 20 ?? Missing
}

run([
    suite("price", [
        test("refuses an unknown ticket") {
            expect_err(price($id))
        },
    ]),
])`,
    },
  },
  {
    form: "call given impl Effect { ... }",
    title: "Check what the code asks for",
    text: "`Fixed` in the program above only gives an answer. A handler can also check the arguments it receives. This one is written in place, with no name, and no mail is sent. A test body has to handle every effect its code uses. Leave the handler out and Telos rejects the program, so a test can’t reach the real thing by accident.",
    example: {
      inputs: [{ name: "hour", values: ["8", "9"] }],
      code: `import std/test {expect_equal, run, suite, test}

effect Mail =
    | Send(to: String, text: String) -> Unit

fn invite(guest: String, hour: Int) {
    Mail.Send(guest, "Come at {hour}")
}

run([
    suite("invite", [
        test("gives the time") {
            invite("Ada", $hour) given impl Mail {
                Send(to, text) => expect_equal((to, text), ("Ada", "Come at 8"))
            }
        },
    ]),
])`,
    },
  },
];
