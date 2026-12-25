/**
 * Tree-sitter grammar for the Telos JS prototype.
 *
 * It follows the canonical Telos specification (spec.md in the Telos vault
 * notes): direct calls (no `run`), trailing closures, `requires` rows,
 * scoped `given ... as ...` and braced provisions, delayed work through `fn { ... }` and the four
 * pipes `|>` `<|` `->` `<-`, partial-application holes `_`, postfix `!` `?`
 * `!?`, inclusive ranges `a..b`, `for` loops, `match`, `error` declarations and `machine` declarations (spec 6.5:
 * external or inline effect, `state`, `initial`, paired `state, Op` clause
 * patterns; there is no `become`). It is an editor grammar: it accepts more
 * than the interpreter prototype (for example `/`, `%`, `match` and tagged
 * state constructors) and leaves checking (coverage, reachability, commit
 * shapes) to the compiler.
 *
 * Newlines: the JS parser ends an expression at a line break. Tree-sitter
 * treats newlines as whitespace, so the tokens that can both continue an
 * expression and start a new statement are handled by an external scanner
 * (src/scanner.c): `(` only opens a call's argument list, `[` only an index
 * (spec 5.3.1), and `-` is only a binary minus, when it is on the same line as
 * what precedes it. So
 *
 *     let second = run work
 *     (first, second)
 *
 * is a `let` followed by a tuple, as in the prototype, and a `[` that starts
 * a line begins a list literal. A `.` selects a member only on the same line
 * too: on a later line it starts a constructor (`.Red`), as in a match arm.
 * Other binary operators cannot start a statement, so treating them as
 * continuations across a newline only changes how invalid code is parsed. A `{` after a call's `)`
 * starts a trailing closure only on the same line (spec 3.1.1): the scanner
 * emits it as _brace_same_line, and a `{` on a later line starts a block
 * statement.
 */

/// <reference types="tree-sitter-cli/dsl" />
// @ts-check

// `given` binds below the four pipes, which bind below every binary operator
// (spec 3.2.2, 3.4.1).
const PREC = {
  given: 1,
  pipe: 2,
  coalesce: 3,
  or: 4,
  and: 5,
  equality: 6,
  comparison: 7,
  range: 8,
  additive: 9,
  multiplicative: 10,
  unary: 11,
  postfix: 12,
  call: 13,
  member: 14,
};

const commaSep1 = (rule) => seq(rule, repeat(seq(',', rule)));
const commaSep = (rule) => optional(commaSep1(rule));
/**
 * Left-associative binary operators, one precedence level per row.
 * @param {RuleOrLiteral} operand
 * @param {Array<[number, RuleOrLiteral]>} table
 */
const binaryTable = (operand, table) => choice(...table.map(([p, op]) => prec.left(p, seq(
  field('left', operand),
  field('operator', op),
  field('right', operand),
))));
const commaSepBar = (rule) => seq(rule, repeat(seq('|', rule)));

// The name of an implementation or a machine. Older programs write `counting_from` for `CountingFrom`.
const installerName = ($) => choice($.type_identifier, $.identifier);

