// The Recovering from errors lesson's examples: matching a result, then what to do with
// the error (spec §8.4, §8.5, std/result). They run in one session, so two of them
// may only share a name if they mean the same by it.
import type { Section } from "./Explorer.ts";

export const recovery: ReadonlyArray<Section> = [
  {
    form: "match result { Ok(value) => ..., Err(error) => ... }",
    title: "Turn an error into a value",
    text: "A call that can fail returns a `Result`, and you can match it like any other value. Leave out the `!`, because that would return the error before `match` could see it. `Ok` holds the value and `Err` holds the error. Both arms give an `Int` here, so `percent_off` can’t fail and its return type is a plain `Int`.",
    example: {
      inputs: [{ name: "code", values: ['"SPRING"', '"WINTER"'] }],
      code: `error BadCode

fn discount(code: String) -> Result<Int, BadCode> {
    code == "SPRING" ? 20 ?? BadCode
}

fn percent_off(code: String) -> Int {
    match discount(code) {
        ‹Ok(percent) => percent›
        ‹Err(BadCode) => 0›
    }
}

percent_off($code)`,
    },
  },
  {
    form: "unwrap_or(result, fallback)",
    title: "Fall back to a fixed value",
    text: "When every error gets the same answer, `unwrap_or` from `std/result` does it in one call. The fallback is an ordinary argument, so it is evaluated even when nothing went wrong. If working it out takes effort or performs an effect, write the `match`, which only runs the arm it picks.",
    example: {
      inputs: [{ name: "code", values: ['"SPRING"', '"WINTER"'] }],
      code: `import std/result {unwrap_or}

error BadCode

fn discount(code: String) -> Result<Int, BadCode> {
    code == "SPRING" ? 20 ?? BadCode
}

unwrap_or(‹discount($code)›, ‹0›)`,
    },
  },
  {
    form: "Err(Name(field)) => ...",
    title: "Tell errors apart",
    text: "`Missing | SoldOut` says that `ticket_price` can fail in two ways. Give each error its own arm. An error can carry values, and its pattern unpacks them like a variant’s. The arms have to cover every error in the type, so if `ticket_price` gets a third one, Telos points at each `match` that needs another arm.",
    example: {
      inputs: [{ name: "id", values: ["2", "1", "3"] }],
      code: `error Missing
error SoldOut(until: String)

fn ticket_price(id: Int) -> Result<Int, Missing | SoldOut> {
    match id {
        1 => 20
        2 => SoldOut("Friday")
        _ => Missing
    }
}

match ticket_price($id) {
    ‹Ok(value) => "costs {value}"›
    ‹Err(SoldOut(until)) => "back on {until}"›
    ‹Err(Missing) => "no such ticket"›
}`,
    },
  },
  {
    form: "Err(other) => other",
    title: "Handle one error and pass on the rest",
    text: "A name in `Err(other)` fits whatever the arms above it left over. Using that name on its own raises the same error again, so it leaves the function as if you had written `!`. `SoldOut` is dealt with by then. That’s why `deposit` can promise that `Missing` is the only error left.",
    example: {
      inputs: [{ name: "id", values: ["2", "1", "3"] }],
      code: `error Missing
error SoldOut(until: String)

fn ticket_price(id: Int) -> Result<Int, Missing | SoldOut> {
    match id {
        1 => 20
        2 => SoldOut("Friday")
        _ => Missing
    }
}

fn deposit(id: Int) -> Result<Int, Missing> {
    match ticket_price(id) {
        ‹Ok(value) => value›
        ‹Err(SoldOut(_)) => 0›
        Err(other) => other
    }
}

deposit($id)`,
    },
  },
  {
    form: "Err(Name) => OtherName",
    title: "Swap an error for another",
    text: "An arm can raise an error of its own. Do this when your callers shouldn’t have to know how the work is done: someone buying a ticket has no use for `NoRow`. An error raised in an arm leaves the function. It never goes back into the same `match`.",
    example: {
      inputs: [{ name: "id", values: ["7", "1"] }],
      code: `error NoRow(table: String)
error UnknownTicket(id: Int)

fn read(id: Int) -> Result<Int, NoRow> {
    id == 1 ? 20 ?? NoRow("tickets")
}

fn seats_left(id: Int) -> Result<Int, UnknownTicket> {
    match read(id) {
        ‹Ok(seats) => seats›
        Err(NoRow(_)) => UnknownTicket(id)
    }
}

seats_left($id)`,
    },
  },
  {
    form: "try { first()! + second()! }",
    title: "Recover once from several steps",
    text: "When any of several steps can fail and the answer is the same, you don’t need a `match` for each one. `try` from `std/result` runs a block and gives you its outcome as a `Result`. An error inside skips the rest of the block, but it stops there and doesn’t leave the function. The block is a closure, so a `return` in it ends the block and not the function.",
    example: {
      inputs: [
        { name: "first", values: ['"tea"', '"soup"'] },
        { name: "second", values: ['"cake"', '"jam"'] },
      ],
      code: `import std/result {try}

error NotSold(item: String)

fn cost(item: String) -> Result<Int, NotSold> {
    match item {
        "tea" => 3
        "cake" => 5
        _ => NotSold(item)
    }
}

let order = try {
    let one = ‹cost($first)›!
    let two = ‹cost($second)›!
    one + two
}
match order {
    ‹Ok(total) => "that comes to {total}"›
    ‹Err(NotSold(item)) => "we don't sell {item}"›
}`,
    },
  },
];
