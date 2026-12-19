use super::{Body, Missing, Predicate, Result, Shape, Terms, declarations, store};
use crate::fasthash::HashSet;
use declarations::traits::{Application, Goal, Outcome, UNSATISFIED};

impl Body<'_, '_> {
    pub(super) fn retain_body_const_drops(&mut self) -> Result<()> {
        let typed = &self.checker.typed;
        if !self.execution.const_function
            || self.const_query
            || typed.aggregates.destructors.is_empty()
        {
            return Ok(());
        }
        let Some(definition) = self
            .checker
            .graph
            .role(crate::names::source_bindings::Role::Destruct)
        else {
            return Ok(());
        };
        let scope = self.scratch.closure_contract_owner;
        let parameters = scope.and_then(|owner| typed.function_body(owner)).map_or(
            store::List::EMPTY,
            |function| {
                let Shape::Function { parameters, .. } = typed.types.get(function.signature) else {
                    unreachable!()
                };
                parameters
            },
        );
        let candidates = self
            .scratch
            .nodes
            .iter()
            .map(|&(site, _)| {
                typed.facts[site.file.index()][site.node.index()].ok_or(Missing("expression type"))
            })
            .chain(
                self.scratch
                    .local_types
                    .iter()
                    .map(|&(def, _)| typed.definition_type(def)),
            )
            .chain(typed.types.lists.get(parameters).iter().copied().map(Ok));
        let mut required = Vec::new();
        for candidate in candidates {
            let ty = candidate?;
            let needs_proof = if let Some(method) = typed.custom_drop(ty) {
                typed.imported_const_functions.contains(&method)
                    || typed
                        .const_methods
                        .as_ref()
                        .is_some_and(|methods| methods.contains(&method))
            } else {
                typed.types.storage_needs_drop(ty)
                    && matches!(
                        typed.types.get(ty),
                        Shape::Aggregate(..)
                            | Shape::Tuple(..)
                            | Shape::Array(..)
                            | Shape::DependentArray(..)
                            | Shape::Slice(..)
                            | Shape::Closure(..)
                            | Shape::Projection(..)
                    )
            };
            if needs_proof {
                required.push(ty);
            }
        }
        required.sort_unstable_by_key(|ty| ty.index());
        required.dedup();
        if required.is_empty() {
            return Ok(());
        }
        let root = self.regions.root;
        let mut proved = Vec::new();
        let mut terms = Terms::default();
        let work = &mut self.scratch.trait_work;
        for ty in required {
            let application = Application {
                definition,
                subject: ty,
                lifetimes: store::List::EMPTY,
                arguments: store::List::EMPTY,
            };
            match self.checker.check_const_trait_call(
                root,
                scope,
                application,
                (&mut work.proof, &mut terms),
            ) {
                Ok(()) => proved.push(ty),
                Err(error) if error.has_message(UNSATISFIED) => {}
                Err(error) => return Err(error),
            }
        }
        if !proved.is_empty() {
            self.checker
                .typed
                .contracts
                .body_const_drops
                .get_or_insert_with(Box::default)
                .insert(root, proved.into_boxed_slice());
        }
        Ok(())
    }

