// The source of syntaxes/telos.tmLanguage.json. String.raw keeps the regexes
// readable; `npm run generate` writes the JSON, and a test fails when the
// committed JSON and this file disagree. Edit here, never the JSON.

const R = String.raw;
const ID = R`(?:[a-z][A-Za-z0-9_]*|_[A-Za-z0-9_]+)`;
const UP = R`[A-Z][A-Za-z0-9_]*`;
const KEYWORDS =
  "effect|impl|for|fn|let|mut|requires|as|match|given|true|false|return|break|continue|loop|while|in";
const NAME = R`(?!(?:${KEYWORDS})\b)${ID}`;
// A declaration that starts a line at column 0: where an unclosed head or
// parameter list gives up.
const TOP = R`(?=^(?:pub\s+)?(?:opaque\s+)?(?:fn|effect|impl|type|error|machine|actor|import)\b)`;

export const grammar = {
  $schema: "https://raw.githubusercontent.com/martinring/tmlanguage/master/tmlanguage.json",
  name: "Telos",
  scopeName: "source.telos",
  fileTypes: ["telos"],
  comment:
    "Telos (https://telos.just-be.dev). Grounded in blood/syntax/lexer.blood (tokens), blood/syntax/parser.blood (contextual words) and tree-sitter-telos. See syntaxes/README.md for the scopes and the limits of a line-based grammar.",
  patterns: [{ include: "#code" }],
  repository: {
    code: {
      patterns: [
        { include: "#comment" },
        { include: "#string" },
        { include: "#import" },
        { include: "#modifiers" },
        { include: "#type-declaration" },
        { include: "#error-declaration" },
        { include: "#effect-declaration" },
        { include: "#machine-head" },
        { include: "#actor-head" },
        { include: "#actor-messages" },
        { include: "#impl-head" },
        { include: "#function-head" },
        { include: "#lambda" },
        { include: "#requires" },
        { include: "#bindings" },
        { include: "#machine-items" },
        { include: "#actor-items" },
        { include: "#clause-operations" },
        { include: "#keywords" },
        { include: "#numbers" },
        { include: "#field-label" },
        { include: "#type-arguments" },
        { include: "#names" },
        { include: "#operators" },
        { include: "#punctuation" },
        { include: "#illegal" },
      ],
    },

    comment: {
      comment: "Only line comments: the lexer has no block comments.",
      match: R`(//).*$`,
      name: "comment.line.double-slash.telos",
      captures: { 1: { name: "punctuation.definition.comment.telos" } },
    },

    string: {
      comment:
        "A string ends at its closing quote or, unterminated (a lexer error), at the end of the line: strings never span lines.",
      name: "string.quoted.double.telos",
      begin: '"',
      beginCaptures: { 0: { name: "punctuation.definition.string.begin.telos" } },
      end: R`(")|$`,
      endCaptures: { 1: { name: "punctuation.definition.string.end.telos" } },
      patterns: [
        { match: R`\\[nt"\\{]`, name: "constant.character.escape.telos" },
        { match: R`\\.?`, name: "invalid.illegal.unknown-escape.telos" },
        {
          comment: "{name} or {name.field...}: lower-case names that are not keywords, no spaces.",
          match: R`(\{)(${NAME})((?:\.${NAME})*)(\})`,
          name: "meta.interpolation.telos",
          captures: {
            1: { name: "punctuation.section.interpolation.begin.telos" },
            2: { name: "variable.other.readwrite.telos" },
            3: {
              patterns: [
                { match: R`\.`, name: "punctuation.accessor.telos" },
                { match: ID, name: "variable.other.property.telos" },
              ],
            },
            4: { name: "punctuation.section.interpolation.end.telos" },
          },
        },
        {
          comment: "Any other { is a lexer error; write \\{ for a literal brace.",
          match: R`\{`,
          name: "invalid.illegal.interpolation.telos",
        },
      ],
    },

    import: {
      comment:
        "import counters/local   import counters/local as c   import counters/local {a, B as C}. The path is one text up to white space or a brace, or in quotes without interpolation. Older programs have a dot before the brace.",
      match: R`^\s*(?:(pub)\s+)?(import)[ \t]+(?:((?!//)[^\s{"]+?)(?=(?<!\.)\.\{|\{|\s|$)|("(?:[^"\\]|\\.)*"))`,
      captures: {
        1: { name: "storage.modifier.pub.telos" },
        2: { name: "keyword.control.import.telos" },
        3: {
          name: "entity.name.namespace.telos",
          patterns: [{ match: "/", name: "punctuation.separator.path.telos" }],
        },
        4: { name: "string.quoted.double.telos" },
      },
    },

    modifiers: {
      comment: "pub and opaque are contextual: pub starts an item, opaque comes before type.",
      patterns: [
        { match: R`^\s*(pub)(?=\s)`, captures: { 1: { name: "storage.modifier.pub.telos" } } },
        {
          match: R`\b(opaque)(?=\s+type\b)`,
          captures: { 1: { name: "storage.modifier.opaque.telos" } },
        },
      ],
    },

    "type-declaration": {
      comment:
        "type is contextual: a declaration keyword only before an upper-case name. The tail is a first case without its |, which ( or | tells from a type.",
      match: R`(?:^|(?<=\bpub\s|\bopaque\s))\s*(type)\s+(${UP})(?:(<[^<>=]*>)?\s*(=)\s*(${UP})(?=\(|\s*\|))?`,
      captures: {
        1: { name: "storage.type.type.telos" },
        2: { name: "entity.name.type.telos" },
        3: { patterns: [{ include: "#type-arguments" }] },
        4: { name: "keyword.operator.assignment.telos" },
        5: { name: "entity.name.type.variant.telos" },
      },
    },

    "error-declaration": {
      comment:
        "error is contextual: a declaration keyword only at the start of an item, before an upper-case name.",
      match: R`(?:^|(?<=\bpub\s))\s*(error)\s+(${UP})`,
      captures: {
        1: { name: "storage.type.error.telos" },
        2: { name: "entity.name.type.error.telos" },
      },
    },

    "effect-declaration": {
      comment:
        "effect Name<...> = | Op(p: T) -> R | ..Other, and a machine's inline effect = | .... The declaration lasts while lines start with |, a comment or nothing, or are indented (a top-level one ends at the next item at column 0, an inline one at state).",
      begin: R`\b(effect)\b(?:\s+(${UP}))?`,
      beginCaptures: {
        1: { name: "storage.type.effect.telos" },
        2: { name: "entity.name.type.effect.telos" },
      },
      end: R`^(?=[^\s|/])|^(?=\s*(?:state|initial)\b)`,
      name: "meta.effect.telos",
      patterns: [{ include: "#operations" }],
    },

    "actor-messages": {
      comment:
        "message = | Say(text: String) | History -> List<String> in an actor, up to its state, its other items or its first clause.",
      begin: R`^\s*(message)\s*(?==(?![=>]))`,
      beginCaptures: { 1: { name: "storage.type.message.telos" } },
      end: R`^(?=[^\s|/])|^(?=\s*(?:(?:state|given|mut|let)\b|${UP}.*=>))`,
      name: "meta.effect.telos",
      patterns: [{ include: "#operations" }],
    },

    operations: {
      patterns: [
        { include: "#comment" },
        {
          match: R`(?:^\s*|(?<==)\s*)(\|)\s*(\.\.)`,
          captures: {
            1: { name: "punctuation.separator.alternative.telos" },
            2: { name: "keyword.operator.spread.telos" },
          },
        },
        {
          match: R`^\s*(\|)\s*(${UP}|${ID})\b`,
          captures: {
            1: { name: "punctuation.separator.alternative.telos" },
            2: { name: "entity.name.function.operation.telos" },
          },
        },
        {
          match: R`(?<==)\s*(\|)?\s*(${UP}|${ID})\b`,
          captures: {
            1: { name: "punctuation.separator.alternative.telos" },
            2: { name: "entity.name.function.operation.telos" },
          },
        },
        { include: "#parameter-name" },
        { include: "#code" },
      ],
    },

    "function-head": {
      comment:
        "fn name<T>(params): the head ends after the parameter list, so a tuple return type is not taken for parameters.",
      begin: R`\b(fn)\s+(${NAME})`,
      beginCaptures: {
        1: { name: "storage.type.function.telos" },
        2: { name: "entity.name.function.telos" },
      },
      end: R`(?<=\))|(?=[{}])|${TOP}`,
      name: "meta.function.telos",
      patterns: [
        { include: "#comment" },
        { include: "#type-arguments" },
        { include: "#parameters" },
      ],
    },

    "impl-head": {
      comment:
        "impl<T> Name(params) for Effect requires E, impl Name for Effect, or impl Effect, up to the body's {.",
      begin: R`\b(impl)\b`,
      beginCaptures: { 1: { name: "storage.type.impl.telos" } },
      end: R`(?=[{}])|${TOP}`,
      name: "meta.impl.telos",
      patterns: [
        {
          match: R`\b(?:${UP}|${NAME})(?=\s*(?:<[^<>()]*>)?\s*(?:\(|for\b))`,
          name: "entity.name.function.impl.telos",
        },
        { include: "#head" },
      ],
    },

    "machine-head": {
      comment: "machine is contextual: an item keyword at the start of a line, before a name.",
      begin: R`(?:^|(?<=\bpub\s))\s*(machine)\s+(${UP}|${NAME})`,
      beginCaptures: {
        1: { name: "storage.type.machine.telos" },
        2: { name: "entity.name.function.machine.telos" },
      },
      end: R`(?=[{}])|${TOP}`,
      name: "meta.machine.telos",
      patterns: [{ include: "#head" }],
    },

    "actor-head": {
      comment: "actor is contextual: an item keyword at the start of a line, before a name.",
      begin: R`(?:^|(?<=\bpub\s))\s*(actor)\s+(${UP})`,
      beginCaptures: {
        1: { name: "storage.type.actor.telos" },
        2: { name: "entity.name.type.actor.telos" },
      },
      end: R`(?=[{}])|${TOP}`,
      name: "meta.actor.telos",
      patterns: [{ include: "#head" }],
    },

    head: {
      patterns: [
        { include: "#comment" },
        { match: R`\b(for)\b`, name: "keyword.other.for.telos" },
        { include: "#type-arguments" },
        { include: "#parameters" },
        { include: "#code" },
      ],
    },

    parameters: {
      begin: R`\(`,
      beginCaptures: { 0: { name: "punctuation.section.parameters.begin.telos" } },
      end: R`\)|${TOP}`,
      endCaptures: { 0: { name: "punctuation.section.parameters.end.telos" } },
      name: "meta.parameters.telos",
      patterns: [
        { include: "#comment" },
        { include: "#parameter-name" },
        { match: R`\b${NAME}\b(?=\s*(?:[,)]|$))`, name: "variable.parameter.telos" },
        { include: "#parameter-group" },
        { include: "#code" },
      ],
    },

    "parameter-name": {
      match: R`\b(${NAME})\s*(:)`,
      captures: {
        1: { name: "variable.parameter.telos" },
        2: { name: "punctuation.separator.colon.telos" },
      },
    },

    "parameter-group": {
      comment: "A tuple pattern or tuple type inside a parameter list.",
      begin: R`\(`,
      beginCaptures: { 0: { name: "punctuation.section.parens.begin.telos" } },
      end: R`\)|${TOP}`,
      endCaptures: { 0: { name: "punctuation.section.parens.end.telos" } },
      patterns: [
        { include: "#parameter-name" },
        { match: R`\b${NAME}\b(?=\s*[,)])`, name: "variable.parameter.telos" },
        { include: "#parameter-group" },
        { include: "#code" },
      ],
    },

    lambda: {
      comment:
        "fn(a, b) { ... } and the function type fn(Int) -> Int; fn { ... } is a plain keyword.",
      patterns: [
        {
          begin: R`\b(fn)\s*(?=\()`,
          beginCaptures: { 1: { name: "storage.type.function.telos" } },
          end: R`(?<=\))|${TOP}`,
          patterns: [{ include: "#parameters" }],
        },
      ],
    },

    requires: {
      comment: "requires { A, B } is a row of effects, not a block.",
      patterns: [
        {
          begin: R`\b(requires)\s*(\{)`,
          beginCaptures: {
            1: { name: "keyword.other.requires.telos" },
            2: { name: "punctuation.section.row.begin.telos" },
          },
          end: R`\}|${TOP}`,
          endCaptures: { 0: { name: "punctuation.section.row.end.telos" } },
          name: "meta.requires.telos",
          patterns: [{ include: "#code" }],
        },
        { match: R`\brequires\b`, name: "keyword.other.requires.telos" },
      ],
    },

    bindings: {
      patterns: [
        {
          match: R`\b(?:(let)|(mut))\s+(${NAME})\b`,
          captures: {
            1: { name: "storage.type.let.telos" },
            2: { name: "storage.type.mut.telos" },
            3: { name: "variable.other.definition.telos" },
          },
        },
        {
          match: R`\b(for)\s+(${NAME})\s+(in)\b`,
          captures: {
            1: { name: "keyword.control.loop.for.telos" },
            2: { name: "variable.other.definition.telos" },
            3: { name: "keyword.control.loop.in.telos" },
          },
        },
        {
          comment:
            "e given Name, e given counters.Name(1), e given Name<Effect>: the implementation. A list in braces is code like any other.",
          match: R`\b(given)\s+((?:${NAME}\.)*)(${UP})\b(?!\.)`,
          captures: {
            1: { name: "keyword.other.given.telos" },
            2: { patterns: [{ include: "#names" }, { include: "#punctuation" }] },
            3: { name: "entity.name.function.call.telos" },
          },
        },
        {
          comment: "pattern as name, e given impl as name",
          match: R`\b(as)\s+(${NAME})\b`,
          captures: {
            1: { name: "keyword.other.as.telos" },
            2: { name: "variable.other.definition.telos" },
          },
        },
      ],
    },

    "machine-items": {
      comment: "state = ... and initial ... inside a machine; both words are contextual.",
      patterns: [
        {
          match: R`^\s*(state)\s*(?:(=)\s*(${UP})(?=\(|\s*\|)|(?==(?!=)))`,
          captures: {
            1: { name: "storage.type.state.telos" },
            2: { name: "keyword.operator.assignment.telos" },
            3: { name: "entity.name.type.variant.telos" },
          },
        },
        {
          comment:
            "initial then the initial state (any expression) at the start of a line; initial = x and initial(x) stay a name and a call.",
          match: R`^\s*(initial)\b(?!\s*=|\()`,
          captures: { 1: { name: "keyword.other.initial.telos" } },
        },
        {
          comment:
            "state = | Locked | Authenticated(..), type T = | A | B: the cases after = or at the start of a line. A first case without its | is matched with type or state.",
          match: R`(?:^\s*|(?<==)\s*)(\|)\s*(${UP})\b|(\|)\s*(${UP})\b(?=\s*(?:\(|\||$|//))`,
          captures: {
            1: { name: "punctuation.separator.alternative.telos" },
            2: { name: "entity.name.type.variant.telos" },
            3: { name: "punctuation.separator.alternative.telos" },
            4: { name: "entity.name.type.variant.telos" },
          },
        },
      ],
    },

    "actor-items": {
      comment:
        "state: T = first inside an actor, with the = on the same line, since a field is written the same way, and self before what an actor sends itself.",
      patterns: [
        {
          match: R`^\s*(state)(?=\s*:[^=]*=(?![=>]))`,
          captures: { 1: { name: "storage.type.state.telos" } },
        },
        { match: R`\bself(?=\.[A-Z])`, name: "variable.language.self.telos" },
      ],
    },

    "clause-operations": {
      comment:
        "The operation of a clause that the shape gives away: Op(x), k => in an impl, State, Op(x) => in a machine. A bare Op => looks like a match arm and stays a type.",
      patterns: [
        {
          match: R`^\s*(${UP}|${NAME})(?=\s*(?:\([^()]*\))?\s*,\s*(?:${NAME}|_)\s*=>)`,
          captures: { 1: { name: "entity.name.function.operation.telos" } },
        },
        {
          match: R`(,)\s*(${UP})(?=\s*(?:\([^()]*\))?\s*=>)`,
          captures: {
            1: { name: "punctuation.separator.comma.telos" },
            2: { name: "entity.name.function.operation.telos" },
          },
        },
      ],
    },

    keywords: {
      patterns: [
        { match: R`\b(?:return|break|continue)\b`, name: "keyword.control.flow.telos" },
        { match: R`\b(?:while|loop|for)\b`, name: "keyword.control.loop.telos" },
        { match: R`\bin\b`, name: "keyword.control.loop.in.telos" },
        { match: R`\bmatch\b`, name: "keyword.control.match.telos" },
        { match: R`\bgiven\b`, name: "keyword.other.given.telos" },
        { match: R`\bas\b`, name: "keyword.other.as.telos" },
        { match: R`\b(?:true|false)\b`, name: "constant.language.boolean.telos" },
        { match: R`\bfn\b`, name: "storage.type.function.telos" },
        { match: R`\blet\b`, name: "storage.type.let.telos" },
        { match: R`\bmut\b`, name: "storage.type.mut.telos" },
        { match: R`\beffect\b`, name: "storage.type.effect.telos" },
        { match: R`\bimpl\b`, name: "storage.type.impl.telos" },
      ],
    },

    numbers: {
      comment:
        "Decimal only: Int (digits) and Float (digits . digits). A leading - is an operator.",
      patterns: [
        { match: R`\b[0-9]+\.[0-9]+\b`, name: "constant.numeric.float.telos" },
        { match: R`\b[0-9]+\b`, name: "constant.numeric.integer.telos" },
      ],
    },

    "field-label": {
      comment:
        "[label] in a row or record: { [k]: T }, { [l](T) }, r.[k], [l](x) as m =>. xs[i] (after a name or bracket) is an index.",
      match: R`(?<![A-Za-z0-9_)\]?!])(\[)(${NAME}|${UP})(\])(?=\s*(?::|\(|as\b|[,}]))`,
      captures: {
        1: { name: "punctuation.definition.label.begin.telos" },
        2: { name: "entity.name.label.telos" },
        3: { name: "punctuation.definition.label.end.telos" },
      },
    },

    "type-arguments": {
      comment:
        "< directly after a name opens type arguments or parameters (Result<Int, E>, impl<T>, fn id<T>); a spaced < is a comparison. Ends at > or, unclosed, before = or the end of the line.",
      begin: R`(?<=[A-Za-z0-9_])(<)(?![=|\-<])`,
      beginCaptures: { 1: { name: "punctuation.definition.typeparameters.begin.telos" } },
      end: R`(>)|(?=[=;]|$)`,
      endCaptures: { 1: { name: "punctuation.definition.typeparameters.end.telos" } },
      name: "meta.type-arguments.telos",
      patterns: [
        { include: "#comment" },
        {
          comment:
            "Int? as the last argument: the ? belongs to the type, the > closes the list (not the ?> operator).",
          match: R`(?<=[A-Za-z0-9_>)\]])\?(?=>)`,
          name: "keyword.operator.optional.telos",
        },
        { include: "#field-label" },
        { include: "#lambda" },
        { include: "#requires" },
        { include: "#record-type" },
        { include: "#type-arguments" },
        { include: "#keywords" },
        { include: "#names" },
        { include: "#operators" },
        { include: "#punctuation" },
      ],
    },

    "record-type": {
      comment: "A record type or row inside type arguments: Map<{ [k]: T, ..R }>.",
      begin: R`\{`,
      beginCaptures: { 0: { name: "punctuation.section.braces.begin.telos" } },
      end: R`\}|$`,
      endCaptures: { 0: { name: "punctuation.section.braces.end.telos" } },
      patterns: [
        { include: "#field-label" },
        { include: "#type-arguments" },
        { include: "#keywords" },
        { include: "#names" },
        { include: "#operators" },
        { include: "#punctuation" },
      ],
    },

    names: {
      patterns: [
        {
          comment:
            "Logged<Visits>(1): an implementation called with the effect it answers. A name can hold one level of <...> inside, as in Logged<Reader<String>>(1).",
          match: R`\b(?:${UP}|${NAME})(?=<(?:${NAME}\.)*${UP}(?:<[^<>()]*>)?>\()`,
          name: "entity.name.function.call.telos",
        },
        {
          comment: "Counter.Next, Approval.Wait(text): an effect and one of its operations.",
          match: R`\b(${UP})(\.)(${UP})\b`,
          captures: {
            1: { patterns: [{ include: "#type-name" }] },
            2: { name: "punctuation.accessor.telos" },
            3: { name: "entity.name.function.operation.telos" },
          },
        },
        { include: "#type-name" },
        {
          comment: "A field name before a colon: record fields and labels, error and state fields.",
          match: R`\b(${NAME})\s*(?=:)`,
          captures: { 1: { name: "variable.other.property.telos" } },
        },
        {
          match: R`(\.)(${NAME})(?=\()`,
          captures: {
            1: { name: "punctuation.accessor.telos" },
            2: { name: "entity.name.function.member.telos" },
          },
        },
        {
          match: R`(\.)(${NAME})\b`,
          captures: {
            1: { name: "punctuation.accessor.telos" },
            2: { name: "variable.other.property.telos" },
          },
        },
        {
          comment: "A call: the argument list opens on the callee's line, directly after it.",
          match: R`\b${NAME}(?=\()`,
          name: "entity.name.function.call.telos",
        },
        {
          comment: "_ alone: a hole in arguments, a wildcard in patterns, an inferred type.",
          match: R`\b_\b`,
          name: "variable.language.hole.telos",
        },
      ],
    },

    "type-name": {
      patterns: [
        {
          match: R`\b(?:Int|Float|String|Bool|Unit|Never|List|Option|Result)\b`,
          name: "support.type.builtin.telos",
        },
        { match: R`\b${UP}\b`, name: "entity.name.type.telos" },
      ],
    },

    operators: {
      comment: "Longest first, as in the lexer.",
      patterns: [
        { match: R`\|>|<\||<-`, name: "keyword.operator.pipe.telos" },
        { match: R`->`, name: "keyword.operator.arrow.telos" },
        { match: R`=>`, name: "keyword.operator.arrow.fat.telos" },
        { match: R`\?\?`, name: "keyword.operator.fallback.telos" },
        { match: R`\?>`, name: "keyword.operator.conditional.reverse.telos" },
        { match: R`(?<=\s)\?(?=\s)`, name: "keyword.operator.conditional.telos" },
        { match: R`!\?|\?|!(?!=)`, name: "keyword.operator.propagate.telos" },
        { match: R`==|!=|<=|>=`, name: "keyword.operator.comparison.telos" },
        { match: R`&&|\|\|`, name: "keyword.operator.logical.telos" },
        { match: R`(?<![A-Za-z0-9_)\]])\.\.`, name: "keyword.operator.spread.telos" },
        { match: R`\.\.`, name: "keyword.operator.range.telos" },
        { match: R`[+\-*/%]=`, name: "keyword.operator.assignment.compound.telos" },
        { match: R`=`, name: "keyword.operator.assignment.telos" },
        { match: R`[<>]`, name: "keyword.operator.comparison.telos" },
        { match: R`[+\-*/%]`, name: "keyword.operator.arithmetic.telos" },
        { match: R`\|`, name: "punctuation.separator.alternative.telos" },
      ],
    },

    punctuation: {
      patterns: [
        { match: ",", name: "punctuation.separator.comma.telos" },
        { match: ":", name: "punctuation.separator.colon.telos" },
        { match: R`\.`, name: "punctuation.accessor.telos" },
        { match: R`[()]`, name: "punctuation.section.parens.telos" },
        { match: R`[{}]`, name: "punctuation.section.braces.telos" },
        { match: R`[\[\]]`, name: "punctuation.section.brackets.telos" },
      ],
    },

    illegal: {
      comment:
        "Characters the lexer rejects outside strings and comments, including any non-ASCII character and a lone &.",
      match: R`[^\sA-Za-z0-9_(){}\[\]<>,.:=|+\-*/%!?"]|&`,
      name: "invalid.illegal.character.telos",
    },
  },
};

/** The JSON text of the grammar, as committed. */
export const grammarJson = (): string => `${JSON.stringify(grammar, null, 2)}\n`;
