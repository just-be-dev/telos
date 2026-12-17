//! The checked interfaces as data ([`crate::interface`]): the structured part of each
//! [`Signature`](crate::report::Signature) and the declarations types name.

use std::collections::HashMap;

use telos_syntax::ast::{Alternative as AstAlternative, OpParam, Param, TypeBody};

use super::{Checked, Checker, Global};
use crate::interface::{
    AliasInterface, Alternative, EffectInterface, ErrorInterface, Field, Instance, Interfaces,
    Operation, TypeTerm, UnionInterface, written,
};
use crate::types::{Ty, VarId};

/// The structured part of a signature.
pub(super) struct Exported {
    pub(super) fields: Vec<Field>,
    pub(super) result_type: Option<TypeTerm>,
    pub(super) written_result: Option<String>,
    pub(super) type_vars: Vec<String>,
    pub(super) instances: Vec<Instance>,
}

fn param_field(p: &Param, ty: TypeTerm) -> Field {
    Field { name: Some(p.name.name.clone()), ty, written: p.ty.as_ref().map(written) }
}

fn op_field(p: &OpParam, ty: TypeTerm) -> Field {
    Field { name: p.name.as_ref().map(|n| n.name.clone()), ty, written: Some(written(&p.ty)) }
}

impl Checker<'_> {
    /// The structured signature of `decl`, whose checked type is `ty`.
    pub(super) fn export_signature(&self, decl: Checked<'_>, ty: &Ty) -> Exported {
        let name = decl.name();
        let mut names: HashMap<VarId, String> = HashMap::new();
        // A function with tracked requirements was generalized together with their
        // arguments: read both from that scheme so variables agree.
        let (sig, instances): (Ty, Vec<(String, Vec<Ty>)>) =
            match self.req_arg_schemes.get(name).map(|(e, s)| (e, self.store.prune(&s.ty))) {
                Some((effects, Ty::Tuple(parts))) if !parts.is_empty() => {
                    let mut parts = parts.into_iter();
                    let sig = parts.next().unwrap_or(Ty::Unknown);
                    let args = effects
                        .iter()
                        .cloned()
                        .zip(parts.map(|p| match self.store.prune(&p) {
                            Ty::Tuple(items) => items,
                            _ => Vec::new(),
                        }))
                        .collect();
                    (sig, args)
                }
                _ => (ty.clone(), self.decl_effect_args.get(name).cloned().unwrap_or_default()),
            };
        let params = decl.params();
        let (fields, result_type) = match self.store.prune(&sig) {
            Ty::Fn(ps, ret, _) => {
                let fields = ps
                    .iter()
                    .enumerate()
                    .map(|(i, p)| {
                        let t = self.store.term(p, &mut names);
                        match params.get(i) {
                            Some(param) => param_field(param, t),
                            None => Field { name: None, ty: t, written: None },
                        }
                    })
                    .collect();
                (fields, Some(self.store.term(&ret, &mut names)))
            }
            Ty::Handler(h) => {
                let fields = h
                    .params
                    .iter()
                    .zip(params)
                    .map(|(p, param)| param_field(param, self.store.term(p, &mut names)))
                    .collect();
                (fields, None)
            }
            _ => (Vec::new(), None),
        };
        let instances: Vec<Instance> = instances
            .iter()
            .filter(|(_, args)| !args.is_empty())
            .map(|(effect, args)| Instance {
                effect: effect.clone(),
                args: args.iter().map(|a| self.store.term(a, &mut names)).collect(),
            })
            .collect();
        let mut type_vars = Vec::new();
        for f in &fields {
            f.ty.variables(&mut type_vars);
        }
        if let Some(r) = &result_type {
            r.variables(&mut type_vars);
        }
        for i in &instances {
            i.args.iter().for_each(|a| a.variables(&mut type_vars));
        }
        let written_result = match decl {
            Checked::Fn(d) => d.ret.as_ref().map(written),
            _ => None,
        };
        Exported { fields, result_type, written_result, type_vars, instances }
    }

    /// The effects, unions, aliases and errors as data.
    pub(super) fn export_interfaces(&mut self) -> Interfaces {
        let mut out = Interfaces::default();
        let decls: Vec<(String, Global<'_>)> =
            self.decls.iter().map(|(n, g)| (n.clone(), *g)).collect();
        for (name, global) in &decls {
            match global {
                Global::Effect(d) => {
                    let Some(sig) = self.effects.get(name) else { continue };
                    let mut names: HashMap<VarId, String> = HashMap::new();
                    let mut ops: Vec<(Vec<Ty>, Ty)> =
                        sig.ops.iter().map(|o| (o.params.clone(), o.answer.clone())).collect();
                    if let Some(scheme) = &sig.generic
                        && let Ty::Tuple(parts) = self.store.prune(&scheme.ty)
                    {
                        let mut parts = parts.into_iter();
                        if let Some(Ty::Tuple(args)) = parts.next() {
                            for (a, p) in args.iter().zip(&sig.param_names) {
                                if let Ty::Var(v) = self.store.prune(a) {
                                    names.insert(v, p.clone());
                                }
                            }
                        }
                        let rest: Vec<Ty> = parts.collect();
                        ops = rest
                            .chunks(2)
                            .map(|pair| {
                                let params = match pair.first().map(|p| self.store.prune(p)) {
                                    Some(Ty::Tuple(items)) => items,
                                    _ => Vec::new(),
                                };
                                (params, pair.get(1).cloned().unwrap_or(Ty::Unknown))
                            })
                            .collect();
                    }
                    let operations = sig
                        .ops
                        .iter()
                        .zip(ops)
                        .map(|(op, (params, answer))| {
                            let case = d.cases.iter().find(|c| c.name.name == op.name);
                            let params = params
                                .iter()
                                .enumerate()
                                .map(|(i, p)| {
                                    let t = self.store.term(p, &mut names);
                                    match case.and_then(|c| c.params.get(i)) {
                                        Some(param) => op_field(param, t),
                                        None => Field { name: None, ty: t, written: None },
                                    }
                                })
                                .collect();
                            Operation {
                                name: op.name.clone(),
                                params,
                                answer: self.store.term(&answer, &mut names),
                                written_answer: case.and_then(|c| c.answer.as_ref()).map(written),
                            }
                        })
                        .collect();
                    let includes = self.store.includes.get(name).cloned().unwrap_or_default();
                    out.effects.insert(
                        name.clone(),
                        EffectInterface {
                            type_params: sig.param_names.clone(),
                            keys: sig.keys,
                            operations,
                            includes,
                        },
                    );
                }
                Global::Error(d) => {
                    let mut names = HashMap::new();
                    let types = self.errors.get(name).cloned().unwrap_or_default();
                    let fields = d
                        .fields
                        .iter()
                        .zip(types)
                        .map(|(f, t)| param_field(f, self.store.term(&t, &mut names)))
                        .collect();
                    out.errors.insert(name.clone(), ErrorInterface { fields });
                }
                Global::ErrorSet(_) | Global::Checked(_) => {}
            }
        }
        let unions: Vec<(String, crate::types::UnionDef)> =
            self.store.unions.iter().map(|(n, d)| (n.clone(), d.clone())).collect();
        for (name, def) in unions {
            let mut names: HashMap<VarId, String> = HashMap::new();
            let type_params: Vec<String> = self
                .types
                .get(&name)
                .map(|d| d.params.iter().map(|p| p.name.clone()).collect())
                .unwrap_or_default();
            for (v, p) in def.params.iter().zip(&type_params) {
                names.insert(*v, p.clone());
            }
            let alternatives = def
                .alts
                .iter()
                .map(|alt| {
                    let written_fields = self.types.get(&alt.owner).and_then(|d| match &d.body {
                        TypeBody::Union(alts) => alts.iter().find_map(|a| match a {
                            AstAlternative::Ctor { name, fields, .. } if name.name == alt.name => {
                                Some(fields)
                            }
                            _ => None,
                        }),
                        TypeBody::Alias(_) => None,
                    });
                    let fields = alt
                        .fields
                        .iter()
                        .enumerate()
                        .map(|(i, f)| {
                            let t = self.store.term(f, &mut names);
                            match written_fields.and_then(|w| w.get(i)) {
                                // A field spread from another union keeps its name; its
                                // annotation is in terms of the owner's parameters.
                                Some(p) if alt.owner == name => op_field(p, t),
                                Some(p) => Field {
                                    name: p.name.as_ref().map(|n| n.name.clone()),
                                    ty: t,
                                    written: None,
                                },
                                None => Field { name: None, ty: t, written: None },
                            }
                        })
                        .collect();
                    Alternative { owner: alt.owner.clone(), name: alt.name.clone(), fields }
                })
                .collect();
            out.unions.insert(name, UnionInterface { type_params, alternatives });
        }
        let aliases: Vec<_> = self
            .types
            .iter()
            .filter_map(|(n, d)| match &d.body {
                TypeBody::Alias(body) => Some((n.clone(), *d, body)),
                TypeBody::Union(_) => None,
            })
            .collect();
        for (name, decl, body) in aliases {
            let params: HashMap<String, Ty> =
                decl.params.iter().map(|p| (p.name.clone(), self.store.rigid(&p.name))).collect();
            let saved = std::mem::replace(&mut self.decl_params, params);
            self.expanding.push(name.clone());
            let ty = self.at_site(decl.span, |c| c.resolve(body));
            self.expanding.pop();
            self.decl_params = saved;
            let target = self.store.term(&ty, &mut HashMap::new());
            let type_params = decl.params.iter().map(|p| p.name.clone()).collect();
            out.aliases.insert(name, AliasInterface { type_params, target });
        }
        out
    }
}
