use super::{
    Annotation, Application, Assumptions, Checker, Children, DefId, Evidence, GenericKind, HashSet,
    InputType, LifetimeMode, List, Predicate, ProofWork, Region, Result, Shape, Site, Syntax,
    TypeFlavor, TypeId, regions,
};
use crate::names::types::FactResult;
use crate::names::types::declarations::{SignatureParts, is_lifetime, path_argument_sites};

#[derive(Default)]
pub(in crate::names::types::declarations) struct ConcreteCaptureScope {
    outlives_targets: HashSet<DefId>,
    slots: u32,
}

impl Annotation<'_, '_> {
    pub(in crate::names::types::declarations) fn has_compound_result_equations(
        &self,
        source: Site,
        (generics, where_clause): (Children, Children),
        result: Option<Site>,
    ) -> bool {
        if !self.checker.inspect_generics
            || self.projection_parent.is_some()
            || self.checker.header_readiness.is_some()
            || !result.is_some_and(|site| {
                matches!(
                    self.checker.syntax(site),
                    Syntax::Type(TypeFlavor::Tuple, _)
                )
            })
            || self.frames[0].next == 0
            || self.frames[0]
                .names
                .values()
                .any(|slot| slot.index.is_none())
        {
            return false;
        }
        let contains_equality = |site, bounds, quantified| {
            self.checker.children(site, bounds).any(|bound| {
                let Syntax::Bound(false, binder, path, _) = self.checker.syntax(bound) else {
                    return false;
                };
                (quantified || binder.is_some())
                    && path_argument_sites(self.checker, bound.child(path), false)
                        .ok()
                        .flatten()
                        .is_some_and(|mut args| {
                            args.any(|arg| {
                                matches!(
                                    self.checker.syntax(arg),
                                    Syntax::Constraint(_, Some(_), _)
                                )
                            })
                        })
            })
        };
        self.checker.children(source, where_clause).any(|site| {
            matches!(self.checker.syntax(site), Syntax::Where(binder, _, bounds)
                if contains_equality(site, bounds, binder.is_some()))
        }) || self
            .checker
            .children(source, generics)
            .filter_map(|site| self.checker.graph.unwrapped(site))
            .any(|site| {
                let Syntax::Generic(index) = self.checker.syntax(site) else {
                    return false;
                };
                let file = self.checker.graph.modules.file(site.file);
                contains_equality(
                    site,
                    file.arena.items.generics[index as usize].bounds,
                    false,
                )
            })
    }

    pub(super) fn normalize_compound_result_equation(
        &mut self,
        source: Site,
        owner: DefId,
        projection: TypeId,
    ) -> Result<Option<TypeId>> {
        let (Some(signature), [binder]) = (self.signature_source, self.frames.as_slice()) else {
            return Ok(None);
        };
        if !matches!(binder.mode, LifetimeMode::Output) {
            return Ok(None);
        }
        let binders = binder.next;
        let Some(mut equations) = self.compound_signature_equations.take() else {
            return Ok(None);
        };
        if !self.signature_predicates_ready {
            // Inputs already assigned the signature's lifetime slots. Load
            // the predicates before the first dependent result component.
            let item = self.checker.item(signature);
            self.lower_signature_predicates(signature, item.generics, item.where_clause)?;
        }
        let result = equations.normalize(
            self.checker,
            source,
            (owner, projection, binders),
            &self.predicates,
        )?;
        self.compound_signature_equations = Some(equations);
        if result != projection {
            self.checker
                .typed
                .retain_normalized_node(source, projection, result);
        }
        Ok((result != projection).then_some(result))
    }

    pub(super) fn normalize_concrete_capture(
        &mut self,
        site: Site,
        projection: TypeId,
        member: DefId,
        goal: Application,
    ) -> Result<Option<TypeId>> {
        let (Some(source), [_, pointer]) = (self.signature_source, self.frames.as_slice()) else {
            return Ok(None);
        };
        let types = &self.checker.typed.types;
        if !pointer.names.is_empty()
            || goal.arguments != List::EMPTY
            || types.has_regions(goal.subject)
            || types.contains_projection(goal.subject)
        {
            return Ok(None);
        }
        let &[captured @ Region::Bound { depth: 1, .. }] = types.region_lists.get(goal.lifetimes)
        else {
            return Ok(None);
        };
        let Syntax::Qualified(_, Some(path), _) = self.checker.syntax(site) else {
            return Ok(None);
        };
        let Some(target) = path_argument_sites(self.checker, site.child(path), false)?
            .and_then(|mut arguments| arguments.next())
            .filter(|&name| is_lifetime(self.checker, name))
            .and_then(|name| self.checker.references.get(&name).copied())
        else {
            return Ok(None);
        };
        let scope = self.concrete_capture_scope.get_or_insert_with(|| {
            Box::new(ConcreteCaptureScope {
                outlives_targets: outlives_targets(self.checker, source),
                slots: 0,
            })
        });
        if !scope.outlives_targets.contains(&target) {
            return Ok(None);
        }
        self.checker.prove_concrete_capture(
            site,
            projection,
            member,
            goal,
            captured,
            &mut scope.slots,
        )
    }

