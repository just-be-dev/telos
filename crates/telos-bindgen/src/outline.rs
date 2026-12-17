//! The `outline` target: a Markdown description of the host surface of the bound
//! entries (what to call, what to implement, the types crossing the boundary) with
//! the host names the naming policy gives them. It needs no runtime, so it is the
//! reference target for the framework itself and a review aid for the language
//! targets: their names are the ones listed here.

use std::fmt::Write as _;

use crate::generator::{Bindings, GenerateError, Generator, Input, header};
use crate::model::{Contract, Field, Row, Type, TypeBody};
use crate::names::{self, Case, DeclarationNames};

/// The `outline` target.
#[derive(Clone, Copy, Debug, Default)]
pub struct Outline;

impl Generator for Outline {
    fn target(&self) -> &'static str {
        "outline"
    }

    fn description(&self) -> &'static str {
        "Markdown outline of the host surface and its host names (no code)"
    }

    fn generate(&self, input: &Input<'_>) -> Result<Bindings, GenerateError> {
        let mut bindings = Bindings::new();
        bindings.add("outline.md", outline(input.contract))?;
        Ok(bindings)
    }
}

fn fields(fields: &[Field]) -> String {
    fields
        .iter()
        .enumerate()
        .map(|(i, f)| {
            let ty = f.written.clone().unwrap_or_else(|| f.ty.to_string());
            match &f.name {
                Some(n) => format!("{n}: {ty}"),
                None => format!("_{i}: {ty}"),
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn generics(params: &[String]) -> String {
    if params.is_empty() { String::new() } else { format!("<{}>", params.join(", ")) }
}

/// The outline of `contract` (infallible: every contract has one).
fn outline(contract: &Contract) -> String {
    let names = DeclarationNames::new(contract);
    let pascal = |key: &str| names.identifier(key, Case::Pascal, &[]);
    let mut out = header("outline", contract, ">");
    let _ = writeln!(out, "\n# Host surface of `{}`\n", contract.module);
    out.push_str("Host names: entries and operations in snake_case and camelCase, ");
    out.push_str("declarations in PascalCase, before reserved-word escapes.\n\n## Entries\n");
    for e in &contract.entries {
        let result = e
            .written_result
            .clone()
            .or_else(|| e.result.as_ref().map(Type::to_string))
            .unwrap_or_else(|| "?".to_owned());
        let _ = writeln!(
            out,
            "\n### `{}{}({}) -> {result}`\n",
            e.name,
            generics(&e.type_params),
            fields(&e.params)
        );
        let _ = writeln!(
            out,
            "- host: `{}` / `{}`",
            names::identifier(&e.name, Case::Snake, &[]),
            names::identifier(&e.name, Case::Camel, &[])
        );
        let requires: Vec<String> =
            e.requires
                .iter()
                .map(|r| {
                    let args =
                        e.instances.iter().find(|i| &i.effect == r).map(|i| {
                            i.args.iter().map(Type::to_string).collect::<Vec<_>>().join(", ")
                        });
                    args.map_or_else(|| format!("`{r}`"), |a| format!("`{r}<{a}>`"))
                })
                .collect();
        let starts = if requires.is_empty() {
            "a plain call".to_owned()
        } else {
            format!("an execution granting {}", requires.join(", "))
        };
        let row = match e.row {
            Row::Declared => "declared",
            Row::Inferred => "inferred",
        };
        let _ = writeln!(out, "- starts: {starts} ({row} row)");
        if !e.callback_params.is_empty() {
            let _ = writeln!(out, "- callback parameters: {:?}", e.callback_params);
        }
    }
    if !contract.effects.is_empty() {
        out.push_str("\n## Effects the host implements\n");
    }
    for (key, e) in &contract.effects {
        let _ = writeln!(
            out,
            "\n### `{key}{}` (module `{}`, host `{}`)\n",
            generics(&e.type_params),
            e.module,
            pascal(key)
        );
        if e.declared == Some(false) {
            out.push_str("- no declaration to describe\n");
        }
        if e.keys > 0 {
            let _ = writeln!(out, "- keys: the first {} type parameter(s)", e.keys);
        }
        for op in &e.operations {
            let answer = op.written_answer.clone().unwrap_or_else(|| op.answer.to_string());
            let owner = contract.operation_owner(key, &op.name).unwrap_or(key);
            let from = if owner == key { String::new() } else { format!(", from `{owner}`") };
            let _ = writeln!(
                out,
                "- `{}({}) -> {answer}` (host `{}` / `{}`{from})",
                op.name,
                fields(&op.params),
                names::identifier(&op.name, Case::Snake, &[]),
                names::identifier(&op.name, Case::Camel, &[]),
            );
        }
    }
    if !contract.types.is_empty() {
        out.push_str("\n## Types\n");
    }
    for (key, t) in &contract.types {
        let host = pascal(key);
        match &t.body {
            TypeBody::Union { type_params, alternatives: None } => {
                let _ = writeln!(
                    out,
                    "\n### `{key}{}` (opaque, host `{host}`)\n\n- held by the host, not built or opened",
                    generics(type_params)
                );
            }
            TypeBody::Union { type_params, alternatives: Some(alts) } => {
                let _ = writeln!(
                    out,
                    "\n### `{key}{}` (union, host `{host}`)\n",
                    generics(type_params)
                );
                for a in alts {
                    let payload = if a.fields.is_empty() {
                        String::new()
                    } else {
                        format!("({})", fields(&a.fields))
                    };
                    let _ = writeln!(out, "- `{}{payload}`", a.name);
                }
            }
            TypeBody::Alias { type_params, target } => {
                let _ = writeln!(
                    out,
                    "\n### `{key}{}` (alias, host `{host}`)\n\n- `{target}`",
                    generics(type_params)
                );
            }
        }
    }
    if !contract.errors.is_empty() {
        out.push_str("\n## Errors\n\n");
    }
    for (key, e) in &contract.errors {
        let payload =
            if e.fields.is_empty() { String::new() } else { format!("({})", fields(&e.fields)) };
        let _ = writeln!(out, "- `{key}{payload}` (host `{}`)", pascal(key));
    }
    out
}
