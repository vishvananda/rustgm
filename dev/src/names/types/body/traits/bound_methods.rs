use super::{
    Annotation, Application, Argument, Body, Checker, Class, DefId, Goal, NonZeroU32, Region,
    RegionOrigin, Result, Shape, Site, Syntax, Term, TypeId, TypedCrate, UNSATISFIED, Value,
    declarations, projected_tail_call, store,
};

#[derive(Clone, Copy)]
pub(in crate::names::types::body) struct BoundChoice {
    pub(in crate::names::types::body) declaration: DefId,
    application: Application,
    unique: bool,
    quantified_only: bool,
    quantified_slots: Option<NonZeroU32>,
}

impl BoundChoice {
    pub(in crate::names::types::body) fn is_plain_parameter_method(
        &self,
        typed: &TypedCrate,
    ) -> bool {
        !self.quantified_only
            && self.application.lifetimes == store::List::EMPTY
            && self.application.arguments == store::List::EMPTY
            && matches!(
                typed.types.get(self.application.subject),
                Shape::Parameter(..)
            )
    }

    pub(in crate::names::types::body) fn quantified_receiver_slots(&self) -> Option<NonZeroU32> {
        self.quantified_slots.filter(|_| self.quantified_only)
    }

    pub(in crate::names::types::body) fn has_quantified_lifetimes(&self) -> bool {
        self.quantified_only && self.application.lifetimes != store::List::EMPTY
    }

    pub(in crate::names::types::body) fn quantified_argument_slots(
        &self,
        checker: &Checker<'_>,
    ) -> Option<u32> {
        let slots = self.quantified_slots?.get();
        let types = &checker.typed.types;
        if self.application.lifetimes != store::List::EMPTY
            || !types
                .arguments
                .get(self.application.arguments)
                .iter()
                .any(|&arg| matches!(arg, Argument::Type(ty) if ty.may_have_regions(types)))
        {
            return None;
        }
        let item = checker.typed.definitions[self.declaration.index()]?;
        let Shape::Item(_, signature, ..) = types.get(item) else {
            return None;
        };
        let Shape::Function {
            binders: 1,
            parameters,
            result,
            ..
        } = types.get(signature)
        else {
            return None;
        };
        let [receiver] = types.lists.get(parameters) else {
            return None;
        };
        // With a receiver-only signature the selected assumption determines
        // every type input before any operand can constrain the call.
        (!types.has_parameters(result)
            && !types.has_regions(result)
            && !types.contains_projection(result)
            && matches!(types.get(*receiver), Shape::Reference(_, Region::Bound { depth: 0, index: 0 }, owner)
                if owner == checker.typed.traits.identities[&self.application.definition].subject))
        .then_some(slots)
    }

    pub(in crate::names::types::body) fn fixed_lifetimes(&self) -> store::List {
        if self.unique {
            self.application.lifetimes
        } else {
            store::List::EMPTY
        }
    }

    fn add(
        selection: &mut Option<Self>,
        declaration: DefId,
        application: Application,
        quantified: Option<u32>,
    ) -> bool {
        let fixed = quantified.is_none();
        if let Some(found) = selection {
            found.unique &= fixed && found.application == application;
            found.quantified_only &= !fixed;
            found.quantified_slots = None;
            found.declaration == declaration
        } else {
            *selection = Some(Self {
                declaration,
                application,
                unique: fixed,
                quantified_only: !fixed,
                quantified_slots: quantified.and_then(NonZeroU32::new),
            });
            true
        }
    }
}

impl Body<'_, '_> {
    pub(in crate::names::types::body) fn projection_parent_source(
        &mut self,
        site: Site,
        subject: TypeId,
    ) -> Site {
        self.scratch
            .trait_work
            .call_inputs
            .as_ref()
            .and_then(|inputs| inputs.subject(site, subject.into(), &mut self.scratch.terms))
            .unwrap_or_else(|| {
                if projected_tail_call(self.checker, self.regions.root, site) {
                    self.regions.root
                } else {
                    site
                }
            })
    }