    pub(in crate::names::types::declarations) fn normalize_captured_pointer_equations(
        &mut self,
        pointer: &mut SignatureParts,
    ) -> Result<()> {
        let (Some(owner), Some(source), [outer]) = (
            self.projection_owner,
            self.signature_source,
            self.frames.as_slice(),
        ) else {
            return Ok(());
        };
        let Shape::Function {
            binders: 0, result, ..
        } = pointer.shape
        else {
            return Ok(());
        };
        if !self.checker.inspect_traits
            || self.projection_parent.is_some()
            || outer.next == 0
            || pointer.inputs.is_empty()
            || pointer.inputs.iter().any(|&input| input != result)
        {
            return Ok(());
        }
        let binders = outer.next;
        let Some(input) = result.concrete() else {
            return Ok(());
        };
        let crate_data = &self.checker.typed;
        let Shape::Projection(member, subject, lifetimes, List::EMPTY) =
            crate_data.types.get(input)
        else {
            return Ok(());
        };
        if !matches!(crate_data.types.get(subject), Shape::Parameter(..))
            || outer.names.values().any(|slot| slot.index.is_none())
            || !crate_data
                .types
                .region_lists
                .get(lifetimes)
                .iter()
                .copied()
                .eq((0..binders).map(|index| Region::Bound { depth: 1, index }))
        {
            return Ok(());
        }
        let item = self.checker.item(source);
        let (generics, where_clause) = (item.generics, item.where_clause);
        if !self.signature_predicates_ready {
            let trait_def = self.checker.projection_goal(input).1.definition;
            if !self.has_parameter_equations(source, generics, where_clause, (trait_def, member)) {
                return Ok(());
            }
            self.lower_signature_predicates(source, generics, where_clause)?;
        }
        let Some(equations) = self.captured_subject_equations((member, subject), binders) else {
            return Ok(());
        };
        let right = equations[0].1;
        let types = &mut self.checker.typed.types;
        self.substitutions.reset();
        let enter = |region, depth| match region {
            Region::Bound {
                depth: scope,
                index,
            } if scope >= depth => Region::Bound {
                depth: scope + 1,
                index,
            },
            _ => region,
        };
        let lowered = self.substitutions.rewrite(types, right, 0, &enter);
        for &(left, _) in &equations {
            self.substitutions.rewrite(types, left, 0, &enter);
        }
        self.checker
            .record_captured_subject_equations(owner, binders, equations)?;
        for (parameter, source) in pointer.inputs.iter_mut().zip(&pointer.sources) {
            *parameter = lowered.into();
            if let InputType::Annotation(source) = *source {
                self.checker
                    .typed
                    .retain_normalized_node(source, input, lowered);
            }
        }
        let Shape::Function { result: output, .. } = &mut pointer.shape else {
            unreachable!()
        };
        *output = lowered.into();
        if let Some(source) = pointer.output {
            self.checker
                .typed
                .retain_normalized_node(source, input, lowered);
        }
        Ok(())
    }

