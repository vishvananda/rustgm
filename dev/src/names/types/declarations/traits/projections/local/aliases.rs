use super::{
    Application, Argument, Assumptions, CaptureScope, Checker, Class, DefId, Goal, HeaderKey,
    HeaderMatch, HeaderScope, Implementation, LocalProjections, Missing, Predicate,
    ProjectionHeader, ProjectionScope, Region, RegionOrigin, RegionUnit, Relation, Result,
    Selected, Shape, Site, Term, Terms, TypeId, Types, quantify_lifetimes, regions, replace_region,
};
use crate::names::types::FactResult;
use crate::names::types::regions::substitute::{Substituter, Substitution};
use crate::source::output_index;

mod input_rebasing;
mod named;

#[derive(Clone, Copy, Default)]
pub(super) enum AliasSelection {
    #[default]
    Ordinary,
    Reborrow,
    Quantified(QuantifiedAlias),
    CallerPremise(ResolvedAlias),
    Captured(ResolvedAlias),
}

#[derive(Clone, Copy)]
pub(super) struct ResolvedAlias {
    pub(super) original: TypeId,
    pub(super) result: TypeId,
}

#[derive(Default)]
pub(super) struct QuantifiedAliases {
    results: regions::types::Walk,
    captures: Vec<(Region, Region)>,
    pub(super) lifetimes: Vec<Region>,
    pub(super) substitute: Substituter,
    pub(super) captured: Option<Box<super::captured_alias::AliasApplications>>,
    callable_positions: Vec<(TypeId, u32, TypeId)>,
}

#[derive(Clone, Copy)]
pub(super) struct QuantifiedAlias {
    pub(super) application: Application,
    template: TypeId,
}

impl LocalProjections {
    pub(super) fn preview_open_alias(
        checker: &Checker<'_>,
        implementation: Implementation,
        member: DefId,
    ) -> bool {
        let types = &checker.typed.types;
        let subject = implementation.application.subject;
        let Shape::Parameter(parameter, _) = types.get(subject) else {
            // The application of an alias with a completely open Self does
            // not pick a receiver from the set of visible impl headers.
            return false;
        };
        let results = checker.typed.traits.results.as_ref().unwrap();
        let Some(result) = results
            .find_definition(implementation.owner, member)
            .and_then(|def| checker.typed.definitions[def.index()])
        else {
            return false;
        };
        // Closed shapes and independent arguments are usable before Self
        // is known. The identity case retains its own result term.
        result == subject
            || !types.has_parameters(result)
            || !types.generic_inputs(result).contains(&parameter)
    }

    pub(super) fn separate_alias_input(
        terms: &mut Terms,
        scope: ProjectionScope,
        goal: &Goal,
        selected: &mut Selected,
        result: Term,
    ) -> Term {
        if matches!(scope, ProjectionScope::Alias)
            && let Selected::Implemented(selected) = selected
            && let input = terms.root(goal.subject)
            && input == terms.root(result)
            && terms.variable_class(input).is_some()
        {
            // A blanket header can expose Self as the member's shape. Keep
            // the result equation pending while Self is still just a hole.
            selected.separate_alias_input = true;
            return terms.variable(Class::Any);
        }
        result
    }

    pub(super) fn check_alias_input(
        checker: &mut Checker<'_>,
        terms: &mut Terms,
        (site, nesting): (Site, u32),
        (subject, output): (TypeId, Term),
        equalities: &mut Vec<(Region, Region)>,
    ) -> Result<()> {
        use regions::substitute::{Substituter, shift};

        let types = &mut checker.typed.types;
        // The independently inferred Self was typed in the enclosing body.
        // Lift only free lifetimes into the projected callable position.
        let subject = if nesting == 0 {
            subject
        } else {
            Substituter::default().rewrite(types, subject, 0, &|region, inner| match region {
                Region::Bound { depth, .. } if depth >= inner => shift(region, nesting),
                _ => region,
            })
        };
        terms
            .relate(types, subject.into(), output, Relation::Equal, true)
            .map_err(|failure| checker.error(site, failure.message()))?;
        equalities.extend(terms.region_pairs.iter().copied());
        Ok(())
    }

