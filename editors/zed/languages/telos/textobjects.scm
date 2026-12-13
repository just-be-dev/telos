(function_declaration
  body: (block
    "{"
    (_)* @function.inside
    "}")) @function.around

(lambda_expression
  body: (block
    "{"
    (_)* @function.inside
    "}")) @function.around

(operation_clause
  body: (_) @function.inside) @function.around

(impl_declaration
  body: (impl_body
    "{"
    (_)* @class.inside
    "}")) @class.around

(effect_declaration
  (operation_declaration)+ @class.inside) @class.around

(comment)+ @comment.around
