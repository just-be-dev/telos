(comment) @annotation

(effect_declaration
  "effect" @context
  name: (type_identifier) @name) @item

(operation_declaration
  "|" @context
  name: (type_identifier) @name) @item

(impl_declaration
  "impl" @context
  name: (identifier) @name
  parameters: (parameters) @context.extra
  "for" @context
  effect: (type_identifier) @name
  body: (impl_body
    .
    "{" @open
    "}" @close .)) @item

(operation_clause
  operation: (type_identifier) @name) @item

(function_declaration
  "fn" @context
  name: (identifier) @name
  parameters: (parameters) @context.extra
  body: (block
    .
    "{" @open
    "}" @close .)) @item
