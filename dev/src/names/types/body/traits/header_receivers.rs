use super::{
    Application, Argument, Body, DefId, Goal, Missing, Region, RegionFact, RegionOrigin, Result,
    Shape, Site, Syntax, Term, TypeId, store,
};
use crate::names::types::declarations::generics::substitute::Substitute;
use crate::names::types::declarations::traits::projections::{
    ProjectionInputs, ProjectionSubstitution,
};
use crate::names::types::regions::substitute::shift;
use std::borrow::Cow;

impl Body<'_, '_> {
    pub(in crate::names::types::body) fn specialize_inherited_header_item(
        &mut self,
        site: Site,
        method: DefId,
        arguments: &[Argument],
        captures: &[Region],
    ) -> Result<Term> {
        let typed = &mut self.checker.typed;
        let Shape::Item(_, written, ..) = typed.types.get(typed.definition_type(method)?) else {
            unreachable!();
        };
        let trait_method = typed.traits.method_traits.get(&method).copied();
        let generics = &self.checker.generics;
        let mut pending = Vec::new();
        let substitution = if captures
            .iter()
            .any(|region| matches!(region, Region::Bound { .. }))
        {
            Cow::Owned(captures.iter().map(|&region| shift(region, 1)).collect())
        } else {
            Cow::Borrowed(captures)
        };
        let signature = Substitute::new(
            &mut typed.types,
            &mut self.scratch.terms,
            self.checker.graph,
            site,
            |parameter| {
                super::super::generics::function_argument(
                    generics,
                    trait_method,
                    None,
                    method,
                    arguments,
                    parameter,
                )
            },
        )
        .collect_projections(&mut pending)
        .specialize_early_signature(
            written,
            &substitution,
            (0, false),
            &mut self.scratch.call_substitution,
        )?;
        let signature = self.resolve_signature_projections(
            site,
            signature,
            pending,
            (
                false,
                ProjectionInputs::Infer,
                Some(ProjectionSubstitution::DeferredCallable),
            ),
        )?;
        let opened = self.open_associated_item(site, method, captures, false)?;
        let (_, Some(Shape::Item(_, template, _, lifetimes))) = self.shape(opened) else {
            unreachable!();
        };
        if let Some(work) = &mut self.scratch.local_projections.pending {
            work.retain_callable_headers(
                self.checker,
                &mut self.scratch.terms,
                site,
                &mut self.regions,
            )?;
        }
        let template = template.resolved_type()?;
        let resolved = self
            .scratch
            .terms
            .finish_known(&mut self.checker.typed.types, signature)
            .map_err(|failure| self.checker.error(site, failure.message()))?;
        let signature = resolved.map_or(signature, Term::from);
        Ok(self.record_specialized_associated_item(
            site,
            method,
            (signature, template),
            lifetimes,
            arguments,
        ))
    }

    pub(in crate::names::types::body) fn inherited_header_initializer(&self, site: Site) -> bool {
        let Some(headers) = self.checker.inherited_header_inputs() else {
            return false;
        };
        let Syntax::Call(callee, _) = self.checker.syntax(self.transparent(site)) else {
            return false;
        };
        let callee = self.transparent(site.child(callee));
        self.checker
            .references
            .get(&callee)
            .is_some_and(|def| headers.contains_key(def))
    }

