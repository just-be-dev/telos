// std/remote over real HTTP: examples/std/remote.telos runs once as the server, behind
// node:http, and once as the client, whose host is src/remote.ts.
import { test, after } from "node:test";
import assert from "node:assert/strict";
import { createServer } from "node:http";
import { readFileSync } from "node:fs";
import { UNIT, err, errorValue, formatValue, moduleFailed, ok, sharedTelosWasm } from "telos-js";
import { WIRE, fetchWire, parseJson, printJson, wireHandler } from "telos-js/remote";

const program = (text) =>
  sharedTelosWasm().loadModulesSync("main", {
    resolve: ({ importer, specifier }) =>
      importer === null ? specifier : moduleFailed(`${specifier} is not a module here`),
    load: () => ({ origin: "main.telos", text }),
  });

const remote = program(readFileSync(new URL("../examples/std/remote.telos", import.meta.url), "utf8"));

const servers = [];
after(() => servers.forEach((s) => s.close()));

/** Serve `handler`, a function from a Request to a Response, on a free local port. */
const listen = async (handler) => {
  const server = createServer(async (req, res) => {
    const chunks = [];
    for await (const chunk of req) chunks.push(chunk);
    const body = req.method === "GET" ? undefined : Buffer.concat(chunks);
    const request = new Request(`http://localhost${req.url}`, { method: req.method, headers: req.headers, body });
    try {
      const response = await handler(request);
      res.writeHead(response.status, Object.fromEntries(response.headers)).end(await response.text());
    } catch {
      res.writeHead(500).end("internal");
    }
  });
  await new Promise((done) => server.listen(0, "127.0.0.1", done));
  servers.push(server);
  return `http://127.0.0.1:${server.address().port}/visits`;
};

/** The server's side: its own counter, and the calls it saw. */
const visits = () => {
  const calls = [];
  let count = 40n;
  const handlers = { Visits: { Count: () => count, Add: (_page, by) => (count += by) } };
  const handle = wireHandler((operation, args) => {
    calls.push(`${operation} ${printJson(args)}`);
    return remote.run("serve", [operation, args], handlers);
  });
  return { calls, handle };
};

const client = async (wire) => formatValue(await remote.run("client", [], wire));

test("an effect of one program is performed by another, over HTTP", async () => {
  const { calls, handle } = visits();
  const url = await listen(handle);
  assert.equal(await client(fetchWire(url)), 'Ok("40 visits, then 42")');
  assert.deepEqual(calls, ['visits.Count {"page":"home"}', 'visits.Add {"by":2,"page":"home"}']);
  assert.equal(await client(fetchWire(url)), 'Ok("42 visits, then 44")');
});

test("a failed call is a typed error in the calling program", async () => {
  const { handle } = visits();
  const closed = await listen(handle);
  await new Promise((done) => servers.pop().close(done));
  assert.match(await client(fetchWire(closed)), /^Err\(Unreachable\(".+"\)\)$/);
  assert.equal(await client(fetchWire(await listen(() => new Response("no", { status: 403 })))), 'Err(Unreachable("HTTP 403"))');
  const broken = await listen(() => { throw new Error("secret"); });
  assert.equal(await client(fetchWire(broken)), 'Err(Unreachable("HTTP 500"))');
  assert.equal(await client(fetchWire(await listen(() => new Response('"forty"')))), 'Err(Unreachable("unexpected answer: expected integer"))');
  assert.equal(await client(fetchWire(await listen(() => new Response("<html>")))), 'Err(Unreachable("Unexpected text at 0"))');
  const slow = await listen(() => new Promise(() => {}));
  const init = { signal: AbortSignal.timeout(50) };
  assert.match(await client(fetchWire(slow, { init })), /^Err\(Unreachable\(".*(timeout|aborted).*"\)\)$/);
});

const HURRIED = `import std/remote {Unreachable, Wire, receive, send}
import std/schedule {TimedOut, timeout}

effect Slow =
    | Wait -> Int

fn main() -> Result<Int, Unreachable | TimedOut> requires { Wire, Wait } {
    timeout(5) {
        receive(send("slow", Effect<Slow>.Wait))
    }!
}`;

