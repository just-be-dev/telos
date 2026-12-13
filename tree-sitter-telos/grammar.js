/**
 * Tree-sitter grammar for the Telos JS prototype.
 *
 * It follows the subset accepted by ../src/lexer.js and ../src/parser.js:
 * effect / impl / fn declarations, let / mut / assignment statements, run,
 * operation clauses with `with <continuation>`, trailing closures, if/else,
 * lambdas, tuples, and the prototype's type syntax. It is an editor grammar:
 * it accepts a little more than the prototype (for example `/` and `%`) and
 * does not report the prototype's "not supported" errors.
 *
 * Newlines: the JS parser ends an expression at a line break. Tree-sitter
 * treats newlines as whitespace, so the tokens that can both continue an
 * expression and start a new statement are handled by an external scanner
 * (src/scanner.c): `(` only opens a call's argument list, and `-` is only a
 * binary minus, when it is on the same line as what precedes it. So
 *
 *     let second = run work
 *     (first, second)
 *
 * is a `let` followed by a tuple, as in the prototype. Other binary operators
 * and `.` cannot start a statement, so treating them as continuations across a
 * newline only changes how invalid code is parsed. A trailing-closure `{` on
 * the next line is still read as a trailing closure (see README).
 */

/// <reference types="tree-sitter-cli/dsl" />
// @ts-check

const PREC = {
  or: 1,
  and: 2,
  equality: 3,
  comparison: 4,
  additive: 5,
  multiplicative: 6,
  unary: 7,
  call: 9,
  member: 10,
};

const commaSep1 = (rule) => seq(rule, repeat(seq(',', rule)));
const commaSep = (rule) => optional(commaSep1(rule));