    pub(in crate::names::types::body) fn bound_path(
        &mut self,
        site: Site,
        subject: TypeId,
        name: crate::names::NameId,
        unavailable: &mut Option<DefId>,
    ) -> Result<Option<BoundChoice>> {
        if !matches!(
            self.checker.typed.types.get(subject),
            Shape::Parameter(..) | Shape::Projection(..) | Shape::Opaque(..) | Shape::Object(..)
        ) {
            return Ok(None);
        }
        self.prepare_trait_assumptions()?;
        self.prepare_opaque_contract(site, subject)?;
        if self.object_has_method_candidate(subject, name, None) {
            self.prepare_object_contract(subject);
        }
        // A static path such as T::Item::get() relies on the same
        // inherited requirements as a dot call on a value of T::Item.
        if let Shape::Projection(member, ..) = self.checker.typed.types.get(subject) {
            self.prepare_local_result_contract(site, subject, member)?;
        }
        let visible = self.projected_method_traits(site, subject, name)?;
        let mut found = None;
        for (application, fixed) in self.bound_receiver_applications(subject) {
            if visible.is_some_and(|list| {
                self.checker
                    .trait_visibility
                    .get(list)
                    .binary_search(&application.definition)
                    .is_err()
            }) {
                continue;
            }
            let Some(&declaration) = self
                .checker
                .typed
                .traits
                .method_names
                .get(&(application.definition, name))
            else {
                continue;
            };
            if self.library_method_unavailable(declaration, site) {
                unavailable.get_or_insert(declaration);
            } else if !BoundChoice::add(&mut found, declaration, application, fixed) {
                return Err(self
                    .checker
                    .error(site, "multiple applicable trait methods"));
            }
        }
        Ok(found)
    }

    pub(in crate::names::types::body) fn bound_dot(
        &mut self,
        site: Site,
        name: crate::names::NameId,
        layers: &[declarations::receivers::ReceiverLayer],
        referents: &[Term],
        autoref: bool,
        unavailable: &mut Option<DefId>,
    ) -> Result<Option<BoundChoice>> {
        use super::methods::ReceiverMatch;
        let mut found = None;
        let mut legacy = Vec::new();
        for (offset, &subject) in referents.iter().enumerate() {
            let subject = self.scratch.terms.root(subject);
            let known = subject.concrete();
            let known =
                if known.is_none() && matches!(self.shape(subject).1, Some(Shape::Opaque(..))) {
                    self.scratch
                        .terms
                        .finish_known(&mut self.checker.typed.types, subject)
                        .map_err(|failure| self.checker.error(site, failure.message()))?
                } else {
                    known
                };
            let Some(subject) = known else { continue };

            if !matches!(
                self.checker.typed.types.get(subject),
                Shape::Parameter(..)
                    | Shape::Projection(..)
                    | Shape::Opaque(..)
                    | Shape::Object(..)
            ) {
                continue;
            }
            let depth = offset + usize::from(autoref);
            if depth > layers.len() {
                continue;
            }
            self.prepare_trait_assumptions()?;
            self.prepare_opaque_contract(site, subject)?;
            if self.object_has_method_candidate(subject, name, Some(&layers[..depth])) {
                self.prepare_object_contract(subject);
            }
            let visible = self.projected_method_traits(site, subject, name)?;
            for (application, fixed) in self.bound_receiver_applications(subject) {
                if visible.is_some_and(|list| {
                    self.checker
                        .trait_visibility
                        .get(list)
                        .binary_search(&application.definition)
                        .is_err()
                }) {
                    continue;
                }
                let Some(&declaration) = self
                    .checker
                    .typed
                    .traits
                    .method_names
                    .get(&(application.definition, name))
                else {
                    continue;
                };
                if self.library_method_unavailable(declaration, site) {
                    if matches!(
                        self.receiver_prefix(declaration, &layers[..depth]),
                        ReceiverMatch::Exact
                    ) {
                        unavailable.get_or_insert(declaration);
                    }
                    continue;
                }
                match self.receiver_prefix(declaration, &layers[..depth]) {
                    ReceiverMatch::Legacy(ty, tail) => {
                        legacy.push((declaration, application, fixed, ty, tail));
                    }
                    ReceiverMatch::Exact
                        if !BoundChoice::add(&mut found, declaration, application, fixed) =>
                    {
                        return Err(self
                            .checker
                            .error(site, "multiple applicable methods for this receiver"));
                    }
                    _ => {}
                }
            }
        }
        for (declaration, application, fixed, ty, tail) in legacy {
            if self
                .checker
                .matches_legacy_receiver_tail(site, declaration, ty, tail)?
                && !BoundChoice::add(&mut found, declaration, application, fixed)
            {
                return Err(self
                    .checker
                    .error(site, "multiple applicable methods for this receiver"));
            }
        }
        Ok(found)
    }

