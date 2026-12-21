# Telos TextMate grammar

`telos.tmLanguage.json` is a TextMate grammar for Telos, scope `source.telos`, for `.telos`
files. It is one self-contained JSON file with no includes from other grammars, so anything that
reads TextMate grammars can use it: GitHub (through Linguist), VS Code, Sublime Text, Shiki and
other web highlighters.

Editors that run Tree-sitter (Zed, Neovim, Helix) should use `tree-sitter-telos` instead: it
parses the whole program, so it is exact where this grammar has to guess.

The JSON is generated. Edit `src/grammar.ts`, then run `mise run syntax:generate` and commit
both files; a test fails when they disagree.

## Where it comes from

- Tokens follow the lexer, `crates/telos-syntax/src/lexer.rs`: the 18 reserved words, the
  operators (longest match first, so `|>`, `??`, `?>`, `!?`, `..`, `+=` are one token each),
  decimal `Int` and `Float` literals, `//` line comments (there are no block comments), strings
  that end at the end of their line, and the characters the lexer rejects.
- Contextual words follow the parser, `crates/telos-syntax/src/parser.rs`: `type`, `error`,
  `machine`, `import`, `pub` and `opaque` at the start of a declaration; `state =` and `initial`
  inside a machine; `catch {` after an expression.
- Scopes follow `tree-sitter-telos` and the Zed highlight queries, so a theme colours a program
  much the same in both.

## Scopes

| Telos | Scope |
| --- | --- |
| `// comment` | `comment.line.double-slash` |
| `"text"`, `\n` `\t` `\"` `\\` `\{` | `string.quoted.double`, `constant.character.escape` |
| `"{user.name}"` | `meta.interpolation` with `variable.other.readwrite` / `variable.other.property` |
| `42`, `1.5` | `constant.numeric.integer`, `constant.numeric.float` |
| `true`, `false` | `constant.language.boolean` |
| `fn`, `let`, `mut`, `effect`, `impl`, `type`, `error`, `machine`, `state` | `storage.type.*` |
| `pub`, `opaque` | `storage.modifier.*` |
| `match`, `catch`, `for`, `in`, `while`, `loop`, `return`, `break`, `continue`, `import` | `keyword.control.*` |
| `requires`, `given`, `as`, `for` (impl/machine), `initial` | `keyword.other.*` |
| `fn name`, `impl name`, `machine name` | `entity.name.function`, `.impl`, `.machine` |
| `f(x)`, `List.get(x)`, `Counter.Next` | `entity.name.function.call`, `.member`, `.operation` |
| `effect E`, `error E`, `type T`, a case `\| A(..)` | `entity.name.type.effect`, `.error`, `entity.name.type`, `.variant` |
| `Int Float String Bool Unit Never List Option Result` | `support.type.builtin` |
| other capitalised names | `entity.name.type` |
| parameters, `let`/`mut`/`for`/`as` bindings | `variable.parameter`, `variable.other.definition` |
| `name:` fields, `.field` | `variable.other.property` |
| `[k]` row labels | `entity.name.label` |
| `_` | `variable.language.hole` |
| `\|>` `<\|` `<-`, `->`, `=>` | `keyword.operator.pipe`, `.arrow`, `.arrow.fat` |
| postfix `!` `!?`, `? {`, `??`, `?>`, `..` | `keyword.operator.propagate`, `.conditional`, `.fallback`, `.conditional.reverse`, `.range` / `.spread` |
| characters the lexer rejects, `'`, `{n + 1}` in a string | `invalid.illegal.*` |

Declaration heads are wrapped in `meta.function`, `meta.impl`, `meta.machine` and `meta.effect`,
with `meta.parameters`, `meta.type-arguments` and `meta.requires` inside. Plain variable uses
(`x` in `x + 1`) have no scope beyond `source.telos`, as in most TextMate grammars.

## Limits

A TextMate grammar matches regular expressions line by line; it has no parse tree. Where Telos
needs one, the grammar guesses:

- **`<` and `?`.** `<` right after a name opens type arguments (`List<Int>`); with a space it is
  a comparison. So `a<b` is read as type arguments. `Int?` before `>` is an optional type, not the
  `?>` operator.
- **Unclosed heads.** A declaration head, parameter list or type-argument list that is not closed
  stays open until the next line that starts a declaration at column 0 (`fn`, `effect`, `impl`,
  `type`, `error`, `machine`, `import`, with `pub`/`opaque`). Broken code colours oddly up to
  there and no further. An `effect` declaration likewise runs until the next one.
- **Contextual words.** `state =` and `initial` are keywords only at the start of a line;
  `initial(x)` and `initial = x` stay a call and a binding. `type`, `error` and `machine` are
  keywords only where a declaration starts. `catch` is a keyword only before `{`.
- **Operations vs constructors.** `Counter.Next` and a clause `Next(x) =>` after a comma are
  operations; a bare capitalised name at the start of a clause (`Next => …`) cannot be told apart
  from a constructor pattern, so it is `entity.name.type`.
- **Interpolation.** Only a name or a field path may be interpolated (`"{a.b}"`); anything else
  inside `{}` is marked illegal, as the parser rejects it. `\{` is a literal brace.
- **Strings** end at the end of their line, like the lexer's (an unterminated string is an
  error there).

## Tests

`mise run syntax:check` installs the test packages (`syntaxes/package.json`, isolated from the
root package) and runs:

- `test/grammar.test.ts`: the scope of each construct above on the real engine (vscode-textmate
  on Oniguruma, the pair VS Code uses), the recovery after broken heads, and that the JSON is what
  `src/grammar.ts` generates.
- `test/corpus.test.ts`: every Telos sample in the repository, each `.telos` file and each
  ```` ```telos ```` fence in Markdown (about 700 samples, 21 000 lines). Each must tokenize
  without hitting the per-line time limit, leave no region open before the next declaration, and
  have no illegal token except in the cases that test a rejection.

To see what the grammar does with a file: `mise run syntax:tokens examples/atm.telos`.

## Using it

- **GitHub** highlights a language through [Linguist](https://github.com/github-linguist/linguist),
  which takes grammars from public repositories it vendors. Telos would need a Linguist entry
  (`languages.yml`: name, `.telos` extension, `tm_scope: source.telos`) and this grammar
  vendored from a public repository; Linguist asks that a language be in use in a few hundred
  repositories first. Until then GitHub shows `.telos` files as plain text.
- **VS Code**: an extension that contributes `telos.tmLanguage.json` under `grammars` with
  `"scopeName": "source.telos"` and a `telos` language for `.telos`.
- **Shiki** (and so most static-site highlighters): load the JSON as a custom language with
  `name: "telos"`.