test("a call that nobody waits for any more is cut off, and the server sees that", async () => {
  const seen = [];
  const url = await new Promise((done) => {
    const server = createServer((req, res) => {
      seen.push("asked");
      res.on("close", () => seen.push(res.writableEnded ? "answered" : "cut off"));
    });
    servers.push(server);
    server.listen(0, "127.0.0.1", () => done(`http://127.0.0.1:${server.address().port}/`));
  });
  const until = async (what) => {
    while (seen.at(-1) !== what) await new Promise((go) => setTimeout(go, 5));
  };
  const Wait = { Sleep: () => until("asked").then(() => UNIT) };
  const init = { signal: new AbortController().signal };
  for (const options of [{}, { init }]) {
    const answer = await program(HURRIED).run("main", [], { ...fetchWire(url, options), Wait });
    assert.equal(formatValue(answer), "Err(TimedOut(5))");
    await until("cut off");
  }
  assert.deepEqual(seen, ["asked", "cut off", "asked", "cut off"]);
});

test("the server refuses what its effect does not declare", async () => {
  const { handle } = visits();
  const url = await listen(handle);
  const post = async (body, type = "application/json") => {
    const r = await fetch(url, { method: "POST", headers: { "content-type": type }, body });
    return `${r.status} ${await r.text()}`;
  };
  assert.equal(await post('{"operation":"visits.Count","arguments":{"page":"a"}}'), "200 40");
  assert.equal(await post('{"operation":"visits.Reset","arguments":{}}'), "400 unknown operation Reset");
  assert.equal(await post('{"operation":"Count","arguments":{"page":"a"}}'), "400 unknown operation Count");
  assert.equal(await post('{"operation":"visits.Count","arguments":{"page":1}}'), "400 expected string");
  assert.equal(await post('{"operation":"visits.Count","arguments":{"page":"a","page":"b"}}'), "400 duplicate field page");
  assert.equal(await post('{"operation":"Count"}'), "400 Expected an operation and its arguments");
  assert.equal(await post("{"), "400 Unexpected end of JSON");
  assert.equal(await post('{"operation":"visits.Count","arguments":{"page":"a"}}', "text/plain"), "415 Expected application/json");
  assert.equal((await fetch(url)).status, 405);
});