    pub(super) fn refine_alias_input(
        checker: &mut Checker<'_>,
        terms: &mut Terms,
        (site, nesting): (Site, u32),
        (subject, output): (Term, Term),
    ) -> Result<()> {
        use super::super::super::generics::rebase_callable_types;
        use super::super::super::proof::has_previewable_result;

        let types = &mut checker.typed.types;
        let input = terms.find_root(subject);
        if input.concrete().is_some() || !has_previewable_result(types, terms, input) {
            return Ok(());
        }
        let Some(output) = terms
            .finish_known(types, output)
            .map_err(|failure| checker.error(site, failure.message()))?
        else {
            return Ok(());
        };
        let types = &mut checker.typed.types;
        // An ordinary operand can constrain the shape before it fixes its
        // elements, such as an array of open integers. Refine that existing
        // constraint before numeric fallback. Report region edges after
        // completing the parent and comparing its scoped result.
        if let Some([output]) =
            rebase_callable_types(types, &mut Substituter::default(), [output], nesting)
        {
            terms
                .relate(types, input, output.into(), Relation::Equal, true)
                .map_err(|failure| checker.error(site, failure.message()))?;
        }
        Ok(())
    }

    pub(super) fn retain_alias_result_opening(
        &mut self,
        checker: &mut Checker<'_>,
        terms: &mut Terms,
        source: Site,
        unit: &mut RegionUnit,
        (kind, selection): (ProjectionScope, AliasSelection),
        (template, original): (TypeId, Option<TypeId>),
        implementation: Implementation,
        applied: &HeaderMatch,
    ) -> Result<()> {
        // Form the result in an independent scope. The actual alias keeps
        // using the matched arguments and lifetimes.
        match selection {
            AliasSelection::Quantified(scope) => self.retain_quantified_alias(
                checker,
                terms,
                source,
                unit,
                implementation,
                &applied.arguments,
                scope,
            ),
            AliasSelection::Ordinary if matches!(kind, ProjectionScope::AppliedCallableAlias) => {
                self.retain_applied_callable_alias_result(
                    checker,
                    source,
                    unit,
                    template,
                    original,
                    &applied.lifetimes,
                )?;
                Ok(())
            }
            _ => Ok(()),
        }
    }

    fn retain_applied_callable_alias_result(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        unit: &mut RegionUnit,
        template: TypeId,
        original: Option<TypeId>,
        applied: &[Region],
    ) -> FactResult<()> {
        let types = &checker.typed.types;
        if !applied
            .iter()
            .any(|region| matches!(region, Region::Pending(_)))
            || !types.has_regions(template)
            || types.has_parameters(template)
            || types.contains_projection(template)
        {
            return Ok(());
        }
        let work = self.quantified_aliases.get_or_insert_with(Box::default);
        if !work
            .results
            .summary(&checker.typed, template)
            .free
            .iter()
            .any(|&region| {
                matches!(region, Region::Bound { depth: 0, index }
                if matches!(applied.get(index as usize), Some(Region::Pending(_))))
            })
        {
            return Ok(());
        }
        let universals = output_index(applied.len())?;
        if let Some(original) = original {
            work.callable_positions
                .push((original, universals, template));
        }
        quantify_lifetimes(checker, source, unit, universals, &mut work.lifetimes);
        self.proof
            .rebase_projection_subject(&mut checker.typed.types, template, &work.lifetimes);
        Ok(())
    }

