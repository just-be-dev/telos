// Token scopes of telos.tmLanguage.json on the real TextMate engine.
import { describe, expect, it, layer } from "@effect/vitest";
import * as Effect from "effect/Effect";
import { readFileSync } from "node:fs";
import { grammarJson } from "../src/grammar.ts";
import {
  GRAMMAR_PATH,
  layer as textMateLayer,
  SCOPE,
  TextMate,
  type Token,
} from "../src/textmate.ts";

const tokenize = (text: string) => TextMate.use((tm) => tm.tokenize(text));

/** Scopes of a token, without the root and the `.telos` suffix. */
const scopesOf = (token: Token): Array<string> =>
  token.scopes.filter((s) => s !== SCOPE).map((s) => s.replace(/\.telos$/, ""));

/** The innermost scope of the first token whose text is `needle` (spaces trimmed). */
const scopeOf = (text: string, needle: string) =>
  Effect.map(tokenize(text), (result) => {
    const found = result.tokens.find((t) => t.text.trim() === needle);
    if (found === undefined) return `<no token ${JSON.stringify(needle)}>`;
    return scopesOf(found).at(-1) ?? "<root>";
  });

/** `[source, token, expected innermost scope]`; the first token with that text. */
type Case = readonly [source: string, token: string, scope: string];

const check = (cases: ReadonlyArray<Case>) =>
  Effect.forEach(cases, ([source, token, scope]) =>
    Effect.map(scopeOf(source, token), (actual) => ({ source, token, actual, scope })),
  ).pipe(
    Effect.map((rows) => {
      const wrong = rows.filter((r) => r.actual !== r.scope);
      expect(
        wrong.map((r) => `${r.source}  ${r.token}: ${r.actual}, want ${r.scope}`).join("\n"),
      ).toBe("");
    }),
  );