    fn has_parameter_equations(
        &self,
        source: Site,
        generics: Children,
        where_clause: Children,
        (trait_def, member): (DefId, DefId),
    ) -> bool {
        let member_name = self.checker.graph.def(member).name;
        let has_equation = |site, bounds| {
            self.checker.children(site, bounds).any(|bound| {
                let Syntax::Bound(false, None, name, _) = self.checker.syntax(bound) else {
                    return false;
                };
                let name = bound.child(name);
                self.checker.resolved_type(name) == Some(trait_def)
                    && path_argument_sites(self.checker, name, false)
                        .ok()
                        .flatten()
                        .is_some_and(|mut arguments| {
                            arguments.any(|argument| {
                                let Syntax::Constraint(name, Some(_), _) =
                                    self.checker.syntax(argument)
                                else {
                                    return false;
                                };
                                let mut name = argument.child(name);
                                if let Syntax::Path(false, parts) = self.checker.syntax(name) {
                                    let Some(first) = self.checker.children(name, parts).next()
                                    else {
                                        return false;
                                    };
                                    name = first;
                                }
                                self.checker.graph.modules.file(name.file).name(name.node)
                                    == member_name
                            })
                        })
            })
        };
        let declared = self
            .checker
            .children(source, generics)
            .filter_map(|generic| self.checker.graph.unwrapped(generic))
            .filter_map(|generic| {
                let Syntax::Generic(index) = self.checker.syntax(generic) else {
                    return None;
                };
                let file = self.checker.graph.modules.file(generic.file);
                let declaration = &file.arena.items.generics[index as usize];
                (matches!(declaration.kind, GenericKind::Type)
                    && has_equation(generic, declaration.bounds))
                .then(|| self.checker.bindings[&generic])
            });
        let written = self
            .checker
            .children(source, where_clause)
            .filter_map(|site| {
                let Syntax::Where(None, subject, bounds) = self.checker.syntax(site) else {
                    return None;
                };
                self.checker
                    .resolved_type(site.child(subject))
                    .filter(|&def| self.checker.graph.def(def).kind == crate::names::Kind::Generic)
                    .filter(|_| has_equation(site, bounds))
            });
        let mut subjects = declared.chain(written);
        subjects
            .next()
            .is_some_and(|first| subjects.any(|other| other != first))
    }

    fn captured_subject_equations(
        &self,
        (member, subject): (DefId, TypeId),
        binders: u32,
    ) -> Option<Vec<(TypeId, TypeId)>> {
        let mut assumptions = Assumptions::default();
        let types = &self.checker.typed.types;
        let candidates = || {
            self.predicates.iter().filter_map(|&(_, predicate)| {
                let Predicate::ProjectionEq(left, right) = predicate else {
                    return None;
                };
                let Shape::Projection(found, actual, lifetimes, List::EMPTY) = types.get(left)
                else {
                    return None;
                };
                let regions = types.region_lists.get(lifetimes);
                if found != member
                    || regions.len() != binders as usize
                    || !regions::substitute::is_identity(regions)
                    || !matches!(types.get(actual), Shape::Parameter(..))
                {
                    return None;
                }
                Some((left, right, actual))
            })
        };
        let (projection, _, _) = candidates().find(|&(_, _, actual)| actual == subject)?;
        for (left, right, _) in candidates() {
            assumptions.record_equation(left, right);
        }
        let result = assumptions.equation_result(types, projection)?;
        if !matches!(types.get(result), Shape::Reference(_, Region::Bound { depth: 0, .. }, referent)
            if !types.has_regions(referent) && !types.has_parameters(referent))
        {
            return None;
        }
        let mut pairs: Vec<_> = candidates()
            .filter_map(|(left, right, _)| {
                (right == result && assumptions.equation_result(types, left) == Some(result))
                    .then_some((left, right))
            })
            .collect();
        pairs.sort_unstable_by_key(|&(left, _)| left.index());
        pairs.dedup();
        (pairs.len() >= 2).then_some(pairs)
    }
}

fn outlives_targets(checker: &Checker<'_>, source: Site) -> HashSet<DefId> {
    let item = checker.item(source);
    let generic_bounds = checker
        .children(source, item.generics)
        .filter_map(|site| checker.graph.unwrapped(site))
        .filter_map(|site| {
            let Syntax::Generic(index) = checker.syntax(site) else {
                return None;
            };
            let generic =
                &checker.graph.modules.file(site.file).arena.items.generics[index as usize];
            if !matches!(generic.kind, GenericKind::Lifetime) {
                return None;
            }
            Some((site, generic.bounds, *checker.bindings.get(&site)?))
        });
    let where_bounds = checker
        .children(source, item.where_clause)
        .filter_map(|site| {
            let Syntax::Where(None, subject, bounds) = checker.syntax(site) else {
                return None;
            };
            let subject = site.child(subject);
            if !is_lifetime(checker, subject) {
                return None;
            }
            Some((site, bounds, *checker.references.get(&subject)?))
        });
    generic_bounds
        .chain(where_bounds)
        .flat_map(|(site, bounds, subject)| {
            checker.children(site, bounds).filter_map(move |bound| {
                let Syntax::Bound(false, None, name, _) = checker.syntax(bound) else {
                    return None;
                };
                checker
                    .references
                    .get(&bound.child(name))
                    .copied()
                    .filter(|&target| target != subject)
            })
        })
        .collect()
}