    pub(in crate::names::types::declarations) fn finish_applied_callable_alias(
        &mut self,
        checker: &mut Checker<'_>,
        unit: &mut RegionUnit,
        source: Site,
        original: TypeId,
        result: Option<TypeId>,
    ) {
        if let Some(result) = result {
            checker
                .typed
                .retain_normalized_node(source, original, result);
        }
        let Some(work) = &mut self.quantified_aliases else {
            return;
        };
        if result.is_some() && !work.callable_positions.is_empty() {
            let Shape::Function {
                parameters, result, ..
            } = checker.typed.types.get(original)
            else {
                unreachable!()
            };
            work.callable_positions
                .sort_unstable_by_key(|entry| entry.0.index());
            let arity = checker.typed.types.lists.get(parameters).len();
            // Input and output formation each retain their own proof scope.
            // The actual function type still uses the annotation's slots.
            for position in 0..=arity {
                let ty = checker
                    .typed
                    .types
                    .lists
                    .get(parameters)
                    .get(position)
                    .copied()
                    .unwrap_or(result);
                if let Ok(index) = work
                    .callable_positions
                    .binary_search_by_key(&ty.index(), |entry| entry.0.index())
                {
                    let (_, universals, template) = work.callable_positions[index];
                    quantify_lifetimes(checker, source, unit, universals, &mut work.lifetimes);
                    self.proof.rebase_projection_subject(
                        &mut checker.typed.types,
                        template,
                        &work.lifetimes,
                    );
                }
            }
        }
        work.callable_positions.clear();
    }

