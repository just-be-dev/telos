// Reads the schemas that distilled's operations carry at run time.
import * as SchemaAST from "effect/SchemaAST";

type Schema = { readonly ast: SchemaAST.AST };

export const open = (ast: SchemaAST.AST): SchemaAST.AST =>
  SchemaAST.isSuspend(ast) ? open(ast.thunk()) : ast;

const missing = (ast: SchemaAST.AST) => SchemaAST.isUndefined(ast) || SchemaAST.isNull(ast);

/** What is left of a union without `undefined` and `null`, and whether they were there. */
export function present(node: SchemaAST.AST): {
  readonly ast: SchemaAST.AST;
  readonly optional: boolean;
} {
  const ast = open(node);
  if (!SchemaAST.isUnion(ast)) return { ast, optional: false };
  const all = ast.types.map(open);
  const [only, ...more] = all.filter((t) => !missing(t));
  if (only === undefined || more.length > 0) return { ast, optional: false };
  const inner = present(only);
  return { ast: inner.ast, optional: inner.optional || all.length > 1 };
}

export const fieldsOf = ({ ast }: Schema) => {
  const object = open(ast);
  if (!SchemaAST.isObjects(object)) return [];
  return object.propertySignatures.map((p) => ({ name: String(p.name), ...present(p.type) }));
};