impl Checker<'_> {
    fn prove_concrete_capture(
        &mut self,
        site: Site,
        projection: TypeId,
        member: DefId,
        goal: Application,
        captured: Region,
        slots: &mut u32,
    ) -> Result<Option<TypeId>> {
        let projections = &mut self.typed.traits.results_mut()?.projections;
        let mut work = projections.scratch.take().unwrap_or_default();
        let cached = projections.executable_normalized.get(&projection).copied();
        let checkpoint = self.typed.types.checkpoint();
        let revision = self.type_publication_revision();
        let result =
            work.open_concrete_capture(self, site, goal, (member, captured, *slots), cached);
        if result.as_ref().is_ok_and(Option::is_none)
            && revision == self.type_publication_revision()
        {
            if checkpoint.has_new_shapes(&self.typed.types) {
                work.regions.forget_type_summaries();
                work.solver.start_body();
            }
            self.typed.types.rewind(checkpoint);
        }
        let projections = &mut self.typed.traits.results_mut()?.projections;
        let published = if let Ok(Some(result)) = result {
            *slots = work.regions.declaration_witness_base().get() - 1;
            projections.executable_normalized.insert(projection, result);
            true
        } else {
            false
        };
        projections.scratch = Some(work);
        if published {
            self.typed.types.publication_revision += 1;
        }
        result
    }

    fn record_captured_subject_equations(
        &mut self,
        owner: DefId,
        binders: u32,
        mut equations: Vec<(TypeId, TypeId)>,
    ) -> FactResult<()> {
        let previous = self.caller_signature_equations(owner);
        equations.retain(|&(left, right)| {
            previous
                .binary_search_by_key(&(left.index(), right.index()), |&(left, right)| {
                    (left.index(), right.index())
                })
                .is_err()
        });
        if equations.is_empty() {
            return Ok(());
        }
        let mut proof = regions::Proof::default();
        proof.start_default_scope(0);
        let mut substitute = regions::substitute::Substituter::default();
        for _ in 0..2 {
            let arguments: Vec<_> = (0..binders)
                .map(|_| proof.open_projection_binder())
                .collect();
            let env = regions::substitute::Substitution {
                arguments: &arguments,
                captures: &[],
                remove_binder: false,
            };
            substitute.reset();
            for &(projection, result) in &equations {
                substitute.apply(&mut self.typed.types, projection, 0, &env);
                substitute.apply(&mut self.typed.types, result, 0, &env);
            }
        }
        self.record_caller_signature_equations(owner, equations, true)?;
        Ok(())
    }
}

impl ProofWork {
    fn open_concrete_capture(
        &mut self,
        checker: &mut Checker<'_>,
        site: Site,
        goal: Application,
        (member, captured, slots): (DefId, Region, u32),
        cached: Option<TypeId>,
    ) -> Result<Option<TypeId>> {
        self.regions.start_declaration_scope(1, slots);
        // A capture belongs to the enclosing binder's universe. The impl
        // witness can name that lifetime through its local declaration alias.
        let ambient = Region::Bound { depth: 0, index: 0 };
        let input = self
            .regions
            .alias_declaration_region(&checker.typed, site, ambient);
        if let Some(result) = cached {
            let Shape::Reference(mutable, region, referent) = checker.typed.types.get(result)
            else {
                return Ok(None);
            };
            if region != captured || checker.typed.types.has_regions(referent) {
                return Ok(None);
            }
            // A prior occurrence proved the selected result's dependency on
            // this captured input. Reuse the shape with this binder's witness.
            let witness = self
                .regions
                .alias_declaration_region(&checker.typed, site, input);
            checker
                .typed
                .types
                .intern(Shape::Reference(mutable, witness, referent));
            return Ok(Some(result));
        }
        let lifetimes = checker.typed.types.region_lists.intern(&[input]);
        let selected = self.solver.check_declaration_application(
            (checker, site, &mut self.terms),
            &self.assumptions,
            Application { lifetimes, ..goal },
            &mut self.regions,
            true,
        )?;
        let Some(Evidence::Implemented {
            implementation,
            arguments,
            lifetimes,
        }) = selected
        else {
            return Ok(None);
        };
        let witnessed = checker.selected_associated_result(
            site,
            member,
            implementation.owner,
            arguments,
            lifetimes,
        )?;
        let Shape::Reference(mutable, witness, referent) = checker.typed.types.get(witnessed)
        else {
            return Ok(None);
        };
        if checker.typed.types.has_regions(referent)
            || !self
                .solver
                .equalities
                .iter()
                .any(|&(left, right)| left == input && right == witness)
            || self.regions.check(checker.graph, site).is_err()
        {
            return Ok(None);
        }
        Ok(Some(
            checker
                .typed
                .types
                .intern(Shape::Reference(mutable, captured, referent)),
        ))
    }
}
