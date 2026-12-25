use super::{
    Generics, Graph, List, Range, Result, Shape, Substitute, Terms, TypeId, TypedCrate, is_identity,
};
use crate::names::types::HashSet;
use crate::names::types::declarations::generics::substitute::Scratch;

/// Complete metadata widths for referents that have no by-value use.
#[derive(Default)]
pub(super) struct PointerWidths {
    resolved: HashSet<TypeId>,
    path: Vec<TypeId>,
    substitution: Scratch,
}

impl PointerWidths {
    pub(super) fn prepare(
        &mut self,
        graph: &Graph,
        typed: &mut TypedCrate,
        generics: &Generics,
        range: Range<usize>,
        terms: &mut Terms,
    ) -> Result<()> {
        self.resolved.clear();
        for index in range {
            let ty = TypeId::new(index);
            let (Shape::Reference(_, _, pointee) | Shape::Pointer(_, pointee)) =
                typed.types.get(ty)
            else {
                continue;
            };
            if typed.types.has_parameters(pointee) || self.resolved.contains(&pointee) {
                continue;
            }
            if !matches!(
                typed.types.get(pointee),
                Shape::Aggregate(..) | Shape::Tuple(..) | Shape::Pattern(..)
            ) {
                continue;
            }
            self.complete(graph, typed, generics, pointee, terms)?;
        }
        Ok(())
    }

    fn complete(
        &mut self,
        graph: &Graph,
        crate_data: &mut TypedCrate,
        generics: &Generics,
        mut ty: TypeId,
        terms: &mut Terms,
    ) -> Result<()> {
        self.path.clear();
        for _ in 0..128 {
            let types = &mut crate_data.types;
            let aggregates = &crate_data.aggregates;
            let next = match types.get(ty) {
                _ if self.resolved.contains(&ty) => None,
                Shape::Aggregate(def, nominal, lifetimes, arguments) => {
                    let Some(field) = aggregates.struct_tail(nominal) else {
                        break;
                    };
                    let declaration = &aggregates.nominals[nominal as usize];
                    if types.sized(declaration.ty) && !declaration.projected_fields {
                        break;
                    }
                    if arguments != List::EMPTY && !aggregates.has_applied_fields(ty) {
                        // Form just the tail. Following the rest of an application
                        // through pointers could expand a recursive type forever.
                        let arguments = types.arguments.get(arguments).to_vec();
                        let lifetimes = types.region_lists.get(lifetimes).to_vec();
                        let declared = aggregates.fields[field as usize].ty;
                        terms.reset();
                        let mut substitute =
                            Substitute::new(types, terms, graph, declaration.source, |parameter| {
                                generics.argument(def, &arguments, parameter)
                            });
                        if !is_identity(&lifetimes) {
                            substitute = substitute.with_region_arguments(&lifetimes);
                        }
                        let Some(tail) = substitute
                            .apply_reusing(declared, &mut self.substitution)?
                            .concrete()
                        else {
                            return Ok(());
                        };
                        Some(tail)
                    } else {
                        Some(aggregates.field_type(ty, field))
                    }
                }
                Shape::Tuple(fields) => types.lists.get(fields).last().copied(),
                Shape::Pattern(base, _) => Some(base),
                Shape::Opaque(..) => {
                    let Some(tail) = types.revealed(ty) else {
                        return Ok(());
                    };
                    Some(tail)
                }
                Shape::Parameter(..) | Shape::Projection(..) => return Ok(()),
                _ => None,
            };
            let Some(next) = next else { break };
            self.path.push(ty);
            ty = next;
        }
        if self.path.len() == 128 || crate_data.types.has_parameters(ty) {
            return Ok(());
        }
        for pointee in self.path.drain(..) {
            crate_data.types.retain_pointee_width(pointee, ty);
            self.resolved.insert(pointee);
        }
        Ok(())
    }
}
