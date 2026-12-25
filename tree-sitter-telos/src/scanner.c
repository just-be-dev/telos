// External scanner for tree-sitter-telos.
//
// The Telos prototype parser ends an expression at a line break, so
// `f\n(x)` and `a\n-1` are two statements each, not a call and a subtraction.
// This scanner emits CALL_OPEN for a `(` and BINARY_MINUS for a `-` only when
// it sits on the same line as the preceding token, and INDEX_OPEN for a `[`
// on the same line (postfix indexing, spec 5.3.1). After a newline the
// character is lexed as an ordinary `(`, `-` or `[` and starts a new
// expression (a tuple, a negation or a list literal).
//
// SAME_LINE is zero-width: it is emitted before an operation name or `..` on
// the line of the preceding token, where an effect's first operation case may
// leave out its `|` (spec 5). A case on its own line needs the `|`.
//
// BRACE_SAME_LINE is a `{` on the line of the preceding token where a trailing
// closure may start (after a name, member or `)`, spec 3.1.1). The body of a `while` or
// `for` and the arms of a `match` accept it too, so a header call followed by
// its body stays ambiguous for the grammar to resolve.
//
// MODULE_TEXT is what an import names (spec 11.5): everything after `import` up
// to white space or a `{`. The dot of the older `std/list.{map}` is not in it.

#include "tree_sitter/parser.h"

enum TokenType {
  CALL_OPEN,
  BINARY_MINUS,
  INDEX_OPEN,
  SAME_LINE,
  BRACE_SAME_LINE,
  FN_SAME_LINE,
  RANGE_OPERATOR,
  COMPOUND_ASSIGNMENT_OPERATOR,
  CONDITIONAL,
  REVERSE_CONDITIONAL,
  FALLBACK,
  TRANSFER_VALUE,
  FORWARD_STAR,
  MODULE_TEXT,
  MEMBER_DOT,
  ERROR_SENTINEL,
};

void *tree_sitter_telos_external_scanner_create(void) { return NULL; }

void tree_sitter_telos_external_scanner_destroy(void *payload) { (void)payload; }

unsigned tree_sitter_telos_external_scanner_serialize(void *payload, char *buffer) {
  (void)payload;
  (void)buffer;
  return 0;
}

void tree_sitter_telos_external_scanner_deserialize(void *payload, const char *buffer, unsigned length) {
  (void)payload;
  (void)buffer;
  (void)length;
}

