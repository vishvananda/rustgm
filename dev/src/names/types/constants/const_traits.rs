use super::control::Call;
use super::{
    DefId, Evaluation, HashMap, HashSet, Key, Result, Shape, Site, TypeId, Value, instances, query,
    store,
};
use crate::names::api_policy::{CONST_IMPL, CONST_TRAIT, NON_CONST_TRAIT_METHOD};
use crate::names::source_bindings::Role;
use crate::names::types::declarations::traits::{Assumptions, Evidence, Goal, Outcome, TraitProof};
use crate::names::types::terms::Terms;

type Application = (DefId, store::List, store::List);

#[derive(Default)]
pub(super) struct Calls {
    selected: HashMap<Application, Application>,
    checked_bounds: HashSet<Application>,
    copy: Option<Box<ScopedCopy>>,
    pub(super) proof: TraitProof,
    pub(super) terms: Terms,
    pub(super) opaque: Option<Box<instances::OpaqueStorage>>,
}

#[derive(Default)]
struct ScopedCopy {
    owner: Option<DefId>,
    assumptions: Assumptions,
    checked: HashMap<TypeId, bool>,
}

const NON_CONST_METHOD: &str = "non-const trait methods cannot be called in const contexts";

impl Evaluation<'_, '_> {
    pub(super) fn const_value_moves(&mut self, site: Site, ty: TypeId) -> Result<bool> {
        if !self.checker.graph.has_source_sysroot() || self.checker.typed.types.is_copy(ty) {
            return Ok(false);
        }
        let ty = self.specialize_call_type(site, ty)?;
        let ty = self.specialize_associated_type(site, ty)?;
        let copy = match &mut self.checker {
            query::Access::Read(checker) => checker.typed.types.is_copy(ty),
            query::Access::Complete(checker) | query::Access::Query(checker) => {
                checker.copy_property_for_use(ty)?
            }
        };
        Ok(!copy)
    }

    pub(super) fn scoped_copy(&mut self, key: Key, site: Site, ty: TypeId) -> Result<bool> {
        if !self.checker.typed.types.has_parameters(ty) {
            return Ok(false);
        }
        let Some(owner) = self.const_call_scope(key) else {
            return Ok(false);
        };
        self.prove_const_copy(Some(owner), site, ty)
    }

    pub(super) fn prove_const_copy(
        &mut self,
        owner: Option<DefId>,
        site: Site,
        ty: TypeId,
    ) -> Result<bool> {
        let Some(definition) = self.checker.graph.role(Role::Copy) else {
            return Ok(false);
        };
        let (query::Access::Complete(checker) | query::Access::Query(checker)) = &mut self.checker
        else {
            return Ok(false);
        };
        let calls = self
            .control
            .get_or_insert_with(Box::default)
            .trait_calls
            .get_or_insert_with(Box::default);
        let copy = calls.copy.get_or_insert_with(Box::default);
        if copy.owner != owner {
            copy.assumptions.clear();
            copy.checked.clear();
            if let Some(owner) = owner {
                copy.assumptions.extend(checker, owner, site)?;
            }
            copy.owner = owner;
        }
        if let Some(&known) = copy.checked.get(&ty) {
            return Ok(known);
        }
        let goal = Goal {
            definition,
            assumption_only: false,
            origin: None,
            subject: ty.into(),
            lifetimes: store::List::EMPTY,
            arguments: Vec::new(),
        };
        calls.terms.reset();
        let outcome = calls.proof.prove(
            checker,
            site,
            &mut calls.terms,
            &copy.assumptions,
            &goal,
            None,
        )?;
        let copyable = matches!(outcome, Outcome::Proven(_))
            && calls.proof.requirements.is_empty()
            && calls.proof.equalities.is_empty();
        copy.checked.insert(ty, copyable);
        Ok(copyable)
    }

    pub(super) fn validate_const_callable_bounds(
        &mut self,
        site: Site,
        item: TypeId,
        scope: Option<DefId>,
    ) -> Result<()> {
        let typed = &self.checker.typed;
        let Shape::Item(def, _, args, regions) = typed.types.get(item) else {
            return Ok(());
        };
        if typed.const_callable_bounds(def).next().is_none() {
            return Ok(());
        }
        let (query::Access::Query(checker) | query::Access::Complete(checker)) = &mut self.checker
        else {
            return Ok(());
        };
        let control = self.control.get_or_insert_with(Box::default);
        let calls = control.trait_calls.get_or_insert_with(Box::default);
        if checker.typed.types.has_parameters(item) {
            return checker.check_const_callable_bounds(
                site,
                item,
                (true, scope),
                (&mut calls.proof, &mut calls.terms),
            );
        }
        let application = (def, args, regions);
        if !calls.checked_bounds.contains(&application) {
            checker.check_const_callable_bounds(
                site,
                item,
                (true, None),
                (&mut calls.proof, &mut calls.terms),
            )?;
            if calls.checked_bounds.len() < 65_536 {
                calls.checked_bounds.insert(application);
            }
        }
        Ok(())
    }

    pub(super) fn const_trait_call(&self, def: DefId) -> Option<DefId> {
        let &(trait_def, _) = self.checker.typed.traits.method_traits.get(&def)?;
        self.checker
            .graph
            .policy_flag(trait_def, CONST_TRAIT)
            .then_some(trait_def)
    }