    pub(super) fn premise_coercion_input(&self, goal: &Goal, input: Term) -> bool {
        let terms = &self.scratch.terms;
        let types = &self.checker.typed.types;
        let Some(subject) = terms.find_root(goal.subject).concrete() else {
            return false;
        };
        if !self.checker.for_lowir || !matches!(types.get(subject), Shape::Parameter(..)) {
            return false;
        }
        let mut candidates = self
            .bound_receiver_applications(subject)
            .filter(|(bound, _)| bound.definition == goal.definition);
        let Some((bound, _)) = candidates.next() else {
            return false;
        };
        candidates.next().is_none()
            && types
                .arguments
                .get(bound.arguments)
                .iter()
                .zip(&goal.arguments)
                .any(|(&formal, &actual)| {
                    matches!((formal,actual),(Argument::Type(ty),Argument::Type(written))
                    if terms.find_root(written)==input && ty.concrete().is_some_and(|ty|
                    !types.contains_projection(ty) && matches!(types.get(ty),
                        Shape::Reference(..)|Shape::Pointer(..)|Shape::Function{..}
                        |Shape::Tuple(..)|Shape::Aggregate(..)|Shape::Array(..))))
                })
    }

    fn bound_receiver_applications(
        &self,
        subject: TypeId,
    ) -> impl Iterator<Item = (Application, Option<u32>)> + '_ {
        let assumptions = &self.scratch.trait_work.assumptions;
        assumptions
            .for_subject(subject)
            .iter()
            .copied()
            .map(|goal| (goal, None))
            .chain(
                assumptions
                    .quantified_receivers(&self.checker.typed.types, subject)
                    .map(|(goal, slots)| (goal, Some(slots))),
            )
    }

    fn object_has_method_candidate(
        &self,
        subject: TypeId,
        name: crate::names::NameId,
        prefix: Option<&[declarations::receivers::ReceiverLayer]>,
    ) -> bool {
        use super::methods::ReceiverMatch;
        use store::ObjectBound;
        let types = &self.checker.typed.types;
        let Shape::Object(_, bounds) = types.get(subject) else {
            return false;
        };
        types.object_bound_list(bounds).iter().any(|&bound| {
            let definition = match bound {
                ObjectBound::Principal(definition, _)
                | ObjectBound::Supertrait(definition, _)
                | ObjectBound::Marker(definition)
                | ObjectBound::InheritedMarker(definition) => definition,
                ObjectBound::Equality(..) | ObjectBound::SelfOutlives(_) => return false,
            };
            self.checker
                .typed
                .traits
                .method_names
                .get(&(definition, name))
                .is_some_and(|&declaration| {
                    prefix.is_none_or(|prefix| {
                        !matches!(self.receiver_prefix(declaration, prefix), ReceiverMatch::No)
                    })
                })
        })
    }

    pub(in crate::names::types::body) fn prepare_object_contract(&mut self, subject: TypeId) {
        self.scratch.trait_work.assumptions.extend_object_contract(
            &mut self.checker.typed.types,
            subject,
            &mut self.scratch.substitutions,
        );
    }

    pub(in crate::names::types::body) fn projected_method_traits(
        &mut self,
        site: Site,
        subject: TypeId,
        name: crate::names::NameId,
    ) -> Result<Option<store::List>> {
        if !matches!(self.checker.typed.types.get(subject), Shape::Projection(..)) {
            return Ok(None);
        }
        self.checker
            .trait_visibility
            .candidates(self.checker.graph, &self.checker.typed.traits, site, name)
            .map(Some)
    }

    pub(in crate::names::types::body) fn bound_trait_item(
        &mut self,
        site: Site,
        choice: BoundChoice,
        source: Option<Site>,
        mut receiver: Option<&mut super::methods::SelectedReceiver>,
    ) -> Result<Value> {
        let Application {
            definition,
            subject,
            lifetimes,
            arguments,
        } = choice.application;
        let object = matches!(self.checker.typed.types.get(subject), Shape::Object(..));
        if object
            && !self
                .checker
                .typed
                .traits
                .object_methods(definition)
                .contains(&choice.declaration)
        {
            return Err(self.checker.error(site, "generic argument must be sized"));
        }
        let open_static_inputs = !choice.unique
            && !object
            && lifetimes == store::List::EMPTY
            && source.is_some()
            && receiver.is_none()
            && self.checker.graph.has_source_sysroot();
        let assumption_only = !open_static_inputs
            && (arguments != store::List::EMPTY || lifetimes != store::List::EMPTY);
        let count = self.checker.typed.types.region_lists.get(lifetimes).len();
        let regions: Vec<_> = if object && choice.unique {
            self.checker
                .typed
                .types
                .region_lists
                .get(lifetimes)
                .to_vec()
        } else {
            (0..count)
                .map(|_| self.region_var(site, RegionOrigin::ItemArgument))
                .collect()
        };
        let arguments = if let Some(receiver) = receiver.as_deref_mut()
            && let super::methods::ReceiverInspection::QuantifiedTypeArguments(slots) =
                receiver.inspection
        {
            self.open_quantified_receiver_arguments(site, choice.application, slots, receiver)?
        } else if choice.unique
            && (object
                || self.checker.graph.has_source_sysroot()
                    && matches!(self.checker.typed.types.get(subject), Shape::Parameter(..))
                || self.checker.graph.def(definition).site.is_none()
                    && self
                        .checker
                        .graph
                        .metadata
                        .as_ref()
                        .is_some_and(|metadata| metadata.locate(definition).is_some())
                || self.checker.inspect_generics
                    && source.is_none()
                    && matches!(self.checker.typed.types.get(subject), Shape::Opaque(..))
                || self.checker.typed.types.contains_projection(subject)
                || self
                    .checker
                    .typed
                    .types
                    .arguments
                    .get(arguments)
                    .iter()
                    .any(|&argument| {
                        let types = &self.checker.typed.types;
                        // A unique premise can supply the target of a
                        // coercion. Otherwise an array or closure argument
                        // would fix the open input to its unadjusted type.
                        matches!(argument, Argument::Type(ty)
                        if ty.may_contain_projection(types)
                            || self.checker.for_lowir && ty.concrete().is_some_and(|ty| {
                                matches!(types.get(ty), Shape::Reference(..)
                                    | Shape::Function { .. } | Shape::Pointer(..))
                            }))
                    }))
        {
            // These premises supply the trait inputs before checking the
            // operands, including when the result uses an associated family.
            self.checker.typed.types.arguments.get(arguments).to_vec()
        } else {
            self.value_arguments(site, definition, &[])?
        };
        let goal = Goal {
            definition,
            subject: subject.into(),
            lifetimes: self.checker.typed.types.region_lists.intern(&regions),
            arguments,
            assumption_only,
            origin: None,
        };
        self.trait_declaration_item(
            site,
            choice.declaration,
            goal,
            source.map(|source| (Some(source), false)),
            (!open_static_inputs, None),
            receiver,
        )
    }

    pub(in crate::names::types::body) fn direct_trait_method(
        &mut self,
        site: Site,
        definition: DefId,
        declaration: DefId,
    ) -> Result<Value> {
        let Syntax::Path(_, segments) = self.checker.syntax(site) else {
            return Err(self.checker.error(site, UNSATISFIED));
        };
        let mut segments = self.checker.children(site, segments).rev();
        let prefix = segments.nth(1).unwrap_or(site);
        self.check_associated_qualifiers(segments)?;
        if self
            .method_name(prefix)
            .is_some_and(|name| self.checker.graph.names.get(name) == "Self")
        {
            self.checker.check_self_arguments(prefix)?;
            let mut application = self.checker.typed.traits.identities[&definition];
            if let Some((def, sized)) = self.scoped_self
                && matches!(self.checker.typed.types.get(application.subject), Shape::Parameter(owner, _) if owner == def)
            {
                application.subject = sized;
            }
            return self.trait_declaration_item(
                site,
                declaration,
                Goal::from_application(&self.checker.typed.types, application),
                Some((Some(prefix), false)),
                (true, None),
                None,
            );
        }
        let (lifetimes, explicit) = declarations::generics::split_arguments(self.checker, prefix)?;
        let subject = self.scratch.terms.variable(Class::Any);
        let goal = if !explicit.is_empty() || !lifetimes.is_empty() {
            // A value path infers the trait lifetimes it omits, as in
            // `Trait::<T>::f`; written lifetimes must still supply them all.
            self.written_trait_goal(
                prefix,
                subject,
                definition,
                (lifetimes, explicit),
                (RegionOrigin::Annotation, true),
            )?
        } else {
            self.inferred_trait_goal(site, definition, subject, &lifetimes, &explicit)?
        };
        self.trait_declaration_item(
            site,
            declaration,
            goal,
            Some((None, true)),
            (false, None),
            None,
        )
    }

    pub(in crate::names::types::body) fn written_trait_goal(
        &mut self,
        site: Site,
        subject: Term,
        definition: DefId,
        arguments: (Vec<Site>, Vec<Site>),
        (origin, infer_lifetimes): (RegionOrigin, bool),
    ) -> Result<Goal> {
        let reject_const_captures = self.rejects_const_captures();
        if !reject_const_captures {
            self.open_written_callable_lifetimes(&arguments.0);
        }
        self.prepare_trait_assumptions()?;
        Annotation::new(
            self.checker,
            &mut self.scratch.terms,
            &mut self.scratch.annotations,
            Some(&mut self.regions),
            self.binder.clone(),
        )
        .with_const_capture_check(reject_const_captures)
        .with_scoped_self(self.scoped_self)
        .with_local_projections(&mut self.scratch.local_projections)
        .with_projection_assumptions(&self.scratch.trait_work.assumptions)
        .trait_goal_with_arguments(
            site,
            subject,
            definition,
            arguments,
            (
                &self.scratch.trait_work.universal_aliases,
                origin,
                infer_lifetimes,
            ),
        )
    }

    pub(in crate::names::types::body) fn direct_projected_result(
        &self,
        site: Site,
        method: DefId,
    ) -> bool {
        self.direct_callee == Some(site)
            && self.checker.inspect_traits
            && self
                .checker
                .typed
                .traits
                .results
                .as_ref()
                .is_some_and(|results| results.method_has_projected_result_input(method))
    }

    pub(in crate::names::types::body) fn has_callable_result_capture(&self, method: DefId) -> bool {
        self.checker.inspect_traits
            && self
                .checker
                .typed
                .traits
                .results
                .as_ref()
                .is_some_and(|results| results.method_captures_result_in_callable(method))
    }

    pub(in crate::names::types::body) fn inferred_trait_goal(
        &mut self,
        site: Site,
        definition: DefId,
        subject: Term,
        lifetimes: &[Site],
        explicit: &[Site],
    ) -> Result<Goal> {
        let mut arguments = self.value_arguments(site, definition, explicit)?;
        let (root, shape) = self.shape(subject);
        if explicit.is_empty()
            && self
                .checker
                .graph
                .role(crate::names::source_bindings::Role::Coroutine)
                == Some(definition)
            && let Some(Shape::Coroutine(_, inputs)) = shape
        {
            arguments[0] =
                self.scratch
                    .terms
                    .item_arguments(&self.checker.typed.types, root, inputs)[0];
        }
        let count = self
            .checker
            .typed
            .types
            .region_lists
            .get(self.checker.typed.traits.identities[&definition].lifetimes)
            .len();
        if !lifetimes.is_empty() && lifetimes.len() != count {
            return Err(self
                .checker
                .error(site, "incorrect number of lifetime arguments"));
        }
        let mut regions = Vec::with_capacity(count);
        for index in 0..count {
            let region = if let Some(&name) = lifetimes.get(index) {
                self.written_lifetime(site, name)?
            } else {
                let origin = if self.checker.listing.semantics {
                    RegionOrigin::ItemArgument
                } else {
                    RegionOrigin::Inference
                };
                self.region_var(site, origin)
            };
            regions.push(region);
        }
        let lifetimes = self.checker.typed.types.region_lists.intern(&regions);
        Ok(Goal {
            definition,
            subject,
            lifetimes,
            arguments,
            assumption_only: false,
            origin: None,
        })
    }
}