module.exports = grammar({
  name: 'telos',

  externals: ($) => [$._call_open, $._binary_minus, $._error_sentinel],

  extras: ($) => [/\s/, $.comment],

  word: ($) => $.identifier,

  supertypes: ($) => [$._declaration, $._statement, $._expression, $._type, $._pattern],

  conflicts: ($) => [
    // `Op(` in an impl body: an operation clause head or a call statement.
    [$._expression, $.operation_clause],
    // `if f(x) {`: the brace may start a trailing closure or the `if` body.
    [$.call_expression],
  ],

  rules: {
    source_file: ($) => repeat($._declaration),

    _declaration: ($) => choice(
      $.effect_declaration,
      $.impl_declaration,
      $.function_declaration,
    ),

    // --- comments and names -------------------------------------------------

    comment: (_) => token(seq('//', /[^\n]*/)),

    identifier: (_) => /[a-z][A-Za-z0-9_]*|_[A-Za-z0-9_]+/,
    type_identifier: (_) => /[A-Z][A-Za-z0-9_]*/,

    // --- effect declarations ------------------------------------------------

    effect_declaration: ($) => seq(
      'effect',
      field('name', $.type_identifier),
      '=',
      repeat1(field('operation', $.operation_declaration)),
    ),

    operation_declaration: ($) => seq(
      '|',
      field('name', $.type_identifier),
      optional(field('parameters', $.operation_parameters)),
      optional(seq('->', field('result', $._type))),
    ),

    operation_parameters: ($) => seq(
      '(',
      commaSep(choice($.parameter, $._type)),
      optional(','),
      ')',
    ),

    // --- impl declarations --------------------------------------------------

    impl_declaration: ($) => seq(
      'impl',
      field('name', $.identifier),
      field('parameters', $.parameters),
      'for',
      field('effect', $.type_identifier),
      field('body', $.impl_body),
    ),

    impl_body: ($) => seq(
      '{',
      repeat(choice($._statement, $.operation_clause)),
      '}',
    ),

    operation_clause: ($) => seq(
      field('operation', $.type_identifier),
      optional(field('patterns', $.clause_patterns)),
      optional(seq('with', field('continuation', $.identifier))),
      '=>',
      field('body', $._expression),
    ),

    clause_patterns: ($) => seq(
      choice('(', alias($._call_open, '(')),
      commaSep($._pattern),
      optional(','),
      ')',
    ),

    _pattern: ($) => choice(
      $.wildcard_pattern,
      $.identifier,
      $.integer,
      $.negative_integer,
      $.string,
      $.boolean,
    ),

    wildcard_pattern: (_) => '_',
    negative_integer: ($) => seq('-', $.integer),

    // --- functions ----------------------------------------------------------

    function_declaration: ($) => seq(
      'fn',
      field('name', $.identifier),
      field('parameters', $.parameters),
      optional(seq('->', field('return_type', $._type))),
      field('body', $.block),
    ),

    parameters: ($) => seq('(', commaSep($.parameter), optional(','), ')'),

    parameter: ($) => seq(
      field('name', $.identifier),
      optional(seq(':', field('type', $._type))),
    ),

    // --- types --------------------------------------------------------------

    _type: ($) => choice(
      $.type_identifier,
      $.generic_type,
      $.tuple_type,
      $.optional_type,
      $.type_hole,
    ),

    generic_type: ($) => seq(
      field('name', $.type_identifier),
      field('arguments', $.type_arguments),
    ),

    type_arguments: ($) => seq(
      '<',
      commaSep1(choice($._type, $.union_type)),
      optional(','),
      '>',
    ),

    union_type: ($) => seq($._type, repeat1(seq('|', $._type))),

    tuple_type: ($) => seq('(', commaSep($._type), optional(','), ')'),

    optional_type: ($) => seq($._type, '?'),

    type_hole: (_) => '_',

    // --- statements ---------------------------------------------------------

    _statement: ($) => choice(
      $.let_declaration,
      $.assignment,
      $.expression_statement,
    ),

    let_declaration: ($) => seq(
      choice('let', alias('mut', $.mutable_specifier)),
      field('name', choice($.identifier, $.wildcard_pattern)),
      optional(seq(':', field('type', $._type))),
      '=',
      field('value', $._expression),
    ),

    assignment: ($) => seq(
      field('left', $.identifier),
      '=',
      field('right', $._expression),
    ),

    expression_statement: ($) => $._expression,

    block: ($) => seq('{', repeat($._statement), '}'),

    // --- expressions --------------------------------------------------------

    _expression: ($) => choice(
      $.identifier,
      $.type_identifier,
      $.integer,
      $.string,
      $.boolean,
      $.unit,
      $.parenthesized_expression,
      $.tuple_expression,
      $.block,
      $.if_expression,
      $.lambda_expression,
      $.member_expression,
      $.call_expression,
      $.run_expression,
      $.unary_expression,
      $.binary_expression,
    ),

    integer: (_) => /[0-9]+/,

    string: ($) => seq(
      '"',
      repeat(choice($.string_content, $.escape_sequence)),
      token.immediate('"'),
    ),
    string_content: (_) => token.immediate(prec(1, /[^"\\\n]+/)),
    escape_sequence: (_) => token.immediate(/\\[nt"\\]/),

    boolean: (_) => choice('true', 'false'),

    unit: (_) => seq('(', ')'),

    parenthesized_expression: ($) => seq('(', $._expression, ')'),

    tuple_expression: ($) => seq(
      '(',
      $._expression,
      repeat1(seq(',', $._expression)),
      ')',
    ),

    if_expression: ($) => prec.right(seq(
      'if',
      field('condition', $._expression),
      field('consequence', $.block),
      optional(seq('else', field('alternative', choice($.block, $.if_expression)))),
    )),

    lambda_expression: ($) => seq(
      'fn',
      field('parameters', $.parameters),
      optional(seq('->', field('return_type', $._type))),
      field('body', $.block),
    ),

    member_expression: ($) => prec(PREC.member, seq(
      field('object', $._expression),
      '.',
      field('member', choice($.identifier, $.type_identifier)),
    )),

    call_expression: ($) => prec(PREC.call, seq(
      field('function', $._expression),
      field('arguments', $.arguments),
      optional(field('trailing', $.trailing_closure)),
    )),

    arguments: ($) => seq(
      alias($._call_open, '('),
      commaSep($._expression),
      optional(','),
      ')',
    ),

    trailing_closure: ($) => seq(
      '{',
      optional(seq(field('parameters', $.closure_parameters), '=>')),
      repeat($._statement),
      '}',
    ),

    closure_parameters: ($) => commaSep1(alias($.identifier, $.parameter)),

    // `run` takes a postfix operand (spec §3.3); `run a + b` parses as
    // `(run a) + b`, which the prototype rejects anyway.
    run_expression: ($) => prec(PREC.unary, seq('run', field('operand', $._expression))),

    unary_expression: ($) => prec(PREC.unary, seq(
      field('operator', '-'),
      field('operand', $._expression),
    )),

    binary_expression: ($) => {
      const table = [
        [PREC.or, '||'],
        [PREC.and, '&&'],
        [PREC.equality, choice('==', '!=')],
        [PREC.comparison, choice('<', '<=', '>', '>=')],
        [PREC.additive, choice('+', alias($._binary_minus, '-'))],
        [PREC.multiplicative, choice('*', '/', '%')],
      ];
      return choice(...table.map(([p, op]) => prec.left(p, seq(
        field('left', $._expression),
        // @ts-ignore
        field('operator', op),
        field('right', $._expression),
      ))));
    },
  },
});