describe("telos.tmLanguage.json", () => {
  it("is a TextMate grammar for source.telos and .telos files", () => {
    const grammar = JSON.parse(readFileSync(GRAMMAR_PATH, "utf8"));
    expect(grammar.scopeName).toBe(SCOPE);
    expect(grammar.fileTypes).toEqual(["telos"]);
    // GitHub's linguist and VS Code both read only JSON: no includes outside the file.
    expect(JSON.stringify(grammar)).not.toMatch(/"include":\s*"(?!#|\$self|\$base)/);
  });

  it("is what src/grammar.ts generates (run `npm run generate` after editing it)", () => {
    expect(readFileSync(GRAMMAR_PATH, "utf8")).toBe(grammarJson());
  });
});

layer(textMateLayer)("tokens", (it) => {
  it.effect("comments: line comments only, none inside strings", () =>
    check([
      ["// hi", "//", "punctuation.definition.comment"],
      ["// hi", "hi", "comment.line.double-slash"],
      ["let x = 1 // after", "after", "comment.line.double-slash"],
      ['"a // b"', "a // b", "string.quoted.double"],
    ]),
  );

  it.effect("literals", () =>
    check([
      ["let n = 42", "42", "constant.numeric.integer"],
      ["let f = 1.5", "1.5", "constant.numeric.float"],
      ["let b = true", "true", "constant.language.boolean"],
      ['let s = "a\\n"', "\\n", "constant.character.escape"],
      ['let s = "\\{x}"', "\\{", "constant.character.escape"],
      ["let s = 'x'", "'", "invalid.illegal.character"],
    ]),
  );

  it.effect("string interpolation: a name or a field path, anything else is illegal", () =>
    Effect.gen(function* () {
      yield* check([
        ['"hi {user.name}!"', "{", "punctuation.section.interpolation.begin"],
        ['"hi {user.name}!"', "user", "variable.other.readwrite"],
        ['"hi {user.name}!"', "name", "variable.other.property"],
        ['"{n + 1}"', "{", "invalid.illegal.interpolation"],
      ]);
      const after = yield* scopeOf('"{a}" + x', "+");
      expect(after).toBe("keyword.operator.arithmetic");
    }),
  );

  it.effect("an unterminated string ends at the end of its line, like the lexer's", () =>
    Effect.gen(function* () {
      const result = yield* tokenize('let s = "one\nfn real() {}');
      const real = result.tokens.find((t) => t.text === "real");
      expect(real && scopesOf(real)).toEqual(["meta.function", "entity.name.function"]);
      expect(result.finalDepth).toBe(1);
    }),
  );

  it.effect("keywords and bindings", () =>
    check([
      ["let x = 1", "let", "storage.type.let"],
      ["let x = 1", "x", "variable.other.definition"],
      ["mut x = 1", "mut", "storage.type.mut"],
      ["let f: fn<A>(A) -> A = id", "fn", "storage.type.function"],
      ["let f: fn<A>(A) -> A = id", "<", "punctuation.definition.typeparameters.begin"],
      ["let f: fn<A>(A) -> A = id", "A", "entity.name.type"],
      ["while x { 1 }", "while", "keyword.control.loop"],
      ["loop { break }", "break", "keyword.control.flow"],
      ["match x { _ => 1 }", "match", "keyword.control.match"],
      ["match x { _ => 1 }", "_", "variable.language.hole"],
      ["for n in xs { n }", "for", "keyword.control.loop.for"],
      ["for n in xs { n }", "n", "variable.other.definition"],
      ["for n in xs { n }", "in", "keyword.control.loop.in"],
      ["return x", "return", "keyword.control.flow"],
      ["catch(x)", "catch", "entity.name.function.call"],
      ["run(x) given Handler as h", "given", "keyword.other.given"],
      ["run(x) given Handler as h", "Handler", "entity.name.function.call"],
      ["run(x) given Handler as h", "h", "variable.other.definition"],
      ["run(x) given handlers.Fixed(1)", "Fixed", "entity.name.function.call"],
      ["run(x) given handlers.Fixed(1)", "handlers", "<root>"],
      ["pub import a/b {c as d}", "import", "keyword.control.import"],
      ["pub import a/b {c as d}", "pub", "storage.modifier.pub"],
      ["pub import a/b {c as d}", "a", "entity.name.namespace"],
      ["pub import a/b {c as d}", "d", "variable.other.definition"],
      ["import a/b.{c}", "b", "entity.name.namespace"],
      ["import a/b.{c as d}", "d", "variable.other.definition"],
      ["import ..{c}", "..", "entity.name.namespace"],
      ["import https://a.b/c-d?e=1 {f} // g", "a.b", "entity.name.namespace"],
      ["import https://a.b/c-d?e=1 {f} // g", "c-d?e=1", "entity.name.namespace"],
      ["import https://a.b/c-d?e=1 {f} // g", "g", "comment.line.double-slash"],
      ["import std // library", "library", "comment.line.double-slash"],
      ['import "a {b}/c" as d', '"a {b}/c"', "string.quoted.double"],
    ]),
  );

  it.effect("operators, longest first", () =>
    check([
      ["a |> f", "|>", "keyword.operator.pipe"],
      ["f <| a", "<|", "keyword.operator.pipe"],
      ["a ?? b", "??", "keyword.operator.fallback"],
      ["a ?> b", "?>", "keyword.operator.conditional.reverse"],
      ["a ? { b }", "?", "keyword.operator.conditional"],
      ["f(x)!", "!", "keyword.operator.propagate"],
      ["f(x)!?", "!?", "keyword.operator.propagate"],
      ["a == b", "==", "keyword.operator.comparison"],
      ["a != b", "!=", "keyword.operator.comparison"],
      ["a <= b", "<=", "keyword.operator.comparison"],
      ["a < b", "<", "keyword.operator.comparison"],
      ["a && b", "&&", "keyword.operator.logical"],
      ["n += 1", "+=", "keyword.operator.assignment.compound"],
      ["1..9", "..", "keyword.operator.range"],
      ["{ ..r, a: 1 }", "..", "keyword.operator.spread"],
      ["x => y", "=>", "keyword.operator.arrow.fat"],
      ["a % b", "%", "keyword.operator.arithmetic"],
    ]),
  );

  it.effect("calls, members and operations", () =>
    check([
      ["f(1)", "f", "entity.name.function.call"],
      ["List.get(xs, 1)", "List", "support.type.builtin"],
      ["List.get(xs, 1)", "get", "entity.name.function.member"],
      ["Counter.Next", "Next", "entity.name.function.operation"],
      ["user.name", "name", "variable.other.property"],
      ["Ok(1)", "Ok", "entity.name.type"],
      ["Option<Int>", "Option", "support.type.builtin"],
      ["Ready(1)", "Ready", "entity.name.type"],
      ["{ name: 1 }", "name", "variable.other.property"],
      ["{ [k]: T }", "k", "entity.name.label"],
      ["xs[i]", "i", "<root>"],
    ]),
  );

  it.effect("an implementation for any effect, and the effect a use names", () =>
    check([
      ["impl Logged<F> for F requires { Log, F } {", "Logged", "entity.name.function.impl"],
      ["    [k](args), resume => resume(1)", "k", "entity.name.label"],
      ["    [k] => 1", "=>", "keyword.operator.arrow.fat"],
      ["let n = f() given Logged<Visits>", "Logged", "entity.name.function.call"],
      ["let n = f() given Logged<Visits>", "Visits", "entity.name.type"],
      ["let n = f() given logged<Visits>()", "logged", "entity.name.function.call"],
      ["let n = Logged<Reader<String>>(1)", "Logged", "entity.name.function.call"],
      ["let b = count < Limit", "<", "keyword.operator.comparison"],
    ]),
  );

  it.effect("the parameters of a trailing closure, between bars", () =>
    check([
      ["fold(xs, 0) |sum, n| { a }", "|", "punctuation.section.parameters.begin"],
      ["fold(xs, 0) |sum, n| { a }", "sum", "variable.parameter"],
      ["fold(xs, 0) |sum, n| { a }", "n", "variable.parameter"],
      ["ui.on_key |key: String| { a }", "key", "variable.parameter"],
      ["ui.on_key |key: String| { a }", "String", "support.type.builtin"],
      ["Machine<Gate>(Locked) |state, request| { a }", "request", "variable.parameter"],
      ["each(xs) |(x, y)| { a }", "y", "variable.parameter"],
      ["each(xs) |(Left(x) | Right(x))| { a }", "|", "punctuation.section.parameters.begin"],
      ["ready() || { true }", "||", "keyword.operator.logical"],
      ["Dot | Line => { a }", "|", "punctuation.separator.alternative"],
      ["Dot | Line => a() || { b }", "|", "punctuation.separator.alternative"],
    ]),
  );

  it.effect("declarations", () =>
    check([
      ["fn add(a: Int, b: Int) -> Int { a + b }", "add", "entity.name.function"],
      ["fn add(a: Int, b: Int) -> Int { a + b }", "a", "variable.parameter"],
      ["fn add(a: Int, b: Int) -> Int { a + b }", "Int", "support.type.builtin"],
      ["fn f() -> Int requires {Random, Log} { 1 }", "requires", "keyword.other.requires"],
      ["fn f() -> Int requires {Random, Log} { 1 }", "Random", "entity.name.type"],
      ["fn id<T>(x: T) -> T { x }", "T", "entity.name.type"],
      ["type Point = { x: Int, y: Int }", "Point", "entity.name.type"],
      ["type Point = { x: Int, y: Int }", "x", "variable.other.property"],
      ["type Shape = | Dot | Box(w: Int)", "Box", "entity.name.type.variant"],
      ["type Shape = Dot | Box(w: Int)", "Dot", "entity.name.type.variant"],
      ["type Shape = Dot | Box(w: Int)", "Box", "entity.name.type.variant"],
      ["type Tree<T> = Node(T) | Leaf", "Node", "entity.name.type.variant"],
      ["type Tree<T> = Node(T) | Leaf", "Leaf", "entity.name.type.variant"],
      ["pub opaque type Id = Id(String)", "opaque", "storage.modifier.opaque"],
      ["pub opaque type Id = | Id(String)", "opaque", "storage.modifier.opaque"],
      ["error Oops(reason: String)", "Oops", "entity.name.type.error"],
      ["effect Log = | Write(text: String) -> ()", "Log", "entity.name.type.effect"],
      ["effect Log = | Write(text: String) -> ()", "Write", "entity.name.function.operation"],
      ["impl Console for Log { Write(t) => 1 }", "impl", "storage.type.impl"],
      ["impl Console for Log { Write(t) => 1 }", "Console", "entity.name.function.impl"],
      ["impl Console for Log { Write(t) => 1 }", "for", "keyword.other.for"],
      ["impl Console for Log { Write(t) => 1 }", "Log", "entity.name.type"],
      ["impl Of<T>(x: T) for Log { }", "Of", "entity.name.function.impl"],
      ["impl Show<Int> { }", "Show", "entity.name.type"],
      ["impl console() for Log { Write(t) => 1 }", "console", "entity.name.function.impl"],
      ["(Locked, ATM.Withdraw(n)) => 1", "Locked", "entity.name.type"],
      ["(Locked, ATM.Withdraw(n)) => 1", "ATM", "entity.name.type"],
      ["(Locked, ATM.Withdraw(n)) => 1", "Withdraw", "entity.name.function.operation"],
      ["fn f() {\n    machine(1)\n}", "machine", "entity.name.function.call"],
      ["machine M", "M", "entity.name.type"],
      ["machine M", "machine", "<root>"],
      ["fn f() {\n    state = Idle\n}", "state", "<root>"],
      ["fn f() {\n    initial\n}", "initial", "<root>"],
    ]),
  );

  it.effect("generic types: Int? before > is a type, not the ?> operator", () =>
    Effect.gen(function* () {
      const source = "fn f(xs: List<Int?>) -> Int { 1 }\nfn g() { 2 }";
      expect(yield* scopeOf(source, "?")).toBe("keyword.operator.optional");
      expect(yield* scopeOf(source, ">")).toBe("punctuation.definition.typeparameters.end");
      expect(yield* scopeOf(source, "g")).toBe("entity.name.function");
      expect((yield* tokenize(source)).finalDepth).toBe(1);
    }),
  );

  it.effect("a tuple return type is not taken for parameters", () =>
    Effect.gen(function* () {
      const source = "fn f() -> (Int, Int) { (1, 2) }";
      const result = yield* tokenize(source);
      const second = result.tokens.filter((t) => t.text === "Int")[1];
      expect(second && scopesOf(second)).not.toContain("meta.parameters");
    }),
  );

  it.effect("a declaration resets whatever an unclosed head left open", () =>
    Effect.gen(function* () {
      for (const broken of [
        "fn f(a: Int",
        "effect E =\n    | A(",
        "type T = List<Int",
        "impl X( for E",
      ]) {
        const result = yield* tokenize(`${broken}\nfn next() { 1 }`);
        const next = result.tokens.find((t) => t.text === "next");
        expect(next && scopesOf(next), broken).toEqual(["meta.function", "entity.name.function"]);
      }
    }),
  );
});
