use super::super::super::declarations::traits::{Application, Goal, Implementation};
use super::{
    Argument, Body, ConstArgument, DefId, HashMap, List, Missing, Region, Result, Shape, Site,
    Term, TypeId, declarations, substitute,
};

#[derive(Default)]
pub(in crate::names::types::body) struct BoundEquationTemplates {
    key: Option<(DefId, List)>,
    roots: Vec<TypeId>,
}

#[derive(Default)]
pub(in crate::names::types::body) struct FoldedCalls {
    items: HashMap<Site, FoldedCall>,
    witnesses: HashMap<(Site, Application), (List, List)>,
    arguments: Vec<Argument>,
    openings: Vec<Region>,
    mapped: Vec<Region>,
}

struct FoldedCall {
    partial: Term,
    template: TypeId,
    early: List,
    late: u32,
    selected: Option<Box<FoldedItemRegions>>,
}

struct FoldedItemRegions {
    arguments: Vec<Option<super::super::regions::SelectedArgument>>,
    static_argument: bool,
}

impl Body<'_, '_> {
    pub(in crate::names::types::body) fn specialize_deferred_folded_item(
        &mut self,
        site: Site,
        (def, item, signature, lifetimes): (DefId, Term, Term, List),
        arguments: &[Argument],
    ) -> Result<Option<Term>> {
        let Some((template, early, late)) = self
            .scratch
            .folded_calls
            .as_ref()
            .and_then(|calls| calls.items.get(&site))
            .filter(|call| call.partial == item)
            .map(|call| (call.template, call.early, call.late))
        else {
            return Ok(None);
        };
        let types = &self.checker.typed.types;
        let signature = if types.has_parameters(template) {
            let openings = types.region_lists.get(early).to_vec();
            self.apply_folded_item_signature(site, def, (template, late), &openings, arguments)?
        } else {
            signature
        };
        Ok(Some(
            self.scratch
                .terms
                .item(def, signature, lifetimes, arguments),
        ))
    }

    pub(in crate::names::types::body) fn apply_folded_item_signature(
        &mut self,
        site: Site,
        owner: DefId,
        (signature, late): (TypeId, u32),
        lifetimes: &[Region],
        arguments: &[Argument],
    ) -> Result<Term> {
        let generics = &self.checker.generics;
        declarations::generics::substitute::Substitute::new(
            &mut self.checker.typed.types,
            &mut self.scratch.terms,
            self.checker.graph,
            site,
            |parameter| generics.argument(owner, arguments, parameter),
        )
        .specialize_early_signature(
            signature,
            lifetimes,
            (late, true),
            &mut self.scratch.call_substitution,
        )
    }

    pub(in crate::names::types::body) fn defer_folded_item(
        &mut self,
        site: Site,
        (partial, template, early, late): (Term, TypeId, List, u32),
        selected: Vec<Option<super::super::regions::SelectedArgument>>,
        static_argument: bool,
    ) {
        let selected = (static_argument || selected.iter().any(Option::is_some)).then(|| {
            Box::new(FoldedItemRegions {
                arguments: selected,
                static_argument,
            })
        });
        self.scratch
            .folded_calls
            .get_or_insert_with(Box::default)
            .items
            .insert(
                site,
                FoldedCall {
                    partial,
                    template,
                    early,
                    late,
                    selected,
                },
            );
    }

    pub(in crate::names::types::body) fn has_deferred_folded_item(&self, site: Site) -> bool {
        self.scratch
            .folded_calls
            .as_ref()
            .is_some_and(|calls| calls.items.contains_key(&site))
    }