    pub(in crate::names::types::body) fn prepare_header_result_receiver(
        &mut self,
        subject: Site,
        trait_def: DefId,
    ) -> Result<Option<(TypeId, TypeId)>> {
        let Some(function) = self.scratch.trait_work.header_receiver_signature else {
            return Ok(None);
        };
        let (ty, position) = self
            .checker
            .header_receiver_input(function.def)
            .ok_or(Missing("header receiver input"))?;
        let Some((member, goal)) = self.checker.header_trait_receiver(ty, Some(trait_def)) else {
            return Ok(None);
        };
        let Syntax::Path(_, segments) = self.checker.syntax(subject) else {
            return Ok(None);
        };
        let mut segments = self.checker.children(subject, segments);
        let (Some(_), Some(name), None) = (segments.next(), segments.next(), segments.next())
        else {
            return Ok(None);
        };
        drop(segments);
        let Shape::Parameter(parameter, _) = self.checker.typed.types.get(goal.subject) else {
            unreachable!()
        };
        let file = self.checker.graph.modules.file(name.file);
        let found = self
            .checker
            .associated_types
            .get(&subject)
            .is_some_and(|&(def, _)| def == parameter)
            || self.checker.typed.definitions[member.index()] == Some(ty)
                && self.checker.resolved_type(subject) == Some(member);
        if !found
            || !matches!(self.checker.syntax(name), Syntax::Name)
            || file.name(name.node) != self.checker.graph.def(member).name
        {
            return Ok(None);
        }
        self.scratch.trait_work.header_receiver_signature = None;
        let first = self.regions.next;
        let count = self.scratch.trait_work.universal_count;
        for index in 0..count {
            let region = self.region_var(subject, RegionOrigin::Inference);
            self.checker.typed.regions.push(RegionFact::equality(
                self.regions.root,
                subject,
                region,
                Region::Bound { depth: 0, index },
            ));
        }
        let root = self.regions.root;
        self.checker
            .retain_unique_projection_header(member, goal.definition)?;
        self.checker.retain_header_receiver_result_types(
            member,
            goal.definition,
            first,
            self.regions.next,
        )?;
        self.allocate_universal_aliases(root);
        let parameter = {
            let crate::syntax::items::ItemKind::Function { parameters, .. } =
                self.checker.item(function.source).kind
            else {
                unreachable!();
            };
            self.checker
                .children(function.source, parameters)
                .filter_map(|site| self.checker.graph.unwrapped(site))
                .nth(position as usize)
        };
        let parameter_facts = self.checker.typed.regions.len();
        self.retain_projected_signature_regions(function, count)?;
        let base = self
            .scratch
            .trait_work
            .universal_aliases
            .first()
            .and_then(|region| match *region {
                Region::Pending(id) => Some(id),
                _ => None,
            })
            .ok_or(Missing("universal aliases entry"))?;
        let applied = self.checker.open_header_receiver(ty, base)?;
        if let Some(parameter) = parameter
            && let Some(parameter_base) = self.checker.typed.regions[parameter_facts..]
                .iter()
                .find_map(|fact| match *fact {
                    RegionFact::Variable {
                        source,
                        origin: RegionOrigin::Inference,
                        region: Region::Pending(base),
                        ..
                    } if source == parameter => Some(base),
                    _ => None,
                })
        {
            self.checker.open_header_receiver(ty, parameter_base)?;
        }
        self.checker.open_header_receiver(ty, self.regions.next)?;
        self.prepare_trait_assumptions()?;
        self.retain_header_receiver_parent(subject, applied);
        let (_, parent) = self.checker.projection_goal(applied);
        self.scratch
            .local_projections
            .assumed_contracts
            .push((subject, member, parent));
        self.elaborate_local_result_contracts()?;
        for index in 0..count {
            let region = self.region_var(subject, RegionOrigin::Inference);
            self.checker.typed.regions.push(RegionFact::equality(
                root,
                subject,
                region,
                Region::Bound { depth: 0, index },
            ));
        }
        self.scratch.trait_work.dispatch_alias_source = Some(root);
        self.scratch.trait_work.header_receiver_use = Some((subject, applied));
        Ok(Some((ty, applied)))
    }

    pub(super) fn retain_header_receiver_parent(&mut self, site: Site, ty: TypeId) {
        let (_, parent) = self.checker.projection_goal(ty);
        if self.scratch.trait_work.assumptions.contains(parent) {
            let typed = &mut self.checker.typed;
            typed.regions.extend(
                typed
                    .types
                    .region_lists
                    .get(parent.lifetimes)
                    .iter()
                    .copied()
                    .map(|region| RegionFact::equality(self.regions.root, site, region, region)),
            );
        }
    }