    pub(super) fn validate_const_trait_call(
        &mut self,
        call: Call,
        trait_def: DefId,
        key: Key,
    ) -> Result<Option<TypeId>> {
        if self
            .checker
            .graph
            .policy_flag(call.def, NON_CONST_TRAIT_METHOD)
        {
            return Err(self.checker.error(call.source, NON_CONST_METHOD));
        }
        let Shape::Item(_, _, arguments, lifetimes) = self.checker.typed.types.get(call.item)
        else {
            unreachable!();
        };
        if !self.checker.typed.types.has_parameters(call.item) {
            return self
                .select_const_trait_item(call.source, call.item)
                .map(Some);
        }
        let Some(owner) = self.const_call_scope(key) else {
            return Err(self.checker.error(call.source, NON_CONST_METHOD));
        };
        let (query::Access::Complete(checker) | query::Access::Query(checker)) = &mut self.checker
        else {
            return Err(self.checker.error(call.source, NON_CONST_METHOD));
        };
        let control = self.control.get_or_insert_with(Box::default);
        let calls = control.trait_calls.get_or_insert_with(Box::default);
        let goal = checker.trait_callable_goal(trait_def, arguments, lifetimes);
        calls.terms.reset();
        let goal = goal
            .resolve(&mut checker.typed.types, &mut calls.terms)
            .map_err(|failure| checker.error(call.source, failure.message()))?;
        let goal = goal.ok_or_else(|| checker.error(call.source, NON_CONST_METHOD))?;
        checker.check_const_trait_call(
            call.source,
            Some(owner),
            goal,
            (&mut calls.proof, &mut calls.terms),
        )?;
        Ok(None)
    }

    pub(super) fn select_const_trait_item(&mut self, site: Site, item: TypeId) -> Result<TypeId> {
        let Shape::Item(method, signature, arguments, lifetimes) =
            self.checker.typed.types.get(item)
        else {
            return Ok(item);
        };
        let Some(trait_def) = self.const_trait_call(method) else {
            return Ok(item);
        };
        if self
            .checker
            .graph
            .policy_flag(method, NON_CONST_TRAIT_METHOD)
        {
            return Err(self.checker.error(site, NON_CONST_METHOD));
        }
        let (query::Access::Query(checker) | query::Access::Complete(checker)) = &mut self.checker
        else {
            return Err(self.checker.error(site, NON_CONST_METHOD));
        };
        let control = self.control.get_or_insert_with(Box::default);
        let calls = control.trait_calls.get_or_insert_with(Box::default);
        let application = (method, arguments, lifetimes);
        if let Some(&(selected, arguments, lifetimes)) = calls.selected.get(&application) {
            return Ok(checker
                .typed
                .types
                .intern(Shape::Item(selected, signature, arguments, lifetimes)));
        }
        let goal = checker.trait_callable_goal(trait_def, arguments, lifetimes);
        calls.terms.reset();
        let outcome =
            calls
                .proof
                .select_callable_instance(checker, site, &mut calls.terms, &goal)?;
        let selected = match outcome {
            Outcome::Proven(Evidence::Implemented {
                implementation,
                arguments: capture,
                lifetimes: regions,
            }) if checker.graph.policy_flag(implementation.owner, CONST_IMPL) => {
                checker.check_const_impl_requirements(
                    site,
                    implementation.owner,
                    (capture, regions),
                    (&mut calls.proof, &mut calls.terms),
                )?;
                checker.selected_trait_callable(
                    site,
                    application,
                    implementation,
                    (capture, regions),
                )?
            }
            Outcome::Proven(Evidence::Implemented {
                implementation,
                arguments: capture,
                ..
            }) => {
                return Err(checker.const_impl_failure(
                    site,
                    implementation.owner,
                    goal.subject.resolved_type()?,
                    capture,
                    NON_CONST_METHOD,
                ));
            }
            Outcome::Proven(Evidence::Builtin)
                if checker
                    .graph
                    .role(crate::names::source_bindings::Role::Clone)
                    == Some(trait_def) =>
            {
                let applied = goal
                    .resolve(&mut checker.typed.types, &mut calls.terms)
                    .map_err(|failure| checker.error(site, failure.message()))?
                    .filter(|&goal| {
                        matches!(checker.typed.types.get(goal.subject), Shape::Pattern(..))
                            || checker.source_product_trait_fields(goal).is_some()
                    })
                    .ok_or_else(|| checker.error(site, NON_CONST_METHOD))?;
                checker.check_const_trait_call(
                    site,
                    None,
                    applied,
                    (&mut calls.proof, &mut calls.terms),
                )?;
                application
            }
            _ => return Err(checker.error(site, NON_CONST_METHOD)),
        };
        if calls.selected.len() < 65_536 {
            calls.selected.insert(application, selected);
        }
        let (method, arguments, lifetimes) = selected;
        Ok(checker
            .typed
            .types
            .intern(Shape::Item(method, signature, arguments, lifetimes)))
    }

    pub(super) fn is_const_trivial_clone(&self, item: TypeId) -> bool {
        let types = &self.checker.typed.types;
        matches!(types.get(item), Shape::Item(method, signature, ..)
            if self.checker.graph.role(crate::names::source_bindings::Role::CloneFn) == Some(method)
                && self.const_trait_call(method).is_some()
                && matches!(types.get(signature), Shape::Function { result, .. }
                    if matches!(types.get(result), Shape::Pattern(..) | Shape::Closure(_, _, _, store::UNIT))))
    }

    pub(super) fn const_trivial_clone(&mut self, source: Site, receiver: Value) -> Result<Value> {
        let place = self.dereference_place(source, receiver)?;
        self.pattern_place_value(place, source)
    }
}