static bool is_word(int32_t c) {
  return (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') || (c >= '0' && c <= '9') || c == '_';
}

bool tree_sitter_telos_external_scanner_scan(void *payload, TSLexer *lexer, const bool *valid_symbols) {
  (void)payload;
  // During error recovery every symbol is valid; let the internal lexer work.
  if (valid_symbols[ERROR_SENTINEL]) return false;
  if (!valid_symbols[CALL_OPEN] && !valid_symbols[BINARY_MINUS] && !valid_symbols[INDEX_OPEN] &&
      !valid_symbols[SAME_LINE] && !valid_symbols[BRACE_SAME_LINE] && !valid_symbols[FN_SAME_LINE] &&
      !valid_symbols[RANGE_OPERATOR] &&
      !valid_symbols[COMPOUND_ASSIGNMENT_OPERATOR] && !valid_symbols[CONDITIONAL] &&
      !valid_symbols[REVERSE_CONDITIONAL] && !valid_symbols[FALLBACK] &&
      !valid_symbols[TRANSFER_VALUE] && !valid_symbols[FORWARD_STAR] &&
      !valid_symbols[MODULE_TEXT] && !valid_symbols[MEMBER_DOT]) {
    return false;
  }

  // Skip horizontal whitespace only: a newline (or a comment, which runs to
  // the end of the line) means the expression has ended.
  bool spaced = false;
  while (lexer->lookahead == ' ' || lexer->lookahead == '\t' || lexer->lookahead == '\r') {
    spaced = true;
    lexer->advance(lexer, true);
  }

  if (valid_symbols[MODULE_TEXT]) {
    // A quoted path, and a comment that starts here, are for the internal lexer.
    int32_t before = 0;
    int32_t last = 0;
    uint32_t length = 0;
    while (!lexer->eof(lexer)) {
      const int32_t c = lexer->lookahead;
      if (c == ' ' || c == '\t' || c == '\r' || c == '\n' || c == '{' || c == '"') break;
      if (length == 1 && last == '/' && c == '/') return false;
      if (c == '.') lexer->mark_end(lexer);
      before = last;
      last = c;
      length++;
      lexer->advance(lexer, false);
    }
    if (length == 0) return false;
    // `..{x}` names `..`.
    if (!(lexer->lookahead == '{' && last == '.' && length > 1 && before != '.')) lexer->mark_end(lexer);
    lexer->result_symbol = MODULE_TEXT;
    return true;
  }

  // A value after `return` or `break` starts on the keyword's line, and a
  // closing bracket or a comma ends a bare transfer (blood/syntax/parser.blood,
  // starts_transfer_value). A comment runs to the end of the line.
  if (valid_symbols[TRANSFER_VALUE]) {
    const int32_t c = lexer->lookahead;
    if (c != '\n' && c != '}' && c != ')' && c != ']' && c != ',' && c != '/' && !lexer->eof(lexer)) {
      lexer->mark_end(lexer);
      lexer->result_symbol = TRANSFER_VALUE;
      return true;
    }
  }

  // `e*` forwards failures and effects (spec 5.8.2) unless an operand can start
  // on the same line, which makes the `*` a multiplication (blood/syntax/expressions.blood,
  // at_forward): a name, a literal, `(`, `[`, `{` or `-`. The word `given` starts none.
  if (valid_symbols[FORWARD_STAR] && lexer->lookahead == '*') {
    lexer->advance(lexer, false);
    if (lexer->lookahead == '=') {
      if (!valid_symbols[COMPOUND_ASSIGNMENT_OPERATOR]) return false;
      lexer->advance(lexer, false);
      lexer->mark_end(lexer);
      lexer->result_symbol = COMPOUND_ASSIGNMENT_OPERATOR;
      return true;
    }
    lexer->mark_end(lexer);
    while (lexer->lookahead == ' ' || lexer->lookahead == '\t' || lexer->lookahead == '\r') {
      lexer->advance(lexer, false);
    }
    const int32_t c = lexer->lookahead;
    bool operand = is_word(c) || c == '"' || c == '(' || c == '[' || c == '{' || c == '-';
    if (c == 'g') {
      const char *given = "given";
      while (*given && lexer->lookahead == *given) {
        lexer->advance(lexer, false);
        given++;
      }
      operand = *given || is_word(lexer->lookahead);
    }
    if (operand) return false;
    lexer->result_symbol = FORWARD_STAR;
    return true;
  }

  // Attached question marks are postfix operators. Do not consume a
  // comparison after propagation or a generic type's closing bracket.
  if (spaced && lexer->lookahead == '?') {
    lexer->advance(lexer, false);
    enum TokenType op = CONDITIONAL;
    if (lexer->lookahead == '>' || lexer->lookahead == '?') {
      op = lexer->lookahead == '>' ? REVERSE_CONDITIONAL : FALLBACK;
      lexer->advance(lexer, false);
    }
    if (!valid_symbols[op] || (lexer->lookahead != ' ' && lexer->lookahead != '\t' &&
        lexer->lookahead != '\n' && lexer->lookahead != '\r')) return false;
    lexer->mark_end(lexer);
    lexer->result_symbol = op;
    return true;
  }

  if (valid_symbols[SAME_LINE] &&
      ((lexer->lookahead >= 'A' && lexer->lookahead <= 'Z') ||
       (lexer->lookahead >= 'a' && lexer->lookahead <= 'z') || lexer->lookahead == '_' || lexer->lookahead == '.')) {
    lexer->mark_end(lexer);
    lexer->result_symbol = SAME_LINE;
    return true;
  }

  // A new line before `..rest` or `.Red` starts a match arm, never a range or a selection.
  if ((valid_symbols[RANGE_OPERATOR] || valid_symbols[MEMBER_DOT]) && lexer->lookahead == '.') {
    enum TokenType op = MEMBER_DOT;
    lexer->advance(lexer, false);
    if (lexer->lookahead == '.') {
      op = RANGE_OPERATOR;
      lexer->advance(lexer, false);
    }
    if (!valid_symbols[op]) return false;
    lexer->mark_end(lexer);
    lexer->result_symbol = op;
    return true;
  }

  // A trailing lambda starts on the call's line. Leave longer names intact.
  if (valid_symbols[FN_SAME_LINE] && lexer->lookahead == 'f') {
    lexer->advance(lexer, false);
    if (lexer->lookahead != 'n') return false;
    lexer->advance(lexer, false);
    if (is_word(lexer->lookahead)) return false;
    lexer->mark_end(lexer);
    lexer->result_symbol = FN_SAME_LINE;
    return true;
  }

  if (valid_symbols[BRACE_SAME_LINE] && lexer->lookahead == '{') {
    lexer->advance(lexer, false);
    lexer->mark_end(lexer);
    lexer->result_symbol = BRACE_SAME_LINE;
    return true;
  }

  if (valid_symbols[CALL_OPEN] && lexer->lookahead == '(') {
    lexer->advance(lexer, false);
    lexer->mark_end(lexer);
    lexer->result_symbol = CALL_OPEN;
    return true;
  }

  // A same-line `[` after a complete expression is always an index. Where the
  // grammar allows no index (after `e?` or `e!?`: there is no optional
  // indexing), it is still lexed as one, so `xs?[0]` is a syntax error instead
  // of `xs?` followed by the list literal `[0]`.
  if (lexer->lookahead == '[') {
    lexer->advance(lexer, false);
    lexer->mark_end(lexer);
    lexer->result_symbol = INDEX_OPEN;
    return true;
  }

  // Compound assignment must start on the variable's line. Scan it here
  // so the binary minus token cannot consume the first character of -=.
  const int32_t op = lexer->lookahead;
  const bool compound = valid_symbols[COMPOUND_ASSIGNMENT_OPERATOR];
  if ((compound && (op == '+' || op == '-' || op == '*' || op == '/' || op == '%')) ||
      (valid_symbols[BINARY_MINUS] && op == '-')) {
    lexer->advance(lexer, false);
    if (compound && lexer->lookahead == '=') {
      lexer->advance(lexer, false);
      lexer->mark_end(lexer);
      lexer->result_symbol = COMPOUND_ASSIGNMENT_OPERATOR;
      return true;
    }
    if (op != '-' || !valid_symbols[BINARY_MINUS] || lexer->lookahead == '>') return false;
    lexer->mark_end(lexer);
    lexer->result_symbol = BINARY_MINUS;
    return true;
  }

  return false;
}