module.exports = grammar({
  name: 'telos',

  externals: ($) => [$._call_open, $._binary_minus, $._index_open, $._same_line, $._brace_same_line, $._fn_same_line, $._range_operator, $.compound_assignment_operator, $._conditional, $._reverse_conditional, $._fallback, $._transfer_value, $._forward_star, $._module_text, $._member_dot, $._error_sentinel],

  extras: ($) => [/\s/, $.comment],

  word: ($) => $.identifier,
  // `return`, `break`, `continue`, `loop`, `while` and `in` are hard-reserved
  // (blood/syntax/lexer.blood, audit decision P2): they are never names.
  reserved: { global: ($) => ['given', 'return', 'break', 'continue', 'loop', 'while', 'in'] },

  supertypes: ($) => [$._declaration, $._statement, $._expression, $._type, $._pattern],

  conflicts: ($) => [
    [$.qualified_type, $._place_member],
    [$.qualified_type, $._indexable_expression],
    // `Logged<Visits>` or the comparison `Logged < Visits`.
    [$.effect_choice, $._indexable_expression],
    // Or the type before an operation: `Effect<Clock>.Now`.
    [$.effect_choice, $.generic_type, $._indexable_expression],
    [$.qualified_type, $._place_member, $._indexable_expression],
    // `impl Name<T> for F` or the canonical `impl Effect<T>`.
    [$.type_parameters, $._type],
    [$.type_parameters, $.type_arguments],
    [$._effect_type, $._type],
    // `Op(` in an impl body: an operation clause head or a call statement.
    [$._indexable_expression, $.operation_clause],
    [$.field_label, $._indexable_expression],
    // `grid[r].x` at the start of a statement: a place or an expression, until
    // the parser sees whether `=` follows (spec 5.3.1).
    [$._place_index, $._indexable_expression],
    // `[k]` at the start of a match arm: a member label, or a list pattern if more follows.
    [$._pattern, $.member_pattern],
    // `while ready() {` / `for x in xs() {` / `match find() {`: the `{` after a
    // header call starts the body, not a trailing closure (spec 3.1.1). Both
    // readings are explored; the trailing one has lower dynamic precedence.
    [$.call_expression],
    [$._indexable_expression, $.call_expression],
  ],

  rules: {
    // A module (spec 11.5): imports and declarations, each optionally exported.
    // `visibility` is a sibling before the item, so queries on declarations are
    // unchanged.
    source_file: ($) => repeat(seq(
      optional($.visibility),
      choice($.import_declaration, $._declaration),
    )),

    _declaration: ($) => choice(
      $.effect_declaration,
      $.error_declaration,
      $.impl_declaration,
      $.machine_declaration,
      $.function_declaration,
      $.type_declaration,
      // `let counter = impl(start: Int) for Counter { ... }` (spec 6.1.6): the
      // parser accepts only an implementation expression as the value.
      $.let_declaration,
    ),

    // --- modules (spec 11.5) ------------------------------------------------

    // pub   pub opaque   (`opaque` only before `type`; the compiler checks that)
    visibility: (_) => seq('pub', optional('opaque')),

    // import counters/local   import counters/local as provider
    // import counters/local {CountingFrom, Counter as Tally}   import https://example.com/geo.telos {area}
    // Older programs have a dot before the braces.
    import_declaration: ($) => seq(
      'import',
      field('path', $.module_path),
      optional(choice(
        seq('as', field('alias', $.identifier)),
        seq(optional('.'), field('items', $.import_list)),
      )),
    ),

    // One text for the host, up to white space or a `{` (src/scanner.c), or in quotes, where `{name}` is plain.
    module_path: ($) => choice($._module_text, token(seq('"', repeat(choice(/[^"\\\n]/, /\\./)), '"'))),

    import_list: ($) => seq('{', commaSep1($.import_item), optional(','), '}'),

    import_item: ($) => seq(
      field('name', choice($.identifier, $.type_identifier)),
      optional(seq('as', field('alias', choice($.identifier, $.type_identifier)))),
    ),

    // `counters.Counter`, `facade.base.Counter`: a name qualified by a module.
    qualified_type: ($) => seq(
      field('module', $.identifier),
      repeat(seq($._selector, field('module', $.identifier))),
      $._selector,
      field('name', $.type_identifier),
    ),

    _selector: ($) => alias($._member_dot, '.'),

    // --- type declarations (spec 5.3) ---------------------------------------

    // type Plugin = { name: String }   type UserId = UserId(String)
    type_declaration: ($) => seq(
      'type',
      field('name', $.type_identifier),
      optional(field('type_parameters', $.type_parameters)),
      '=',
      choice($._type_alternatives, seq(optional($._same_line), field('type', $._type))),
    ),

    // The `|` before the first alternative may be left out on the line of the `=`
    // (_same_line), except before a lone `Ctor`, which is a type: `type T = | A`
    // declares a constructor, `type T = A` an alias.
    _type_alternatives: ($) => choice(
      repeat1($.type_alternative),
      seq($._same_line, alias($._lone_alternative, $.type_alternative), repeat($.type_alternative)),
      seq($._same_line, alias($._nullary_case, $.type_alternative), repeat1($.type_alternative)),
    ),

    type_alternative: ($) => seq('|', choice($._lone_alternative, $._nullary_case)),

    _lone_alternative: ($) => choice(
      seq('..', field('spread', $._type)),
      seq(
        field('name', $.type_identifier),
        field('fields', alias($._alternative_fields, $.fields)),
      ),
    ),

    _nullary_case: ($) => field('name', $.type_identifier),

    // Same-line `(` only, like a state's fields.
    _alternative_fields: ($) => seq(
      alias($._call_open, '('),
      commaSep(choice($.parameter, $._type)),
      optional(','),
      ')',
    ),

    // --- comments and names -------------------------------------------------

    comment: (_) => token(seq('//', /[^\n]*/)),

    identifier: (_) => /[a-z][A-Za-z0-9_]*|_[A-Za-z0-9_]+/,
    type_identifier: (_) => /[A-Z][A-Za-z0-9_]*/,

    // --- effect and error declarations --------------------------------------

    effect_declaration: ($) => seq(
      'effect',
      field('name', $.type_identifier),
      optional(field('type_parameters', $.effect_type_parameters)),
      '=',
      $._operation_cases,
    ),

    // The `|` before the first case may be left out only when that case is on
    // the line of the `=` (`effect Default<T> = Value -> T`): _same_line, a
    // zero-width token from the scanner, says so. A case on its own line, and
    // every later case, needs its own `|`. A first case without one is still an
    // operation_declaration or operation_inclusion node, just without the `|`.
    _operation_cases: ($) => seq(
      choice(
        seq($._same_line, field('operation', alias($._operation_signature, $.operation_declaration))),
        seq($._same_line, field('inclusion', alias($._inclusion_body, $.operation_inclusion))),
        $._operation_case,
      ),
      repeat($._operation_case),
    ),

    _operation_case: ($) => choice(
      field('operation', $.operation_declaration),
      field('inclusion', $.operation_inclusion),
    ),

    operation_declaration: ($) => seq('|', $._operation_signature),

    _operation_signature: ($) => seq(
      field('name', choice($.type_identifier, $.identifier)),
      optional(field('parameters', $.operation_parameters)),
      optional(seq('->', field('result', $._type))),
    ),

    // `| ..Reader` includes another interface (spec 5.6.5).
    operation_inclusion: ($) => seq('|', $._inclusion_body),

    _inclusion_body: ($) => seq('..', field('interface', $._effect_type)),

    operation_parameters: ($) => seq(
      '(',
      commaSep(choice($.parameter, $._type)),
      optional(','),
      ')',
    ),

    // error IllegalMove(reason: String)
    // error LookupError = NotFound | Unavailable      (a named error set)
    // error RequestError = ..LookupError | Timeout    (spreading another set)
    // error Io { Denied \n Missing(path: String) }   (a group: declares each)
    error_declaration: ($) => seq(
      'error',
      field('name', $.type_identifier),
      optional(choice(
        field('fields', $.fields),
        seq('=', optional('|'), commaSepBar(field('member', $.error_set_member))),
        field('body', $.error_group),
      )),
    ),

    error_set_member: ($) => seq(
      optional('..'),
      field('name', choice($.type_identifier, $.qualified_type)),
    ),

    error_group: ($) => seq('{', repeat1($.error_variant), '}'),

    error_variant: ($) => seq(
      field('name', $.type_identifier),
      optional(field('fields', alias($._state_fields, $.fields))),
    ),

    fields: ($) => seq('(', commaSep($.parameter), optional(','), ')'),

    // --- impl declarations --------------------------------------------------

    // impl<T> Show<List<T>> { ... }   impl CountingFrom<T>(start: T) for Counter { ... }
    // impl FixedClock for Clock { ... }
    impl_declaration: ($) => seq(
      'impl',
      optional(field('type_parameters', $.type_parameters)),
      optional(seq(
        field('name', installerName($)),
        optional(field('type_parameters', $.type_parameters)),
        optional(field('parameters', $.parameters)),
        'for',
      )),
      field('effect', $._effect_type),
      optional(field('requires', $.requires_clause)),
      field('body', $.impl_body),
    ),

    // An implementation in expression position (spec 6.1.5, 6.1.7):
    // impl Counter { ... }   impl<T>(start: T) for Counter { ... }
    impl_expression: ($) => seq(
      'impl',
      optional(field('type_parameters', $.type_parameters)),
      optional(seq(field('parameters', $.parameters), 'for')),
      field('effect', $._effect_type),
      field('body', $.impl_body),
    ),

    impl_body: ($) => seq(
      '{',
      repeat(choice(
        $.impl_spread,
        $.let_declaration,
        $.assignment,
        alias($._setup_expression, $.expression_statement),
        $.operation_clause,
        $.completion_clause,
      )),
      '}',
    ),

    // Setup is outside a function, so a `return` that starts an item is a completion clause.
    _setup_expression: ($) => choice($._unhandled_expression, $.given_expression),

    // ..base forwards to a parameter, ..Kv to the outer implementation (6.1.2).
    impl_spread: ($) => prec(-1, seq('..', field('name', choice($.identifier, $.type_identifier, $.qualified_type)))),

    // return(v) => Some(v): the completion clause (provisional, spec 13.1).
    completion_clause: ($) => seq(
      'return',
      '(',
      field('pattern', $._pattern),
      ')',
      '=>',
      field('body', $._expression),
    ),

    // `[k](args), resume => ...`: the one clause of an implementation for an
    // effect parameter answers every operation (spec 5.6.8).
    operation_clause: ($) => seq(
      field('operation', choice($.type_identifier, $.identifier, $.field_label)),
      optional(field('patterns', $.clause_patterns)),
      optional(seq(',', field('continuation', choice($.identifier, $.hole)))),
      '=>',
      field('body', $._expression),
    ),

    clause_patterns: ($) => seq(
      choice('(', alias($._call_open, '(')),
      commaSep($._pattern),
      optional(','),
      ')',
    ),

    // --- machine declarations (spec 6.5) ------------------------------------

    // machine Atm for ATM { state = ... initial ... clauses }
    // machine Counter { effect = | ... state = ... initial ... clauses }
    machine_declaration: ($) => seq(
      'machine',
      field('name', installerName($)),
      optional(field('parameters', $.parameters)),
      choice(
        seq(
          'for',
          field('effect', $._effect_type),
          optional(field('requires', $.requires_clause)),
          field('body', $.machine_body),
        ),
        field('body', $.inline_machine_body),
      ),
    ),

    machine_body: ($) => seq('{', $._machine_items, '}'),

    inline_machine_body: ($) => seq('{', field('effect', $.inline_effect), $._machine_items, '}'),

    inline_effect: ($) => seq('effect', '=', $._operation_cases),

    _machine_items: ($) => seq(
      field('state', $.state_declaration),
      repeat($._statement),
      field('initial', $.initial_declaration),
      repeat1(choice($.machine_clause, $.machine_group)),
    ),

    // state = Locked | Authenticated(account: Account)
    // state = | Locked      (one case; without the `|` it is a type)
    // state = Board
    state_declaration: ($) => seq(
      'state',
      '=',
      choice($._state_cases, seq(optional($._same_line), field('type', $._type))),
    ),

    // The first `|` is optional as in _type_alternatives.
    _state_cases: ($) => choice(
      repeat1($.state_case),
      seq($._same_line, alias($._payload_case, $.state_case), repeat($.state_case)),
      seq($._same_line, alias($._nullary_case, $.state_case), repeat1($.state_case)),
    ),

    state_case: ($) => seq('|', choice($._payload_case, $._nullary_case)),

    _payload_case: ($) => seq(
      field('name', $.type_identifier),
      field('fields', alias($._state_fields, $.fields)),
    ),

    // Same-line `(` only: a setup statement may start with `(` on the next line.
    _state_fields: ($) => seq(
      alias($._call_open, '('),
      commaSep($.parameter),
      optional(','),
      ')',
    ),

    initial_declaration: ($) => seq('initial', field('value', $._expression)),

    // Authenticated(a), Withdraw(amount) => ...
    // Choosing(p) | Jumping(p, _), Resign => ...
    machine_clause: ($) => seq(
      field('state', $._pattern),
      ',',
      field('operation', choice($.type_identifier, $.identifier)),
      optional(field('patterns', $.clause_patterns)),
      '=>',
      field('body', $._expression),
    ),

    // Grouped clauses: one state pattern, then newline-separated operations.
    //   Authenticated(account) as s {
    //     Withdraw(amount) => (s, receipt)
    //     Logout => Locked
    //   }
    machine_group: ($) => seq(
      field('state', $._pattern),
      '{',
      repeat1($.group_clause),
      '}',
    ),

    group_clause: ($) => seq(
      field('operation', choice($.type_identifier, $.identifier)),
      optional(field('patterns', $.clause_patterns)),
      '=>',
      field('body', $._expression),
    ),

    // --- patterns -----------------------------------------------------------

    _pattern: ($) => choice($.identifier, $._non_name_pattern),

    _non_name_pattern: ($) => choice(
      $.record_pattern,
      $.list_pattern,
      $.wildcard_pattern,
      $.integer,
      $.negative_integer,
      $.range_pattern,
      $.string,
      $.boolean,
      // `()` matches the unit value (the JS prototype's empty tuple pattern).
      $.unit,
      $.constructor_pattern,
      $.tuple_pattern,
      $.or_pattern,
      $.alias_pattern,
      $.parenthesized_pattern,
    ),

    wildcard_pattern: (_) => '_',
    negative_integer: ($) => seq('-', $.integer),

    // 1..3   -5..-1   0..0: an inclusive Int range with literal bounds. A
    // range pattern is not a bound, so `1..2..3` is a syntax error.
    range_pattern: ($) => seq(
      field('start', choice($.integer, $.negative_integer)),
      '..',
      field('end', choice($.integer, $.negative_integer)),
    ),

    // Some(x)   Game.Over   .Red(x): a leading `.` takes the constructor from
    // the expected type (spec 2.3).
    constructor_pattern: ($) => seq(
      choice(
        field('name', choice($.type_identifier, $.qualified_type)),
        seq('.', field('name', $.type_identifier)),
      ),
      optional(seq($._selector, field('operation', choice($.type_identifier, $.identifier)))),
      optional(seq('(', commaSep($._pattern), optional(','), ')')),
    ),

    tuple_pattern: ($) => seq(
      '(',
      $._pattern,
      repeat1(seq(',', $._pattern)),
      ')',
    ),

    // `|` binds loosest, `as` tighter: `A | B as s` is `A | (B as s)`.
    or_pattern: ($) => prec.left(1, seq($._pattern, '|', $._pattern)),

    // pattern as name   (distinct from `e given impl as name`)
    alias_pattern: ($) => prec.left(2, seq(
      field('pattern', $._pattern),
      'as',
      field('alias', $.identifier),
    )),

    // (A | B) as s
    parenthesized_pattern: ($) => seq('(', $._pattern, ')'),

    // --- functions ----------------------------------------------------------

    function_declaration: ($) => seq(
      'fn',
      field('name', $.identifier),
      optional(field('type_parameters', $.type_parameters)),
      field('parameters', $.parameters),
      optional($._return_type),
      optional(field('requires', $.requires_clause)),
      field('body', $.block),
    ),

    // -> Int   -> A ..R ..S: the payload, then full computation rows (5.8.1).
    _return_type: ($) => prec.right(seq(
      '->',
      field('return_type', $._type),
      repeat(field('row', $.row_spread)),
    )),

    row_spread: ($) => seq('..', choice($.type_identifier, $.qualified_type)),

    type_parameters: ($) => seq('<', commaSep1(choice($.identifier, $.type_identifier)), optional(','), '>'),

    // `effect Iterate<Source -> Item, State>`: key parameters, then optionally
    // `->` and the parameters they determine (spec §5.6.6).
    effect_type_parameters: ($) => seq(
      '<',
      commaSep1(field('key', $.type_identifier)),
      optional(seq('->', commaSep1(field('determined', $.type_identifier)))),
      optional(','),
      '>',
    ),

    parameters: ($) => seq('(', commaSep(alias($._binding_parameter, $.parameter)), optional(','), ')'),

    _binding_parameter: ($) => seq(
      field('name', $._pattern),
      optional(seq(':', field('type', $._type))),
    ),

    parameter: ($) => seq(
      field('name', $.identifier),
      optional(seq(':', field('type', $._type))),
    ),

    // requires { Random, Logger }     requires {}     requires _     requires ..R
    requires_clause: ($) => prec.right(seq(
      'requires',
      choice(
        $.empty_requirements,
        $.requirement,
        seq('{', commaSep1($.requirement), optional(','), '}'),
      ),
    )),

    empty_requirements: (_) => seq('{', '}'),

    requirement: ($) => choice(seq($.identifier, ':', $._effect_type), $._effect_type, $.type_hole, seq('..', $._effect_type)),

    _effect_type: ($) => choice($.type_identifier, $.qualified_type, $.generic_type),

    // --- types --------------------------------------------------------------

    _type: ($) => choice(
      $.type_identifier,
      $.qualified_type,
      $.generic_type,
      $.record_type,
      $.tuple_type,
      $.optional_type,
      $.function_type,
      $.type_hole,
    ),

    generic_type: ($) => seq(
      field('name', choice($.type_identifier, $.qualified_type)),
      field('arguments', $.type_arguments),
    ),

    type_arguments: ($) => seq(
      '<',
      commaSep1(choice($._type, $.identifier, $.union_type, $.row_pattern,
        seq($.record_type, 'as', $.type_identifier))),
      optional(','),
      '>',
    ),

    row_pattern: ($) => seq(
      '{', $.field_label, '(', $.type_identifier, ')',
      optional(seq('->', $.type_identifier)),
      optional(seq(',', '..', $.type_identifier)), '}',
      optional(seq('as', $.type_identifier)),
    ),

    union_type: ($) => seq($._type, repeat1(seq('|', $._type))),

    tuple_type: ($) => seq('(', commaSep($._type), optional(','), ')'),

    // { name: String, transform: fn(String) -> String requires {} }
    record_type: ($) => seq('{', optional(seq(commaSep1(choice($.record_type_field,
      seq('..', $.type_identifier))), optional(','))), '}'),

    field_label: ($) => seq('[', choice($.identifier, $.type_identifier), ']'),
    record_type_field: ($) => seq(field('name', choice($.identifier, $.field_label)), ':', field('type', $._type)),

    record_pattern: ($) => seq('{', optional(seq(commaSep1(choice(
      seq('..', choice($.identifier, $.wildcard_pattern)),
      seq($.identifier, optional(seq(':', $._pattern))),
      seq($.field_label, ':', $._pattern),
    )), optional(','))), '}'),

    // []   [a, b]   [first, ..rest]   [a, .., z] (spec 2.3.10). `[k]` alone as a match arm is a
    // member_pattern: only the type of the matched value tells the two apart.
    list_pattern: ($) => seq(
      '[',
      optional(seq(commaSep1(choice($._pattern, $.rest_pattern)), optional(','))),
      ']',
    ),

    rest_pattern: ($) => prec.right(seq('..', optional(field('name', choice($.identifier, $.wildcard_pattern))))),

    // A lone identifier is a block. Its comma commits to a record.
    record_expression: ($) => seq('{', choice(
      seq($._record_entry, repeat(seq(',', choice($._record_entry, $.identifier))), optional(',')),
      seq($.identifier, ',', optional(seq(commaSep1(choice($._record_entry, $.identifier)), optional(',')))),
    ), '}'),

    _record_entry: ($) => choice(
      seq('..', $._expression),
      seq(choice($.identifier, $.field_label), ':', $._expression),
    ),

    optional_type: ($) => seq($._type, '?'),

    // fn(Int) -> Result<A, E> requires R
    function_type: ($) => prec.right(seq(
      'fn',
      '(',
      commaSep(choice($.parameter, $._type)),
      optional(','),
      ')',
      optional($._return_type),
      optional(field('requires', $.requires_clause)),
    )),

    type_hole: (_) => '_',

    // --- statements ---------------------------------------------------------

    _statement: ($) => choice(
      $.let_declaration,
      $.assignment,
      $.expression_statement,
    ),

    let_declaration: ($) => seq(
      choice('let', alias('mut', $.mutable_specifier)),
      field('name', $._pattern),
      optional(seq(':', field('type', $._type))),
      '=',
      field('value', $._expression),
    ),

    // A place (spec 5.3, 5.3.1): a variable, optionally followed by field
    // selectors `.name` and indices `[index]` in any order, as in
    // `game.rows[r][c] = piece`. The selectors are aliased to the expression
    // node names, so queries see `member_expression` and `index_expression`
    // on both sides of `=`. A target that is not rooted at a name, such as
    // `f()[0] = v`, is a syntax error.
    assignment: ($) => seq(
      choice(
        seq(field('left', choice($.identifier, $._place)), '='),
        seq(field('left', $.identifier), field('operator', $.compound_assignment_operator)),
      ),
      field('right', $._expression),
    ),

    _place: ($) => choice(
      alias($._place_member, $.member_expression),
      alias($._place_index, $.index_expression),
    ),

    _place_member: ($) => seq(
      field('object', choice($.identifier, $._place)),
      $._selector,
      field('member', $.identifier),
    ),

    _place_index: ($) => seq(
      field('object', choice($.identifier, $._place)),
      alias($._index_open, '['),
      field('index', $._expression),
      ']',
    ),

    expression_statement: ($) => $._expression,

    block: ($) => seq('{', repeat($._statement), '}'),

    // --- expressions --------------------------------------------------------

    _expression: ($) => choice(
      $._unhandled_expression,
      $.given_expression,
      $.return_expression,
      $.break_expression,
      $.continue_expression,
    ),

    // return   return value   break   break value   continue. A value must
    // start on the keyword's line (audit decision P2): the scanner emits the
    // zero-width _transfer_value only then, and not before `}`, `)`, `]` or `,`.
    return_expression: ($) => seq('return', optional(seq($._transfer_value, field('value', $._expression)))),
    break_expression: ($) => seq('break', optional(seq($._transfer_value, field('value', $._expression)))),
    continue_expression: (_) => 'continue',

    // Operands are split by binding strength so that an inclusive range
    // `a..b` (arithmetic binds tighter, comparison looser, no chaining)
    // cannot be the operand of another range or of an arithmetic operator:
    // `_tight_expression` is everything that binds tighter than `..`, and
    // `_unhandled_expression` adds ranges, the looser binary operators and
    // pipes. So `1..2..3` is a syntax error, `1 + 2..3` is `(1 + 2)..3` and
    // `x < 1..3` is `x < (1..3)`.
    _unhandled_expression: ($) => choice(
      $._selection, $.pipe_expression,
    ),

    _selection: ($) => choice($._construction, $.fallback_expression),
    _construction: ($) => choice($._predicate, $.conditional_expression),

    conditional_expression: ($) => seq(
      field('left', $._predicate),
      field('operator', choice(alias($._conditional, '?'), alias($._reverse_conditional, '?>'))),
      // `done ? return x` and `skip ? continue`: a transfer is an operand too.
      field('right', choice($._predicate, $.return_expression, $.break_expression, $.continue_expression)),
    ),

    fallback_expression: ($) => prec.right(PREC.coalesce, seq(
      field('left', $._construction),
      field('operator', alias($._fallback, '??')),
      field('right', $._selection),
    )),

    _predicate: ($) => choice(
      $._tight_expression,
      $.range_expression,
      alias($._loose_binary_expression, $.binary_expression),
    ),

    _tight_expression: ($) => choice(
      $._indexable_expression,
      alias($._optional_postfix_expression, $.postfix_expression),
    ),

    // Everything but `e?` and `e!?`: there is no optional indexing, so
    // `xs?[i]` is a syntax error (spec 5.3.1; write `(xs?)[i]`).
    _indexable_expression: ($) => choice(
      $.identifier,
      $.type_identifier,
      $.hole,
      $.integer,
      $.float,
      $.string,
      $.contextual_constructor,
      $.boolean,
      $.unit,
      $.parenthesized_expression,
      $.tuple_expression,
      $.record_expression,
      $.list_expression,
      $.block,
      $.match_expression,
      $.for_expression,
      $.while_expression,
      $.loop_expression,
      $.impl_expression,
      $.caused_by_expression,
      $.lambda_expression,
      $.member_expression,
      $.call_expression,
      $.effect_choice,
      $.index_expression,
      $.postfix_expression,
      $.unary_expression,
      $.binary_expression,
    ),

    // `_` in an argument slot leaves a parameter open (spec 3.1).
    hole: (_) => '_',

    integer: (_) => /[0-9]+/,

    // 1.5: digits on both sides of one `.`, so `1..2` stays a range.
    float: (_) => /[0-9]+\.[0-9]+/,

    // .Red   .Some(x): a constructor of the expected type (spec 2.3).
    contextual_constructor: ($) => seq('.', field('name', $.type_identifier)),

    string: ($) => seq(
      '"',
      repeat(choice($.string_content, $.escape_sequence, $.interpolation)),
      token.immediate('"'),
    ),
    string_content: (_) => token.immediate(prec(1, /[^"\\\n{]+/)),
    escape_sequence: (_) => token.immediate(/\\[nt"\\{]/),

    // "{name}"   "{user.name}": a variable or field path (provisional P7);
    // write \{ for a literal brace.
    interpolation: ($) => seq(
      token.immediate('{'),
      field('variable', $.identifier),
      repeat(seq('.', field('field', $.identifier))),
      '}',
    ),

    boolean: (_) => choice('true', 'false'),

    unit: (_) => seq('(', ')'),

    parenthesized_expression: ($) => seq('(', $._expression, ')'),

    tuple_expression: ($) => seq(
      '(',
      $._expression,
      repeat1(seq(',', $._expression)),
      ')',
    ),

    // [first, ..xs, last]: a spread gives the items of another list (spec 2.3.10).
    list_expression: ($) => seq('[', commaSep(choice($._expression, $.spread)), optional(','), ']'),
    spread: ($) => seq('..', field('list', $._expression)),

    match_expression: ($) => seq(
      'match',
      choice(
        seq(field('scrutinee', $._expression), $._header_brace, repeat($.match_arm)),
        seq('{', repeat1($.predicate_arm), $.fallback_arm),
      ),
      '}',
    ),

    predicate_arm: ($) => seq(field('condition', $._expression), '=>', field('value', $._expression)),
    fallback_arm: ($) => prec(1, seq('_', '=>', field('value', $._expression))),

    member_pattern: ($) => prec.dynamic(1, seq(
      '[', field('label', $.identifier), ']',
      optional(seq('(', field('payload', $.identifier), ')')),
      optional(seq('as', field('alias', $.identifier))),
    )),

    match_arm: ($) => seq(
      field('pattern', choice($._pattern, $.member_pattern, seq('..', $.identifier))),
      optional(seq(alias($._reverse_conditional, '?>'), field('guard', $._expression))),
      '=>',
      field('value', $._expression),
    ),

    loop_expression: ($) => seq('loop', field('body', $.block)),

    // NotFound(path) caused_by err: attach a cause to an error value (spec 8).
    caused_by_expression: ($) => prec.right(PREC.postfix, seq(
      field('error', $._tight_expression),
      'caused_by',
      field('cause', $._tight_expression),
    )),

    while_expression: ($) => seq(
      'while',
      field('condition', $._expression),
      field('body', alias($._header_block, $.block)),
    ),

    // for n in 1..3 { ... }   for _ in xs { ... }
    for_expression: ($) => seq(
      'for',
      field('binder', $._pattern),
      'in',
      field('iterable', $._expression),
      field('body', alias($._header_block, $.block)),
    ),

    lambda_expression: ($) => seq(
      'fn',
      $._lambda_body,
    ),

    _lambda_parameters: ($) => seq(
      '(', commaSep1(alias($._binding_parameter, $.parameter)), optional(','), ')',
    ),

    _lambda_body: ($) => seq(
      optional(field('parameters', alias($._lambda_parameters, $.parameters))),
      optional($._return_type),
      optional(field('requires', $.requires_clause)),
      field('body', $.block),
    ),

    member_expression: ($) => prec(PREC.member, seq(
      field('object', choice($._tight_expression, $.generic_type)),
      $._selector,
      field('member', choice($.identifier, $.type_identifier, $.field_label)),
    )),

    // Direct call (spec 3): evaluating it performs the work. A block on the
    // line of the `)` is a trailing closure, the last argument (spec 3.1.1):
    // `fold(xs, 0) fn(sum, n) { sum + n }` is `fold(xs, 0, fn(sum, n) { sum + n })`.
    call_expression: ($) => choice(
      prec(PREC.call, seq(
        field('function', $._tight_expression),
        field('arguments', $.arguments),
      )),
      prec.dynamic(-1, seq(
        field('function', choice($.identifier, $.type_identifier, $.member_expression)),
        field('closure', choice($.trailing_closure, alias($._trailing_lambda, $.lambda_expression))),
      )),
      prec.dynamic(-1, prec(PREC.call, seq(
        field('function', $._tight_expression),
        field('arguments', $.arguments),
        field('closure', choice($.trailing_closure, alias($._trailing_lambda, $.lambda_expression))),
      ))),
      $._effect_choice_call,
    ),

    // Logged<Visits>   counters.Logged<Visits>(1): an implementation for an
    // effect parameter names the effect it answers (spec 5.6.8). Only a whole
    // `<...>` with nothing after it to compare is one, so `A < B` stays a comparison.
    effect_choice: ($) => seq(
      field('implementation', choice(installerName($), $.member_expression)),
      $._chosen_effect,
    ),
    _chosen_effect: ($) => seq('<', field('effect', $._effect_type), '>'),
    _effect_choice_call: ($) => prec.dynamic(1, prec(PREC.call, seq(
      field('function', $.effect_choice),
      field('arguments', $.arguments),
    ))),

    _trailing_lambda: ($) => seq(alias($._fn_same_line, 'fn'), $._lambda_body),

    trailing_closure: ($) => seq(
      alias($._brace_same_line, '{'),
      repeat($._statement),
      '}',
    ),

    // The body of a `while` or `for` and the arms of a `match`: the scanner lexes
    // a same-line `{` after a call as _brace_same_line, which may open either.
    _header_brace: ($) => choice('{', alias($._brace_same_line, '{')),
    _header_block: ($) => seq($._header_brace, repeat($._statement), '}'),

    arguments: ($) => seq(
      alias($._call_open, '('),
      commaSep($._expression),
      optional(','),
      ')',
    ),

    // xs[i]  rows[r][c]  load()![0]  (spec 5.3.1). Like a call's `(`, the `[`
    // must be on the same line as its operand (external scanner); a `[` that
    // starts a line begins a list literal. Exactly one index: `grid[r, c]` is a
    // syntax error.
    index_expression: ($) => prec(PREC.call, seq(
      field('object', $._indexable_expression),
      alias($._index_open, '['),
      field('index', $._expression),
      ']',
    )),

    // x!  x?  x!?  propagate failure, absence or both (spec 8).
    // work()* forwards every failure and effect (spec 5.8.2): the scanner emits
    // _forward_star for a `*` that no operand follows on its line.
    postfix_expression: ($) => prec(PREC.postfix, seq(
      field('operand', $._tight_expression),
      field('operator', choice('!', alias($._forward_star, '*'))),
    )),

    _optional_postfix_expression: ($) => prec(PREC.postfix, seq(
      field('operand', $._tight_expression),
      field('operator', choice(token.immediate('?'), token.immediate('!?'))),
    )),

    unary_expression: ($) => prec(PREC.unary, seq(
      field('operator', '-'),
      field('operand', $._tight_expression),
    )),

    // Arithmetic binds tighter than `..`: its operands are tight.
    binary_expression: ($) => binaryTable($._tight_expression, [
      [PREC.additive, choice('+', alias($._binary_minus, '-'))],
      [PREC.multiplicative, choice('*', '/', '%')],
    ]),

    // Comparison and the logical operators bind looser than `..`.
    _loose_binary_expression: ($) => binaryTable($._predicate, [
      [PREC.or, '||'],
      [PREC.and, '&&'],
      [PREC.equality, choice('==', '!=')],
      [PREC.comparison, choice('<', '<=', '>', '>=')],
    ]),

    // 1..3   lo..hi + 1   -2..n: an inclusive Int range. Both bounds are
    // tight operands, so ranges do not chain; `..=` is not syntax.
    range_expression: ($) => prec(PREC.range, seq(
      field('start', $._tight_expression),
      alias($._range_operator, '..'),
      field('end', $._tight_expression),
    )),

    // x |> f(a)   f(x, a)         x <| f(a)   f(a, x)
    // x -> f(a)   f(fn { x }, a)   x <- f(a)   f(a, fn { x })
    pipe_expression: ($) => prec.left(PREC.pipe, seq(
      field('left', $._unhandled_expression),
      field('operator', choice('|>', '<|', '->', '<-')),
      field('right', $._unhandled_expression),
    )),

    // e given impl      e given impl(config) as name      e given { i, j }
    // No unparenthesized chain: use a list or explicitly nested expressions.
    given_expression: ($) => prec.left(PREC.given, seq(
      field('body', $._unhandled_expression),
      'given',
      choice(
        field('implementation', $.provision_list),
        seq(
          field('implementation', $._implementation_operand),
          optional(seq('as', field('alias', $.identifier))),
        ),
      ),
    )),

    provision_list: ($) => seq(
      '{',
      optional(seq(commaSep1($._expression), optional(','))),
      '}',
    ),

    // The right operand is a primary with selections and arguments (spec
    // 3.4.1). It is built from its own rules, so no pipe or operator can start
    // inside it; they are aliased to the ordinary node names.
    _implementation_operand: ($) => choice(
      $.identifier,
      $.type_identifier,
      $.parenthesized_expression,
      // Not valid implementations, but the parser accepts (and the checker
      // then rejects) any primary here.
      $.lambda_expression,
      $.impl_expression,
      $.integer,
      $.float,
      $.string,
      $.boolean,
      alias($._operand_member, $.member_expression),
      alias($._operand_call, $.call_expression),
      alias($._operand_effect_choice, $.effect_choice),
      alias($._operand_effect_choice_call, $.call_expression),
    ),

    _operand_member: ($) => prec(PREC.member, seq(
      field('object', $._implementation_operand),
      $._selector,
      field('member', choice($.identifier, $.type_identifier, $.field_label)),
    )),

    _operand_call: ($) => prec(PREC.call, seq(
      field('function', $._implementation_operand),
      field('arguments', $.arguments),
    )),

    _operand_effect_choice: ($) => seq(
      field('implementation', choice(installerName($), alias($._operand_member, $.member_expression))),
      $._chosen_effect,
    ),
    _operand_effect_choice_call: ($) => prec.dynamic(1, prec(PREC.call, seq(
      field('function', alias($._operand_effect_choice, $.effect_choice)),
      field('arguments', $.arguments),
    ))),
  },
});