    pub(in crate::names::types::body) fn retain_header_receiver_qualification(
        &mut self,
        site: Site,
        subject: Site,
        goal: &Goal,
    ) {
        let Some(ty) = goal.subject.concrete() else {
            return;
        };
        if self.scratch.trait_work.header_receiver_use != Some((subject, ty)) {
            return;
        }
        let applied = Application {
            definition: goal.definition,
            subject: ty,
            lifetimes: goal.lifetimes,
            arguments: store::List::EMPTY,
        };
        if goal.arguments.is_empty() && self.scratch.trait_work.assumptions.contains(applied) {
            self.retain_header_receiver_parent(subject, ty);
            self.retain_header_receiver_parent(site, ty);
            self.scratch.trait_work.header_receiver_use = Some((site, ty));
        }
    }

    pub(in crate::names::types::body) fn retain_header_receiver_item(&mut self, site: Site) {
        let Some((_, ty)) = self
            .scratch
            .trait_work
            .header_receiver_use
            .filter(|&(source, _)| source == site)
        else {
            return;
        };
        self.checker.retain_closed_header_receiver(ty);
    }

    pub(super) fn completed_header_receiver_goal(
        &mut self,
        owner: DefId,
        signature: Term,
        captures: store::List,
        goal: Application,
    ) -> Option<Goal> {
        let (projected, index) = self.checker.header_receiver_input(owner)?;
        let (member, _) = self.checker.projection_goal(projected);
        if goal.arguments != store::List::EMPTY
            || goal.lifetimes != store::List::EMPTY
            || !self
                .checker
                .has_header_receiver_trait(member, Some(goal.definition))
            || !self.matches_header_projection(projected, goal.subject, captures)
        {
            return None;
        }
        let subject = self.header_argument(signature, index)?;
        let mut required = Goal::from_application(&self.checker.typed.types, goal);
        required.subject = subject;
        Some(required)
    }

    pub(in crate::names::types::body) fn inherited_header_capability(
        &mut self,
        item: TypeId,
        subject: TypeId,
    ) -> Option<Term> {
        let types = &self.checker.typed.types;
        if !matches!(types.get(subject), Shape::Projection(..)) {
            return None;
        }
        let Shape::Item(def, signature, _, captures) = types.get(item) else {
            return None;
        };
        let (projected, index) = self.checker.inherited_header_input(def)?;
        if !self.matches_header_projection(projected, subject, captures) {
            return None;
        }
        self.header_argument(signature.into(), index)
    }

    fn matches_header_projection(&self, ty: TypeId, actual: TypeId, captures: store::List) -> bool {
        let (member, template) = self.checker.projection_goal(ty);
        let types = &self.checker.typed.types;
        let Shape::Projection(actual, subject, regions, arguments) = types.get(actual) else {
            return false;
        };
        let captured_regions = types.region_lists.get(captures);
        actual == member
            && subject == template.subject
            && arguments == template.arguments
            && (regions == template.lifetimes
                || types.region_lists.get(regions).iter().copied().eq(types
                    .region_lists
                    .get(template.lifetimes)
                    .iter()
                    .map(|&r| match r {
                        Region::Bound { depth: 0, index } => {
                            captured_regions.get(index as usize).copied().unwrap_or(r)
                        }
                        other => other,
                    })))
    }

    fn header_argument(&mut self, signature: Term, index: u32) -> Option<Term> {
        let (signature, Some(Shape::Function { parameters, .. })) = self.shape(signature) else {
            return None;
        };
        let types = &self.checker.typed.types;
        Some(
            self.scratch
                .terms
                .list_child(types, signature, parameters, index as usize),
        )
    }
}