    pub(in crate::names::types::body) fn open_deferred_folded_item(
        &mut self,
        site: Site,
        source: Site,
        item: Term,
        shape: Option<Shape<Term>>,
    ) -> Result<Option<Term>> {
        let Some(call) = self
            .scratch
            .folded_calls
            .as_ref()
            .and_then(|calls| calls.items.get(&source))
            .filter(|call| call.late != 0)
        else {
            return Ok(None);
        };
        let Some(Shape::Item(owner, _, arguments, _)) = shape else {
            return Ok(None);
        };
        let (template, early, late) = (call.template, call.early, call.late);
        self.open_call_binders(site, late);
        let types = &self.checker.typed.types;
        let arguments = self
            .scratch
            .terms
            .item_arguments(types, item, arguments)
            .to_vec();
        let openings: Vec<_> = types
            .region_lists
            .get(early)
            .iter()
            .map(|&region| match region {
                Region::Bound { depth: 0, index } => self.scratch.call_binders[index as usize],
                Region::Bound { depth, index } => Region::Bound {
                    depth: depth - 1,
                    index,
                },
                region => region,
            })
            .collect();
        let generics = &self.checker.generics;
        let signature = declarations::generics::substitute::Substitute::new(
            &mut self.checker.typed.types,
            &mut self.scratch.terms,
            self.checker.graph,
            site,
            |parameter| generics.argument(owner, &arguments, parameter),
        )
        .open_call(
            template,
            &openings,
            (false, true),
            &mut self.scratch.call_substitution,
        )?;
        Ok(Some(signature))
    }

    pub(in crate::names::types::body) fn retain_folded_parent(
        &mut self,
        site: Site,
        goal: &Goal,
        implementation: Implementation,
        lifetimes: List,
    ) -> Result<()> {
        if lifetimes == List::EMPTY || !self.has_deferred_folded_item(site) {
            return Ok(());
        }
        let Some(application) = goal
            .resolve(&mut self.checker.typed.types, &mut self.scratch.terms)
            .map_err(|failure| self.checker.error(site, failure.message()))?
        else {
            return Ok(());
        };
        self.scratch
            .folded_calls
            .as_mut()
            .ok_or(Missing("folded calls"))?
            .witnesses
            .entry((site, application))
            .or_insert((implementation.application.lifetimes, lifetimes));
        Ok(())
    }

    pub(in crate::names::types::body) fn complete_folded_item(
        &mut self,
        site: Site,
        item: Term,
    ) -> Result<()> {
        let Some(call) = self
            .scratch
            .folded_calls
            .as_mut()
            .and_then(|calls| calls.items.remove(&site))
        else {
            return Ok(());
        };
        let (item, Some(Shape::Item(owner, _, arguments, _))) = self.shape(item) else {
            unreachable!()
        };
        let calls = self
            .scratch
            .folded_calls
            .as_mut()
            .ok_or(Missing("folded calls"))?;
        let mut actuals = std::mem::take(&mut calls.arguments);
        actuals.clear();
        actuals.extend_from_slice(self.scratch.terms.item_arguments(
            &self.checker.typed.types,
            item,
            arguments,
        ));
        for actual in &mut actuals {
            *actual = match *actual {
                Argument::Type(term) => self.finish_term(term)?.into(),
                Argument::Const(value) => Argument::Const(self.scratch.terms.const_root(value)),
            };
        }
        let mut openings = std::mem::take(
            &mut self
                .scratch
                .folded_calls
                .as_mut()
                .ok_or(Missing("folded calls"))?
                .openings,
        );
        openings.clear();
        openings.extend_from_slice(self.checker.typed.types.region_lists.get(call.early));
        let env = substitute::Substitution {
            arguments: &openings,
            captures: &[],
            remove_binder: false,
        };
        self.retain_bound_equation_arguments(site, owner, &env, &actuals, true)?;
        let partial = self.finish_term(call.partial)?;
        if let Some(selected) = call.selected {
            self.retain_item_region_markers(partial, selected.arguments, selected.static_argument);
        }
        let calls = self
            .scratch
            .folded_calls
            .as_mut()
            .ok_or(Missing("folded calls"))?;
        if calls.items.is_empty() {
            self.scratch.folded_calls = None;
        } else {
            calls.arguments = actuals;
            calls.openings = openings;
        }
        Ok(())
    }

