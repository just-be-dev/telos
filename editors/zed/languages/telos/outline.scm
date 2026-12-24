(comment) @annotation

(effect_declaration
  "effect" @context
  name: (type_identifier) @name) @item

; The first case of an effect may omit its `|`.
(operation_declaration
  "|"? @context
  name: (type_identifier) @name) @item

(impl_declaration
  "impl" @context
  name: [(type_identifier) (identifier)] @name
  parameters: (parameters)? @context.extra
  "for" @context
  effect: (type_identifier) @name
  body: (impl_body
    .
    "{" @open
    "}" @close .)) @item

(operation_clause
  operation: (type_identifier) @name) @item

(operation_inclusion
  "|"? @context
  interface: (_) @name) @item

(error_declaration
  "error" @context
  name: (type_identifier) @name) @item

(type_declaration
  "type" @context
  name: (type_identifier) @name) @item

(import_declaration
  "import" @context
  path: (module_path) @name) @item

; machine Atm for ATM { ... }
(machine_declaration
  "machine" @context
  name: [(type_identifier) (identifier)] @name
  parameters: (parameters)? @context.extra
  body: (machine_body
    .
    "{" @open
    "}" @close .)) @item

; machine Counter { effect = ... }
(machine_declaration
  "machine" @context
  name: [(type_identifier) (identifier)] @name
  parameters: (parameters)? @context.extra
  body: (inline_machine_body
    .
    "{" @open
    "}" @close .)) @item

(state_case
  "|"? @context
  name: (type_identifier) @name) @item

(machine_clause
  state: (_) @name
  operation: (type_identifier) @name) @item

(machine_group
  state: (_) @name) @item

(group_clause
  operation: (type_identifier) @name) @item

(function_declaration
  "fn" @context
  name: (identifier) @name
  parameters: (parameters) @context.extra
  body: (block
    .
    "{" @open
    "}" @close .)) @item