test("text that no Telos value can hold is refused, whichever side sends it", async () => {
  const answered = (body, init) => client(fetchWire("http://x/", { fetch: async () => new Response(body, init) }));
  assert.match(await answered('"\\ud83d"'), /^Err\(Unreachable\("Half a surrogate pair/);
  assert.equal(await answered('"\\ud83d\\ude00"'), 'Err(Unreachable("unexpected answer: expected integer"))');
  const cut = await answered("x".repeat(199) + "\u{1f600}", { status: 400 });
  assert.equal(cut, `Err(Unreachable("HTTP 400: ${"x".repeat(199)}"))`);

  const { handle } = visits();
  const post = async (body) => {
    const headers = { "content-type": "application/json" };
    const r = await handle(new Request("http://x/", { method: "POST", headers, body }));
    return `${r.status} ${await r.text()}`;
  };
  assert.match(await post('{"operation":"visits.Count","arguments":{"page":"\\ud83d"}}'), /^400 Half a surrogate pair/);
  assert.match(await post('{"operation":"\\ude00","arguments":{"page":"a"}}'), /^400 Half a surrogate pair/);

  // An object is the deepest of all in the module's own JSON.
  const objects = (depth) => '{"a":'.repeat(depth) + '"x"' + "}".repeat(depth);
  for (const [depth, reason] of [[158, "expected string"], [159, "Nested too deeply"], [1_500, "Nested too deeply"]]) {
    assert.equal(await post(`{"operation":"visits.Count","arguments":{"page":${objects(depth)}}}`), `400 ${reason}`);
  }
  for (const [depth, reason] of [[160, "unexpected answer: expected integer"], [161, "Nested too deeply"], [1_500, "Nested too deeply"]]) {
    assert.equal(await answered(objects(depth)), `Err(Unreachable("${reason}"))`);
  }
});

test("the caller's own headers and fetch are used", async () => {
  const seen = [];
  const wire = fetchWire("https://example.test/visits", {
    init: { headers: { authorization: "token" }, credentials: "include" },
    fetch: async (to, init) => {
      seen.push([String(to), init.method, init.headers.get("authorization"), init.headers.get("content-type"), init.credentials]);
      return new Response("1");
    },
  });
  assert.equal(await client(wire), 'Ok("1 visits, then 1")');
  assert.deepEqual(seen[0], ["https://example.test/visits", "POST", "token", "application/json", "include"]);
});

test("a decimal kept by std/json reaches the host without a Number conversion", () => {
  const reader = program(`
import std/json
import std/json {Json, Invalid}
fn read(body: String) -> Result<Json, Invalid> { json.parse(body) }
`);
  const value = reader.call("read", "[9007199254740993.0,1e-400]");
  assert.equal(value.tag, "Ok");
  assert.equal(printJson(value.fields[0]), "[90071992547409930e-1,1e-400]");
});

test("Json text keeps integers, floats and repeated members", () => {
  for (const text of [
    "null", "true", "[]", "{}", '"a\\"\\\\\\n"', "9007199254740993", "-0.0", "1.0", "1e300", "0.1",
    '{"a":1,"a":2.0,"b":[{"c":[null,false]}]}', '{"__proto__":1}',
  ]) assert.equal(printJson(parseJson(text)), text);
  assert.equal(printJson(parseJson(' { "x" : [ 1 , -2.50 , 1E2 ] } ')), '{"x":[1,-2.5,100.0]}');
  assert.equal(printJson(parseJson('"\\u00e9\\ud83d\\ude00"')), '"é😀"');
  for (const text of ["", " ", "01", "1.", "+1", ".5", "[1,]", "{,}", '{"a"}', "{a:1}", "tru", "nullx", '"\n"', '"\\x"', "1 2", "[1", "1e999", "NaN"]) {
    assert.throws(() => parseJson(text), SyntaxError, text);
  }
  assert.throws(() => parseJson("[".repeat(1e6)), RangeError);
  // The journal of an actor is read like this, so it takes a text and nothing else.
  assert.deepEqual(["1", '"a"'].map(parseJson).map(printJson), ["1", '"a"']);
  assert.throws(() => printJson(1n), /Expected a Json value/);
});

const FAILING = `
import std/json {Json}
import std/codec {DecodeError}
import std/protocol {Protocol, perform_encoded}
import std/remote {Wire, Unreachable, send, receive}
import std/string

error Missing(id: Int)

effect Posts =
    | Fetch(id: Int) -> Result<String, Missing>

impl Remote for Posts {
    Fetch(id), resume => match receive(send("posts", Effect<Posts>.Fetch(id))) {
        Ok(answer) => resume(answer)
        Err(e) => Err(e)
    }
    return(value) => Ok(value)
}

fn serve(operation: String, arguments: Json) -> Result<Json, DecodeError> requires Posts {
    match string.split_once(operation, ".") {
        Some(("posts", own)) => {
            let request = Protocol<Posts>.request(own, arguments)!
            perform_encoded(request)
        }
        _ => DecodeError("unknown operation {operation}")
    }
}

fn title(id: Int) -> String requires Posts {
    match Posts.Fetch(id) {
        Ok(text) => text
        Err(Missing(n)) => "no post {n}"
    }
}

fn client() -> Result<(String, String), Unreachable> requires Wire {
    (title(1), title(2)) given Remote
}
`;

test("an operation that can fail fails in the calling program", async () => {
  const posts = program(FAILING);
  const handlers = { Posts: { Fetch: (id) => (id === 1n ? ok("one") : err(errorValue("Missing", id))) } };
  const url = await listen(wireHandler((operation, args) => posts.run("serve", [operation, args], handlers)));
  const replies = [];
  const recorded = async (...request) => {
    const response = await fetch(...request);
    replies.push(await response.clone().text());
    return response;
  };
  const answer = await posts.run("client", [], fetchWire(url, { fetch: recorded }));
  assert.equal(formatValue(answer), 'Ok(("one", "no post 2"))');
  assert.deepEqual(replies.map((text) => JSON.parse(text)), [{ Ok: "one" }, { Err: { Missing: 2 } }]);
  assert.equal(WIRE, "Wire@std/remote");
});
