// External scanner for tree-sitter-telos.
//
// The Telos prototype parser ends an expression at a line break, so
// `f\n(x)` and `a\n-1` are two statements each, not a call and a subtraction.
// This scanner emits CALL_OPEN for a `(` and BINARY_MINUS for a `-` only when
// it sits on the same line as the preceding token. After a newline the
// character is lexed as an ordinary `(` or `-` and starts a new expression.

#include "tree_sitter/parser.h"

enum TokenType {
  CALL_OPEN,
  BINARY_MINUS,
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

bool tree_sitter_telos_external_scanner_scan(void *payload, TSLexer *lexer, const bool *valid_symbols) {
  (void)payload;
  // During error recovery every symbol is valid; let the internal lexer work.
  if (valid_symbols[ERROR_SENTINEL]) return false;
  if (!valid_symbols[CALL_OPEN] && !valid_symbols[BINARY_MINUS]) return false;

  // Skip horizontal whitespace only: a newline (or a comment, which runs to
  // the end of the line) means the expression has ended.
  while (lexer->lookahead == ' ' || lexer->lookahead == '\t' || lexer->lookahead == '\r') {
    lexer->advance(lexer, true);
  }

  if (valid_symbols[CALL_OPEN] && lexer->lookahead == '(') {
    lexer->advance(lexer, false);
    lexer->mark_end(lexer);
    lexer->result_symbol = CALL_OPEN;
    return true;
  }

  if (valid_symbols[BINARY_MINUS] && lexer->lookahead == '-') {
    lexer->advance(lexer, false);
    lexer->mark_end(lexer);
    // `->` is an arrow, not a minus.
    if (lexer->lookahead == '>') return false;
    lexer->result_symbol = BINARY_MINUS;
    return true;
  }

  return false;
}