    pub(super) fn select_local_header(
        &mut self,
        checker: &mut Checker<'_>,
        terms: &mut Terms,
        (source, member, goal): (Site, DefId, &Goal),
        request: ProjectionHeader,
        (scope, cache_key): (&mut HeaderScope<'_>, Option<HeaderKey>),
        mut aliases: Option<&mut regions::BodyAliases<'_>>,
        assumptions: Option<&Assumptions>,
        escapes_binder: &mut bool,
    ) -> Result<
        Option<(
            Implementation,
            HeaderMatch,
            Vec<(Region, Region)>,
            AliasSelection,
        )>,
    > {
        let scoped_alias = checker.inspect_traits
            && matches!(
                scope.kind,
                ProjectionScope::Alias | ProjectionScope::AppliedCallableAlias
            );
        let mut captured = None;
        let opening = if scoped_alias && request.nesting != 0 {
            scope
                .unit
                .as_deref_mut()
                .zip(aliases.as_deref_mut())
                .map(|(unit, aliases)| CaptureScope {
                    member,
                    unit,
                    aliases,
                    resolved: &mut captured,
                })
        } else {
            None
        };
        let open_alias_member = (matches!(scope.kind, ProjectionScope::Alias)
            && terms.variable_class(terms.find_root(goal.subject)) == Some(Class::Any))
        .then_some(member);
        let Some((implementation, mut applied, mut equalities)) = self.match_projection_header(
            checker,
            terms,
            (source, goal),
            request,
            (cache_key, opening, assumptions, open_alias_member),
            escapes_binder,
        )?
        else {
            return Ok(None);
        };
        let selection = if scoped_alias && let Some(unit) = scope.unit.as_deref_mut() {
            if let Some(receiver) = captured {
                AliasSelection::Captured(self.retain_captured_alias(
                    checker,
                    terms,
                    (source, request.nesting, member),
                    goal,
                    receiver,
                    &applied,
                    unit,
                    aliases.ok_or(Missing("alias table"))?,
                )?)
            } else {
                self.open_alias_result(
                    checker,
                    terms,
                    (source, request.nesting, member),
                    goal,
                    implementation,
                    &mut applied,
                    unit,
                    aliases,
                    assumptions,
                    &mut equalities,
                )?
            }
        } else {
            AliasSelection::Ordinary
        };
        Ok(Some((implementation, applied, equalities, selection)))
    }

    fn open_alias_result(
        &mut self,
        checker: &mut Checker<'_>,
        terms: &mut Terms,
        (source, nesting, member): (Site, u32, DefId),
        goal: &Goal,
        implementation: Implementation,
        applied: &mut HeaderMatch,
        unit: &mut RegionUnit,
        aliases: Option<&mut regions::BodyAliases<'_>>,
        assumptions: Option<&Assumptions>,
        equalities: &mut Vec<(Region, Region)>,
    ) -> Result<AliasSelection> {
        if nesting == 0 {
            let Some(aliases) = aliases else {
                return Ok(AliasSelection::Ordinary);
            };
            if let Some(assumptions) = assumptions
                && let Some(alias) = self.open_named_alias(
                    checker,
                    terms,
                    (source, member),
                    goal,
                    implementation,
                    applied,
                    unit,
                    aliases,
                    assumptions,
                    equalities,
                )?
            {
                return Ok(AliasSelection::CallerPremise(alias));
            }
            let reborrow = self.open_alias_reborrow(
                checker,
                (source, member),
                goal,
                implementation,
                applied,
                unit,
                aliases,
                equalities,
            )?;
            return Ok(if reborrow {
                AliasSelection::Reborrow
            } else {
                AliasSelection::Ordinary
            });
        }
        let scope = self.quantified_alias(
            checker,
            terms,
            (source, nesting, member),
            goal,
            implementation.owner,
            applied,
        )?;
        if let Some(scope) = scope {
            // The matched header has its own opening before the written
            // application is retained under the alias binder.
            self.retain_quantified_alias(
                checker,
                terms,
                source,
                unit,
                implementation,
                &applied.arguments,
                scope,
            )?;
        }
        Ok(scope.map_or(AliasSelection::Ordinary, AliasSelection::Quantified))
    }

    fn open_alias_reborrow(
        &mut self,
        checker: &mut Checker<'_>,
        (source, member): (Site, DefId),
        goal: &Goal,
        implementation: Implementation,
        applied: &HeaderMatch,
        unit: &mut RegionUnit,
        aliases: &mut regions::BodyAliases<'_>,
        equalities: &mut Vec<(Region, Region)>,
    ) -> Result<bool> {
        let crate_data = &checker.typed;
        let Some(template) = crate_data
            .traits
            .results()?
            .find_definition(implementation.owner, member)
            .and_then(|def| crate_data.definitions[def.index()])
        else {
            return Ok(false);
        };
        let types = &crate_data.types;
        let Shape::Reference(true, Region::Bound { depth: 0, index }, referent) =
            types.get(template)
        else {
            return Ok(false);
        };
        let index = index as usize;
        let Some(&matched) = applied.lifetimes.get(index) else {
            return Ok(false);
        };
        if types.has_parameters(template)
            || types.contains_projection(template)
            || types.has_regions(referent)
            || !matches!(matched,
                Region::Pending(id) if id >= aliases.annotation_start && id < unit.next)
        {
            return Ok(false);
        }
        let witness = unit.next;
        self.proof
            .publish_witnesses(source, unit, &mut checker.typed.regions);
        aliases.open(unit, &mut checker.typed, source);
        self.retain_alias_header_matches(checker, goal, implementation, applied);
        let mut opened = matched;
        self.proof.open_projection_slots(
            checker,
            source,
            &applied.lifetimes,
            witness,
            unit,
            |slot, region| {
                if slot == index {
                    opened = region;
                }
            },
        )?;
        equalities.append(&mut self.proof.equalities);
        let types = &mut checker.typed.types;
        types.intern(Shape::Reference(true, opened, referent));
        types.intern(Shape::Reference(true, matched, referent));
        Ok(true)
    }

    pub(super) fn retain_alias_header_matches(
        &mut self,
        checker: &Checker<'_>,
        goal: &Goal,
        implementation: Implementation,
        applied: &HeaderMatch,
    ) {
        let lists = &checker.typed.types.region_lists;
        self.proof.equalities.extend(
            lists
                .get(implementation.application.lifetimes)
                .iter()
                .zip(lists.get(goal.lifetimes))
                .filter_map(|(&formal, &actual)| {
                    (replace_region(formal, &applied.lifetimes) == actual)
                        .then_some((actual, actual))
                }),
        );
    }

    fn quantified_alias(
        &mut self,
        checker: &mut Checker<'_>,
        terms: &mut Terms,
        (source, nesting, member): (Site, u32, DefId),
        goal: &Goal,
        owner: DefId,
        applied: &HeaderMatch,
    ) -> Result<Option<QuantifiedAlias>> {
        let ambient = |region| matches!(region, Region::Bound { depth, .. } if depth < nesting);
        let typed = &checker.typed;
        let lifetimes = typed.types.region_lists.get(goal.lifetimes);
        let Some(template) = typed
            .traits
            .results()?
            .find_definition(owner, member)
            .and_then(|def| typed.definitions[def.index()])
        else {
            return Ok(None);
        };
        if !typed.types.has_regions(template)
            || typed.types.has_parameters(template)
            || typed.types.contains_projection(template)
            || !lifetimes.iter().copied().any(ambient)
        {
            return Ok(None);
        }
        let work = self.quantified_aliases.get_or_insert_with(Box::default);
        if !work
            .results
            .summary(typed, template)
            .free
            .iter()
            .any(|&region| {
                matches!(region, Region::Bound { depth: 0, index }
                if applied.lifetimes.get(index as usize).copied().is_some_and(ambient))
            })
        {
            return Ok(None);
        }
        work.captures.clear();
        work.captures.extend(
            lifetimes
                .iter()
                .copied()
                .filter(|&region| ambient(region))
                .map(|region| (region, region)),
        );
        work.captures
            .sort_unstable_by_key(|&(region, _)| binder_position(region).unwrap());
        work.captures.dedup();
        let application = goal
            .resolve(&mut checker.typed.types, terms)
            .map_err(|failure| checker.error(source, failure.message()))?;
        Ok(application.map(|application| QuantifiedAlias {
            application,
            template,
        }))
    }

    pub(super) fn retain_quantified_alias(
        &mut self,
        checker: &mut Checker<'_>,
        terms: &mut Terms,
        source: Site,
        unit: &mut RegionUnit,
        implementation: Implementation,
        arguments: &[Argument],
        alias: QuantifiedAlias,
    ) -> Result<()> {
        let work = self
            .quantified_aliases
            .as_mut()
            .ok_or(Missing("quantified aliases"))?;
        for (_, opened) in &mut work.captures {
            *opened = unit.fresh(
                &mut checker.typed.regions,
                source,
                RegionOrigin::QuantifiedProof,
            );
        }
        work.substitute.reset();
        retain_input_shapes(
            &mut work.substitute,
            &mut checker.typed.types,
            alias.application,
            &|region, depth| {
                if let Region::Bound {
                    depth: owner,
                    index,
                } = region
                    && let Some(owner) = owner.checked_sub(depth)
                    && let Ok(slot) = work
                        .captures
                        .binary_search_by_key(&(owner, index), |&(bound, _)| {
                            binder_position(bound).unwrap()
                        })
                {
                    return work.captures[slot].1;
                }
                region
            },
        )?;
        quantify_lifetimes(
            checker,
            source,
            unit,
            implementation.universals,
            &mut work.lifetimes,
        );
        if arguments.is_empty() {
            let env = Substitution {
                arguments: &work.lifetimes,
                captures: &[],
                remove_binder: false,
            };
            let types = &mut checker.typed.types;
            work.substitute.reset();
            retain_input_shapes(
                &mut work.substitute,
                types,
                implementation.application,
                &|region, depth| env.region(region, depth),
            )?;
            work.substitute.apply(types, alias.template, 0, &env);
        } else {
            self.proof.instantiate(
                checker,
                source,
                terms,
                implementation.application,
                Some(implementation.owner),
                &work.lifetimes,
                arguments,
            )?;
            self.proof.rebase_projection_subject(
                &mut checker.typed.types,
                alias.template,
                &work.lifetimes,
            );
        }
        Ok(())
    }
}

fn retain_input_shapes(
    substitute: &mut Substituter,
    types: &mut Types,
    application: Application,
    open: &impl Fn(Region, u32) -> Region,
) -> FactResult<()> {
    // Only the input types are consumed. Keep the proof's scoped lifetime
    // slots in scratch instead of interning an unused application.
    substitute.rewrite(types, application.subject, 0, open);
    for index in 0..types.arguments.get(application.arguments).len() {
        if let Argument::Type(ty) = types.arguments.get(application.arguments)[index] {
            substitute.rewrite(
                types,
                ty.concrete().ok_or(Missing("concrete trait argument"))?,
                0,
                open,
            );
        }
    }
    Ok(())
}

fn binder_position(region: Region) -> Option<(u32, u32)> {
    match region {
        Region::Bound { depth, index } => Some((depth, index)),
        _ => None,
    }
}