    pub(super) fn retain_body_copies(&mut self) -> Result<()> {
        if !self.checker.for_lowir || self.const_query {
            return Ok(());
        }
        let Some(owner) = self.trait_owner.or(self.scratch.closure_contract_owner) else {
            return Ok(());
        };
        let Some(definition) = self
            .checker
            .graph
            .role(crate::names::source_bindings::Role::Copy)
        else {
            return Ok(());
        };
        let mut seen = HashSet::default();
        let mut proved = Vec::new();
        let mut conditional = Vec::new();
        let mut terms = None;
        let mut inherited_copies = None;
        let mut components = Vec::new();
        // An inherited field is a value read even though no field
        // expression appears in a struct update. Use the instantiated
        // field type that the IR will read and the same per-body proofs
        // as for an explicit field expression.
        let inherited = self.scratch.inherited_fields.as_slice();
        if !inherited.is_empty() {
            self.checker.prepare_applications()?;
            let typed = &self.checker.typed;
            for &(site, field) in inherited {
                let owner = typed.facts[site.file.index()][site.node.index()]
                    .ok_or(Missing("struct update type"))?;
                components.push((site, typed.aggregates.field_type(owner, field)));
            }
        }
        let expressions = self.scratch.nodes.len();
        let locals = expressions + self.scratch.local_types.len();
        let calls = locals + self.scratch.method_calls.len();
        for index in 0.. {
            let (site, ty) = if index < expressions {
                let site = self.scratch.nodes[index].0;
                (
                    site,
                    self.checker.typed.facts[site.file.index()][site.node.index()]
                        .ok_or(Missing("expression type"))?,
                )
            } else if index < locals {
                // Destructuring can read a field without an expression of
                // that type. Its binding still needs the body's Copy proof.
                let def = self.scratch.local_types[index - expressions].0;
                (
                    self.checker
                        .graph
                        .def(def)
                        .site
                        .unwrap_or(self.regions.root),
                    self.checker.typed.definition_type(def)?,
                )
            } else if index < calls {
                // A by-value receiver reached by autoderef has the inner
                // type, while its source expression still has the outer type.
                let Some((site, receiver)) =
                    self.scratch.method_calls[index - locals].value_receiver()
                else {
                    continue;
                };
                (site, self.finish_term(receiver)?)
            } else if let Some(&component) = components.get(index - calls) {
                component
            } else {
                break;
            };
            let types = &self.checker.typed.types;
            // Copying an array or a tuple copies each element. The region
            // check proves the compound from its elements' Copy proofs here.
            match types.get(ty) {
                Shape::Tuple(fields) => {
                    if open_compound(types, ty) && seen.insert(ty) {
                        let fields = types.lists.get(fields).iter();
                        components.extend(fields.map(|&field| (site, field)));
                    }
                    continue;
                }
                Shape::Array(element, _) | Shape::DependentArray(element, _) => {
                    if open_compound(types, ty) && seen.insert(ty) {
                        components.push((site, element));
                    }
                    continue;
                }
                _ => {}
            }
            // A method can constrain an impl parameter only for that call.
            // Its closures inherit the bound without changing the nominal type.
            if (matches!(types.get(ty), Shape::Projection(..))
                || self.scratch.closure_body && matches!(types.get(ty), Shape::Parameter(..)))
                && !types.is_copy(ty)
                && seen.insert(ty)
            {
                let application = Application {
                    definition,
                    subject: ty,
                    lifetimes: store::List::EMPTY,
                    arguments: store::List::EMPTY,
                };
                let available = if self.trait_owner.is_some() {
                    self.prepare_trait_assumptions()?;
                    self.scratch.trait_work.assumptions.contains(application)
                } else {
                    // Region-free caller premises use the same type IDs in
                    // a closure. Its regions and local proofs remain separate.
                    inherited_copies
                        .get_or_insert_with(|| {
                            self.checker
                                .owner_predicates(owner)
                                .iter()
                                .filter_map(|&(_, predicate)| match predicate {
                                    Predicate::Trait(copy)
                                        if copy.definition == definition
                                            && !self
                                                .checker
                                                .typed
                                                .types
                                                .has_regions(copy.subject) =>
                                    {
                                        Some(copy)
                                    }
                                    _ => None,
                                })
                                .collect::<HashSet<_>>()
                        })
                        .contains(&application)
                };
                if available {
                    proved.push(ty);
                }
                continue;
            }
            if !matches!(types.get(ty), Shape::Aggregate(..))
                || types.is_copy(ty)
                || !types.has_parameters(ty) && !types.has_regions(ty)
                || !seen.insert(ty)
                || !self.checker.has_copy_candidate(site, definition, ty)?
            {
                continue;
            }
            self.prepare_trait_assumptions()?;
            let work = &mut self.scratch.trait_work;
            let terms = terms.get_or_insert_with(Terms::default);
            terms.reset();
            let goal = Goal {
                definition,
                subject: ty.into(),
                arguments: Vec::new(),
                lifetimes: store::List::EMPTY,
                assumption_only: false,
                origin: None,
            };
            let outcome =
                work.proof
                    .prove(self.checker, site, terms, &work.assumptions, &goal, None)?;
            if matches!(outcome, Outcome::Proven(_))
                && self
                    .checker
                    .copy_requirements_are_formed(ty, &work.proof, true)
            {
                let regions: Box<[_]> = work
                    .proof
                    .requirements
                    .iter()
                    .copied()
                    .filter(|predicate| {
                        matches!(predicate, Predicate::Type(..) | Predicate::Region(..))
                    })
                    .collect();
                if regions.is_empty() {
                    proved.push(ty);
                } else {
                    conditional.push(super::super::regions::ConditionalCopy { ty, regions });
                }
            }
        }
        if !proved.is_empty() {
            self.checker
                .typed
                .contracts
                .body_copies
                .get_or_insert_with(Box::default)
                .insert(self.regions.root, proved.into_boxed_slice());
        }
        if !conditional.is_empty() {
            self.checker
                .typed
                .contracts
                .conditional_copies
                .get_or_insert_with(Box::default)
                .insert(self.regions.root, conditional.into_boxed_slice());
        }
        Ok(())
    }
}

/// Whether a compound's Copy property can depend on the body's bounds.
fn open_compound(types: &store::Types, ty: store::TypeId) -> bool {
    !types.is_copy(ty) && (types.has_parameters(ty) || types.has_regions(ty))
}