    pub(in crate::names::types::body) fn retain_bound_equation_arguments(
        &mut self,
        site: Site,
        owner: DefId,
        env: &substitute::Substitution<'_>,
        arguments: &[Argument],
        completed: bool,
    ) -> Result<()> {
        let count = self.checker.bound_signature_equations(owner).len();
        if count == 0
            || arguments.iter().any(|argument| match *argument {
                Argument::Type(ty) => ty.concrete().is_none(),
                Argument::Const(value) => matches!(value, ConstArgument::Infer(_)),
            })
        {
            return Ok(());
        }
        let types = &mut self.checker.typed.types;
        let reusable = count <= 256
            && arguments.iter().all(|argument| match *argument {
                Argument::Type(ty) => !types.has_regions(ty.concrete().unwrap()),
                Argument::Const(_) => true,
            });
        let key = reusable.then(|| (owner, types.arguments.intern(arguments)));
        let mut cache = key.map(|_| {
            self.scratch
                .bound_equation_templates
                .take()
                .unwrap_or_default()
        });
        let reuse = cache.as_ref().is_some_and(|cache| cache.key == key);
        if let Some(cache) = &mut cache
            && !reuse
        {
            cache.roots.clear();
            cache.roots.reserve(count);
        }
        self.scratch.substitutions.reset();
        for index in 0..count {
            let (projection, result) = self.checker.bound_signature_equations(owner)[index];
            let generics = &self.checker.generics;
            let types = &mut self.checker.typed.types;
            let argument = |parameter| generics.argument(owner, arguments, parameter);
            let bound = if reuse {
                cache.as_ref().ok_or(Missing("cached result"))?.roots[index]
            } else {
                let bound = declarations::generics::substitute::Substitute::new(
                    types,
                    &mut self.scratch.terms,
                    self.checker.graph,
                    site,
                    argument,
                )
                .apply_reusing(projection, &mut self.scratch.call_substitution)?
                .resolved_type()?;
                if let Some(cache) = &mut cache {
                    cache.roots.push(bound);
                }
                bound
            };
            // Only templates without caller captures can be reopened by
            // rewriting a pre-substituted graph.
            let opened = if reusable {
                self.scratch.substitutions.apply(types, bound, 0, env)
            } else {
                declarations::generics::substitute::Substitute::new(
                    types,
                    &mut self.scratch.terms,
                    self.checker.graph,
                    site,
                    argument,
                )
                .with_region_arguments(env.arguments)
                .apply_reusing(projection, &mut self.scratch.call_substitution)?
                .resolved_type()?
            };
            if completed {
                self.retain_folded_result_witness(
                    site,
                    (projection, opened, result),
                    owner,
                    env,
                    arguments,
                )?;
            }
        }
        if let Some(mut cache) = cache {
            cache.key = key;
            self.scratch.bound_equation_templates = Some(cache);
        }
        Ok(())
    }

    fn retain_folded_result_witness(
        &mut self,
        site: Site,
        (projection, opened, result): (TypeId, TypeId, TypeId),
        owner: DefId,
        env: &substitute::Substitution<'_>,
        arguments: &[Argument],
    ) -> Result<()> {
        let parent = self.checker.folded_equation_parent(opened);
        let calls = self
            .scratch
            .folded_calls
            .as_mut()
            .ok_or(Missing("folded calls"))?;
        let Some(&(header, witnesses)) = calls.witnesses.get(&(site, parent)) else {
            return Ok(());
        };
        let declared = self.checker.folded_equation_parent(projection);
        let types = &mut self.checker.typed.types;
        calls.mapped.clear();
        calls.mapped.extend_from_slice(env.arguments);
        let witnesses = types.region_lists.get(witnesses);
        for (&declared, &selected) in types
            .region_lists
            .get(declared.lifetimes)
            .iter()
            .zip(types.region_lists.get(header))
        {
            if let Region::Bound { depth: 0, index } = declared {
                calls.mapped[index as usize] = match selected {
                    Region::Bound { depth: 0, index } => witnesses[index as usize],
                    region => region,
                };
            }
        }
        // The equation's right side uses the parent's trait slots while
        // the value signature keeps the caller's original requirements.
        let generics = &self.checker.generics;
        declarations::generics::substitute::Substitute::new(
            types,
            &mut self.scratch.terms,
            self.checker.graph,
            site,
            |parameter| generics.argument(owner, arguments, parameter),
        )
        .with_region_arguments(&calls.mapped)
        .apply_reusing(result, &mut self.scratch.call_substitution)?;
        Ok(())
    }
}
