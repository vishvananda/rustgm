use crate::names::source_bindings::Role;

use super::declarations::traits::Goal;
use super::{
    Body, Checker, Class, DefId, RegionCoercion, Result, Shape, Site, Term, TypeId, regions, store,
};

impl Checker<'_> {
    pub(super) fn source_method_signature(
        &self,
        method: DefId,
    ) -> Option<(u32, &[TypeId], TypeId)> {
        let typed = &self.typed;
        let item = typed.definitions[method.index()]?;
        let Shape::Item(_, signature, _, _) = typed.types.get(item) else {
            return None;
        };
        let Shape::Function {
            binders,
            parameters,
            result,
            unsafe_: false,
            abi: store::Abi::Rust,
            variadic: false,
        } = typed.types.get(signature)
        else {
            return None;
        };
        if self.parameterized(method) {
            return None;
        }
        Some((binders, typed.types.lists.get(parameters), result))
    }

    pub(super) fn source_required_method(&self, method: DefId) -> bool {
        let graph = self.graph;
        if let Some(source) = graph.def(method).site {
            matches!(
                self.item(source).kind,
                crate::syntax::items::ItemKind::Function { body: None, .. }
            )
        } else {
            !graph.has_metadata_body(method)
        }
    }

    pub(super) fn source_trait_method(
        &mut self,
        site: Site,
        role: Role,
        (missing, invalid_owner): (&'static str, &'static str),
    ) -> Result<(DefId, DefId)> {
        let graph = self.graph;
        let method = graph.role(role).ok_or_else(|| self.error(site, missing))?;
        if !self.typed.traits.method_traits.contains_key(&method) {
            self.demand_imported_declaration(method, site)?;
        }
        let &(owner, _) = self
            .typed
            .traits
            .method_traits
            .get(&method)
            .ok_or_else(|| self.error(site, invalid_owner))?;
        self.require_trait_environment(owner)?;
        Ok((owner, method))
    }
}

impl Body<'_, '_> {
    pub(super) fn implicit_trait_call(
        &mut self,
        site: Site,
        (definition, method): (DefId, DefId),
        subject: Term,
        executes: bool,
    ) -> Result<(Term, Term, Term)> {
        self.prepare_trait_assumptions()?;
        if self.checker.graph.has_source_sysroot()
            && let Some(ty) = self.scratch.terms.root(subject).concrete()
        {
            let unwrapped = match self.checker.typed.types.get(ty) {
                Shape::Reference(_, _, inner) => inner,
                _ => ty,
            };
            if matches!(self.checker.typed.types.get(unwrapped), Shape::Opaque(..)) {
                self.scratch.trait_work.assumptions.extend_opaque_contract(
                    self.checker,
                    site,
                    unwrapped,
                )?;
            }
            if self.checker.typed.types.contains_projection(ty) {
                self.scratch
                    .trait_work
                    .assumptions
                    .extend_projection_contracts(self.checker, site, ty)?;
            }
        }
        let mut goal_subject = subject;
        if self.checker.flow.regions
            && matches!(self.method_receiver_shape(method), Some((_, 0)))
            && let Some(Shape::Reference(false, _, referent)) = self.shape(subject).1
            && matches!(self.shape(referent).1, Some(Shape::Aggregate(..)))
            && self
                .scratch
                .terms
                .finish_known(&mut self.checker.typed.types, referent)
                .map_err(|failure| self.checker.error(site, failure.message()))?
                .is_some_and(|ty| self.checker.typed.types.has_regions(ty))
        {
            // A by-value trait call such as `IntoIterator::into_iter(self)` on
            // `&'b Borrowed<'a>` can shorten covariant lifetimes before impl
            // selection, matching dot-method receivers.
            let inferred = self.scratch.terms.variable(Class::Any);
            self.scratch.terms.mark_generic_argument(inferred);
            self.prepare_region_holes(subject, inferred, site, regions::InputRegions::Receiver)?;
            let inferred = self.scratch.terms.root(inferred);
            if inferred.concrete().is_some() && inferred != subject {
                self.scratch.region_coercions.push((
                    site,
                    subject,
                    inferred,
                    RegionCoercion::SameShape,
                ));
                goal_subject = inferred;
            }
        }
        let goal = Goal {
            definition,
            subject: goal_subject,
            lifetimes: store::List::EMPTY,
            arguments: Vec::new(),
            assumption_only: false,
            origin: None,
        };
        let selected = self.exact_trait_choice(site, method, &goal)?;
        let previous = self.direct_callee.replace(site);
        let item = match selected {
            Some(selected) => self.trait_item(site, selected, None, None),
            None => self.trait_declaration_item(site, method, goal, None, (false, None), None),
        };
        self.direct_callee = previous;
        self.invoke_operator(site, item?.term, executes)
    }
}
