use super::super::SignatureKind;
use super::{
    Abi, Annotation, Application, Argument, Checker, Children, DefId, InputType, List, Missing,
    Predicate, ProjectionRequirement, Region, Result, Shape, Signature, Site, Syntax, Term, TypeId,
    TypedCrate, Types, regions, store, traits,
};
use crate::names::external::CallTrait;
use crate::names::source_bindings::Role;
use crate::names::types::FactResult;

pub(super) enum ShapeMarker {
    Tuple,
    FunctionPointer,
}

impl ShapeMarker {
    pub(super) fn implemented_by(self, shape: Option<Shape<Term>>) -> Option<bool> {
        Some(match (self, shape?) {
            (_, Shape::Parameter(..) | Shape::Projection(..) | Shape::Opaque(..)) => return None,
            (Self::Tuple, Shape::Tuple(_)) | (Self::FunctionPointer, Shape::Function { .. }) => {
                true
            }
            _ => false,
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::names::types) enum ContextualCallable {
    Function(TypeId, CallTrait),
    Source {
        parameters: List,
        result: TypeId,
        kind: CallTrait,
    },
}

impl ContextualCallable {
    pub(in crate::names::types) fn function_type(
        self,
        types: &mut Types,
        quantified: u32,
        substitute: &mut regions::substitute::Substituter,
    ) -> TypeId {
        match self {
            Self::Function(signature, _) => {
                substitute.merge_callable_binder(types, signature, quantified)
            }
            // The source tuple and Output already sit in the predicate's
            // binder. The contextual function replaces that binder rather
            // than adding a new one around its captured lifetimes.
            Self::Source {
                parameters, result, ..
            } => types.intern(Shape::Function {
                binders: quantified,
                parameters,
                result,
                unsafe_: false,
                abi: Abi::Rust,
                variadic: false,
            }),
        }
    }

    pub(in crate::names::types) fn kind(self) -> CallTrait {
        match self {
            Self::Function(_, kind) | Self::Source { kind, .. } => kind,
        }
    }
}

impl Checker<'_> {
    pub(in crate::names::types) fn contextual_call_signature(
        &self,
        predicates: impl IntoIterator<Item = Predicate> + Clone,
        subject: impl Fn(TypeId) -> bool,
    ) -> Option<(ContextualCallable, u32)> {
        self.direct_contextual_call_signature(predicates.clone(), &subject)
            .or_else(|| self.supertrait_contextual_call_signature(predicates, &subject))
    }

    fn direct_contextual_call_signature(
        &self,
        predicates: impl IntoIterator<Item = Predicate> + Clone,
        subject: &impl Fn(TypeId) -> bool,
    ) -> Option<(ContextualCallable, u32)> {
        let graph = self.graph;
        let types = &self.typed.types;
        let unbind = |predicate| match predicate {
            Predicate::ForAll(id) => {
                let clause = self.typed.quantified(id);
                (clause.predicate, clause.regions)
            }
            predicate => (predicate, 0),
        };
        let mut selected = None;
        let mut source_inputs = None;
        let mut source_kind = CallTrait::Once;
        for predicate in predicates.clone() {
            let (predicate, binders) = unbind(predicate);
            let Predicate::Trait(bound) = predicate else {
                continue;
            };
            if !subject(bound.subject) {
                continue;
            }
            let builtin = graph.call_trait(bound.definition);
            let source = if builtin.is_none() && graph.has_source_sysroot() {
                graph
                    .source_call_kind(bound.definition)
                    .map(|kind| (kind, false))
                    .or_else(|| {
                        graph
                            .source_async_call_kind(bound.definition)
                            .map(|kind| (kind, true))
                    })
            } else {
                None
            };
            if builtin.is_none() && source.is_none() {
                continue;
            }
            let [Argument::Type(input)] = types.arguments.get(bound.arguments) else {
                continue;
            };
            let input = input.concrete()?;
            if let Some(kind) = builtin
                && matches!(types.get(input), Shape::Function { .. })
            {
                // The strongest callable bound supplies the receiver kind
                // when several bounds describe the same signature.
                if let Some((ContextualCallable::Function(previous, _), depth)) = selected
                    && (previous != input || depth != binders)
                {
                    return None;
                }
                source_kind = source_kind.min(kind);
                selected = Some((ContextualCallable::Function(input, source_kind), binders));
            }
            if let Some((kind, asynchronous)) = source
                && let Shape::Tuple(parameters) = types.get(input)
            {
                source_kind = source_kind.min(kind);
                let inputs = (
                    bound.subject,
                    bound.arguments,
                    binders,
                    parameters,
                    asynchronous,
                );
                if source_inputs
                    .replace(inputs)
                    .is_some_and(|previous| previous != inputs)
                {
                    return None;
                }
            }
        }
        let Some((subject, inputs, binders, parameters, asynchronous)) = source_inputs else {
            return selected;
        };

        let output = graph.role(if asynchronous {
            Role::AsyncFnOnceOutput
        } else {
            Role::FnOnceOutput
        })?;
        let mut result = None;
        for predicate in predicates {
            let (predicate, scope) = unbind(predicate);
            if scope == binders
                && let Predicate::ProjectionEq(projection, expected) = predicate
                && types.get(projection) == Shape::Projection(output, subject, List::EMPTY, inputs)
                && result
                    .replace(expected)
                    .is_some_and(|previous| previous != expected)
            {
                return None;
            }
        }
        Some((
            ContextualCallable::Source {
                parameters,
                result: result?,
                kind: source_kind,
            },
            binders,
        ))
    }

    /// Walks parameterless supertrait chains (for example
    /// `trait MyFn: for<'a> Fn(&'a u8) -> &'a u8 {}`) when a direct call-trait
    /// bound is absent from the item's own predicates.
    fn supertrait_contextual_call_signature(
        &self,
        predicates: impl IntoIterator<Item = Predicate>,
        subject: &impl Fn(TypeId) -> bool,
    ) -> Option<(ContextualCallable, u32)> {
        let mut pending = Vec::new();
        let mut seen = crate::fasthash::HashSet::default();
        for predicate in predicates {
            if let Predicate::Trait(bound) = predicate
                && subject(bound.subject)
                && bound.arguments == List::EMPTY
                && bound.lifetimes == List::EMPTY
                && seen.insert(bound.definition)
            {
                pending.push(bound.definition);
            }
        }
        let types = &self.typed.types;
        let mut found: Option<(ContextualCallable, u32)> = None;
        while let Some(definition) = pending.pop() {
            let Some(schema) = self.typed.traits.schemas.get(&definition) else {
                continue;
            };
            let self_def = schema.self_def;
            let owner_preds = self.owner_predicates(definition);
            let is_self = |ty| matches!(types.get(ty), Shape::Parameter(def, _) if def == self_def);
            if let Some(candidate) = self.direct_contextual_call_signature(
                owner_preds.iter().map(|&(_, predicate)| predicate),
                &is_self,
            ) {
                let closed = match candidate.0 {
                    ContextualCallable::Function(ty, _) => !types.has_parameters(ty),
                    ContextualCallable::Source {
                        parameters, result, ..
                    } => {
                        !types.has_parameters(result)
                            && types
                                .lists
                                .get(parameters)
                                .iter()
                                .all(|&ty| !types.has_parameters(ty))
                    }
                };
                if closed {
                    if let Some(previous) = found
                        && previous != candidate
                    {
                        return None;
                    }
                    found = Some(candidate);
                }
            }
            for &(_, predicate) in owner_preds {
                if let Predicate::Trait(bound) = predicate
                    && matches!(types.get(bound.subject), Shape::Parameter(def, _) if def == self_def)
                    && bound.arguments == List::EMPTY
                    && bound.lifetimes == List::EMPTY
                    && seen.insert(bound.definition)
                {
                    pending.push(bound.definition);
                }
            }
            if let Some(edges) = self.typed.traits.supertraits.get(&definition) {
                for &(_, edge) in edges {
                    if edge.arguments == List::EMPTY
                        && edge.lifetimes == List::EMPTY
                        && seen.insert(edge.definition)
                    {
                        pending.push(edge.definition);
                    }
                }
            }
        }
        found
    }

    pub(in crate::names::types) fn builtin_copy_trait(
        &self,
        definition: DefId,
        subject: TypeId,
    ) -> bool {
        if self.graph.role(Role::Copy) == Some(definition) {
            self.typed.has_builtin_copy_clone(subject)
                || self.typed.types.has_nominal_copy_proof(subject)
        } else {
            self.graph.role(Role::Clone) == Some(definition)
                && self.typed.has_builtin_copy_clone(subject)
        }
    }

    pub(super) fn source_shape_marker(&self, definition: DefId) -> Option<ShapeMarker> {
        if self.graph.role(Role::Tuple) == Some(definition) {
            Some(ShapeMarker::Tuple)
        } else if self.graph.role(Role::FnPtr) == Some(definition) {
            Some(ShapeMarker::FunctionPointer)
        } else {
            None
        }
    }

    pub(in crate::names::types) fn is_call_output(&self, ty: TypeId) -> bool {
        matches!(self.typed.types.get(ty), Shape::Projection(member, ..)
            if self.graph.call_traits.as_ref().is_some_and(|headers| headers.output == member))
    }

    pub(super) fn source_builtin_output(&self, member: DefId, subject: TypeId) -> bool {
        self.graph.role(Role::FnOnceOutput) == Some(member)
            && matches!(
                self.typed.types.get(subject),
                Shape::Item(..) | Shape::Function { .. } | Shape::Closure(..)
            )
    }

    pub(super) fn is_builtin_call_output(&self, ty: TypeId) -> bool {
        self.is_call_output(ty)
            || matches!(self.typed.types.get(ty), Shape::Projection(member, subject, ..)
                if self.source_builtin_output(member, subject))
    }

    pub(in crate::names::types) fn call_output_predicate(
        &self,
        predicate: Predicate,
    ) -> Option<TypeId> {
        match predicate {
            Predicate::ProjectionEq(ty, _) | Predicate::Capability(ty, ..)
                if self.is_call_output(ty) =>
            {
                Some(ty)
            }
            _ => None,
        }
    }

    pub(in crate::names::types) fn owner_has_call_output(&self, owner: DefId) -> bool {
        self.graph.call_traits.is_some()
            && self.owner_predicates(owner).iter().any(|&(_, predicate)| {
                let Predicate::ForAll(id) = predicate else {
                    return false;
                };
                let predicate = self.typed.quantified(id).predicate;
                matches!(predicate, Predicate::ProjectionEq(..))
                    && self.call_output_predicate(predicate).is_some()
            })
    }

    pub(in crate::names::types) fn validate_call_result_bounds(
        &mut self,
        signatures: bool,
    ) -> Result<()> {
        if !self.inspect_generics || self.graph.call_traits.is_none() {
            return Ok(());
        }
        let call_result = |predicate| {
            let clause = match predicate {
                Predicate::ForAll(id) => self.typed.quantified(id),
                _ => regions::quantified::Clause {
                    regions: 0,
                    predicate,
                },
            };
            match clause.predicate {
                Predicate::Capability(ty, regions::Capability::Sized, _)
                    if self.is_call_output(ty) =>
                {
                    Some(clause)
                }
                _ => None,
            }
        };
        let mut bounds: Vec<_> = self
            .typed
            .contracts
            .signatures
            .keys()
            .chain(
                (!signatures)
                    .then(|| {
                        self.typed
                            .associated
                            .predicates
                            .keys()
                            .chain(self.typed.contracts.nominals.keys())
                    })
                    .into_iter()
                    .flatten(),
            )
            .flat_map(|&owner| {
                self.owner_predicates(owner).iter().enumerate().filter_map(
                    move |(index, &(site, predicate))| {
                        call_result(predicate).map(|clause| (owner, index, site, clause))
                    },
                )
            })
            .filter_map(|(owner, index, site, clause)| {
                let enclosing = self.call_signature_enclosing(owner, site);
                ((enclosing != 0) == signatures).then_some((owner, index, site, clause, enclosing))
            })
            .collect();
        bounds.sort_unstable_by_key(|&(owner, index, ..)| (owner, index));
        bounds.dedup_by_key(|item| (item.0, item.1));
        let mut assumptions = traits::Assumptions::default();
        let mut solver = traits::TraitProof::default();
        let mut substitutions = regions::substitute::Substituter::default();
        let mut lifetimes = Vec::new();
        let mut previous = None;
        for (owner, _, site, clause, mut enclosing) in bounds {
            if previous != Some(owner) {
                assumptions.clear();
                let source = self.graph.def(owner).source_site()?;
                assumptions.extend_owner(self, owner, source, None)?;
                previous = Some(owner);
            }
            let types = &self.typed.types;
            if let Some(Shape::Aggregate(_, _, regions, _)) =
                self.typed.definitions[owner.index()].map(|ty| types.get(ty))
            {
                enclosing = u32::try_from(types.region_lists.get(regions).len())?;
            }
            solver.check_call_result_bound(
                self,
                site,
                &assumptions,
                clause,
                enclosing,
                (&mut lifetimes, &mut substitutions),
            )?;
        }
        Ok(())
    }

    fn call_signature_enclosing(&self, owner: DefId, source: Site) -> u32 {
        let Some(site) = self
            .graph
            .def(owner)
            .site
            .filter(|site| site.file == source.file)
        else {
            return 0;
        };
        let types = &self.typed.types;
        let Some(Shape::Item(_, signature, ..)) =
            self.typed.definitions[owner.index()].map(|ty| types.get(ty))
        else {
            return 0;
        };
        // A method receives a copy of its enclosing impl's predicates.
        // Their local binders belong to the impl's declaration scope.
        let [item, bound] = [self.span(site), self.span(source)];
        match types.get(signature) {
            Shape::Function { binders, .. }
                if item.start <= bound.start && bound.end <= item.end =>
            {
                binders
            }
            _ => 0,
        }
    }

    pub(in crate::names::types::declarations) fn reserve_call_trait_types(
        &mut self,
    ) -> FactResult<()> {
        let Some(headers) = self.graph.call_traits.as_deref().filter(|_| {
            self.inspect_generics
                || self.for_lowir
                || self.listing.types && self.graph.syntax_features.trait_objects
        }) else {
            return Ok(());
        };
        let types = &mut self.typed.types;
        for kind in CallTrait::ALL.into_iter().rev() {
            let definition = headers.definitions[kind as usize];
            let (self_def, args_def) = headers.parameters[kind as usize];
            let subject = types.parameter(self_def, false, false, false);
            let tuple = types.parameter(args_def, true, false, false);
            types.parameter_origins.insert(self_def, (self_def, 0));
            types.parameter_origins.insert(args_def, (definition, 0));
            self.typed.definitions[self_def.index()] = Some(subject);
            self.typed.definitions[args_def.index()] = Some(tuple);
            if kind == CallTrait::Once {
                let arguments = types.arguments.intern(&[Argument::Type(tuple.into())]);
                let application = Application {
                    definition,
                    subject,
                    lifetimes: List::EMPTY,
                    arguments,
                };
                // Standalone programs can name F::Output even when no
                // source trait has registered an associated type.
                self.typed
                    .traits
                    .results
                    .get_or_insert_with(Box::default)
                    .reserve_library_member(self.graph, types, definition, headers.output, true);
                let projection = types.formal_projection(
                    headers.output,
                    application,
                    (List::EMPTY, List::EMPTY),
                )?;
                self.typed.definitions[headers.output.index()] = Some(projection);
            }
        }
        Ok(())
    }

    pub(in crate::names::types) fn has_trait_predicates(&self) -> bool {
        !self.typed.traits.identities.is_empty()
            || self.graph.call_traits.is_some()
            || self.graph.auto_markers.is_some()
    }

    pub(in crate::names::types) fn trait_bound_identity(&self, definition: DefId) -> bool {
        self.typed.traits.schemas.contains_key(&definition)
            || self.graph.call_trait(definition).is_some()
            || self.graph.auto_marker(definition).is_some()
    }
}

impl TypedCrate {
    pub(in crate::names::types) fn has_builtin_copy_clone(&self, ty: TypeId) -> bool {
        matches!(
            self.types.get(ty),
            Shape::Item(..) | Shape::Function { .. } | Shape::Pattern(..)
        )
    }
}

impl Annotation<'_, '_> {
    // Only a bound spells the unstable angle-bracket form. In a
    // qualified path the tuple names the trait whose item is selected.
    pub(in crate::names::types::declarations) fn check_call_bound_syntax(
        &self,
        path: Site,
        definition: DefId,
    ) -> Result<()> {
        use crate::syntax::configuration::ABI_RUST_CALL;
        if self.checker.graph.source_call_trait(definition)
            && matches!(
                self.checker.syntax(self.call_trait_segment(path)),
                Syntax::Applied(_, _, _, false)
            )
            && self.checker.features.callable_abis & ABI_RUST_CALL == 0
            && !self
                .checker
                .graph
                .expansion
                .as_ref()
                .is_some_and(|expansion| {
                    expansion.allows_callable_abi_at(
                        path.file,
                        self.checker.span(path).start,
                        ABI_RUST_CALL,
                    )
                })
        {
            return Err(self.checker.error(
                path,
                "angle-bracket call trait bounds require unboxed_closures",
            ));
        }
        Ok(())
    }

    pub(in crate::names::types::declarations) fn source_call_bound_output(
        &self,
        site: Site,
        definition: DefId,
    ) -> Option<DefId> {
        let graph = self.checker.graph;
        if !matches!(
            self.checker.syntax(self.call_trait_segment(site)),
            Syntax::Applied(_, _, _, true)
        ) {
            return None;
        }
        if graph.source_async_call_kind(definition).is_some() {
            graph.role(Role::AsyncFnOnceOutput)
        } else if graph.source_call_trait(definition) {
            graph.role(Role::FnOnceOutput)
        } else {
            None
        }
    }

    pub(in crate::names::types::declarations) fn lower_call_trait_bound(
        &mut self,
        (bound, source): (Site, Site),
        subject: TypeId,
        (definition, source_output): (DefId, Option<DefId>),
        template: Option<(DefId, TypeId)>,
        object: bool,
    ) -> Result<()> {
        self.lower_call_trait_bound_with(
            (bound, source),
            subject,
            (definition, source_output),
            template,
            object,
            None,
        )
    }

    pub(in crate::names::types::declarations) fn lower_object_call_trait_bound(
        &mut self,
        (bound, source): (Site, Site),
        subject: TypeId,
        (definition, source_output): (DefId, Option<DefId>),
        template: Option<(DefId, TypeId)>,
        deferred_equations: &mut Vec<(Option<u32>, TypeId, Term)>,
    ) -> Result<()> {
        self.lower_call_trait_bound_with(
            (bound, source),
            subject,
            (definition, source_output),
            template,
            true,
            Some(deferred_equations),
        )
    }

    fn lower_call_trait_bound_with(
        &mut self,
        (bound, source): (Site, Site),
        mut subject: TypeId,
        (definition, source_output): (DefId, Option<DefId>),
        template: Option<(DefId, TypeId)>,
        object: bool,
        deferred_equations: Option<&mut Vec<(Option<u32>, TypeId, Term)>>,
    ) -> Result<()> {
        let signature = self.call_trait_syntax(source)?;
        let explicit = self.quantifier_frame != 0 && self.quantifier_frame == self.frames.len();
        let binder = if explicit {
            Some(
                self.frames
                    .pop()
                    .ok_or(Missing("explicit call trait binder"))?,
            )
        } else {
            None
        };
        let previous = std::mem::replace(
            &mut self.projection_requirement,
            ProjectionRequirement::Bound(source),
        );
        let parts = self.signature_parts(signature, 0, Children::default(), binder);
        self.projection_requirement = previous;
        let (mut parts, mut binder) = parts?;
        let Shape::Function { result, .. } = parts.shape else {
            unreachable!()
        };
        if self.checker.for_lowir && source_output.is_none() {
            let types = &self.checker.typed.types;
            let independent_receiver = !explicit
                || !regions::types::Walk::default()
                    .summary(&self.checker.typed, subject)
                    .free
                    .iter()
                    .any(|region| matches!(region, Region::Bound { depth: 0, .. }));
            if independent_receiver
                || parts
                    .inputs
                    .iter()
                    .copied()
                    .chain([result])
                    .any(|ty| ty.concrete().is_none_or(|ty| types.contains_projection(ty)))
            {
                // Keep input and output in a single constraint. A callable
                // can then determine its caller's result during inference,
                // with the same binder relating the arguments and the result.
                if explicit {
                    binder.mode = super::super::LifetimeMode::Predicate;
                    self.frames.push(binder);
                } else if binder.names.is_empty() {
                    self.normalize_captured_pointer_equations(&mut parts)?;
                }
                let mut signature = self.structure(parts.shape, &parts.inputs);
                if explicit {
                    // The written binder moved into the function signature.
                    // The surrounding predicate still has its own frame;
                    // references to the declaration pass through both.
                    let types = &mut self.checker.typed.types;
                    self.substitutions.reset();
                    signature = self
                        .substitutions
                        .rewrite(
                            types,
                            signature.resolved_type()?,
                            0,
                            &super::super::quantified::shift_trait_subject,
                        )
                        .into();
                    self.substitutions.reset();
                }
                let arguments = self
                    .checker
                    .typed
                    .types
                    .arguments
                    .intern(&[Argument::Type(signature)]);
                self.predicates.push((
                    bound,
                    Predicate::Trait(Application {
                        definition,
                        subject,
                        lifetimes: List::EMPTY,
                        arguments,
                    }),
                ));
                self.retain_trait_predicate_template(template);
                return Ok(());
            }
        }
        let count = binder.next;
        if explicit {
            binder.mode = super::super::LifetimeMode::Predicate;
            self.frames.push(binder);
        }
        let inputs: Vec<_> = parts
            .inputs
            .into_iter()
            .map(|input| {
                input
                    .concrete()
                    .ok_or_else(|| self.checker.error(source, "type annotations needed"))
            })
            .collect::<Result<_>>()?;
        let concrete_result = match result.concrete() {
            Some(concrete) => Some(concrete),
            None if self.local && deferred_equations.is_some() => None,
            None => return Err(self.checker.error(source, "type annotations needed")),
        };
        let types = &mut self.checker.typed.types;
        if !explicit {
            self.substitutions.reset();
            subject =
                self.substitutions
                    .rewrite(types, subject, 0, &|region, inner| match region {
                        Region::Bound { depth, .. } if depth >= inner => {
                            regions::substitute::shift(region, 1)
                        }
                        _ => region,
                    });
        }
        let headers = self.checker.graph.call_traits.as_deref();
        let output = source_output
            .or_else(|| headers.map(|header| header.output))
            .ok_or(Missing("call trait output"))?;
        let mut projection_subject = subject;
        if object && let Some(kind) = self.checker.graph.call_trait(definition) {
            let (self_def, args_def) = headers.ok_or(Missing("headers"))?.parameters[kind as usize];
            projection_subject = self.checker.typed.definitions[self_def.index()]
                .ok_or(Missing("type of a resolved definition"))?;
            let argument = self.checker.typed.definitions[args_def.index()]
                .ok_or(Missing("type of a resolved definition"))?;
            let arguments = types.arguments.intern(&[argument.into()]);
            types.intern(Shape::Projection(
                output,
                projection_subject,
                List::EMPTY,
                arguments,
            ));
        }
        let tuple = if inputs.is_empty() {
            store::UNIT
        } else {
            let list = types.lists.intern(&inputs);
            types.intern(Shape::Tuple(list))
        };
        let arguments = types.arguments.intern(&[Argument::Type(tuple.into())]);
        let application = Application {
            definition,
            subject,
            lifetimes: List::EMPTY,
            arguments,
        };
        let projection = types.intern(Shape::Projection(
            output,
            projection_subject,
            List::EMPTY,
            arguments,
        ));
        self.checker.typed.note_result_equation();
        let start = self.predicates.len();
        self.predicates.push((bound, Predicate::Trait(application)));
        self.retain_trait_predicate_template(template);
        if let Some(concrete) = concrete_result {
            self.predicates
                .push((source, Predicate::ProjectionEq(projection, concrete)));
        }
        if self.checker.inspect_generics && source_output.is_none() {
            // Inspection publishes each consequence and its proof. LowIR
            // derives the weaker callable premises when it builds a scope,
            // and the Output declaration already guarantees Sized.
            let kind = self
                .checker
                .graph
                .call_trait(definition)
                .ok_or(Missing("callable trait"))?;
            for &definition in &headers.ok_or(Missing("headers"))?.definitions[kind as usize + 1..]
            {
                self.predicates.push((
                    bound,
                    Predicate::Trait(Application {
                        definition,
                        ..application
                    }),
                ));
            }
            self.predicates.push((
                bound,
                Predicate::Capability(
                    projection,
                    regions::Capability::Sized,
                    regions::CapabilityCause::TraitResult,
                ),
            ));
        }
        if !explicit {
            for (_, predicate) in &mut self.predicates[start..] {
                let clause = regions::quantified::Clause {
                    regions: count,
                    predicate: *predicate,
                };
                *predicate = (source_output.is_some() && count == 0)
                    .then(|| {
                        clause.independent(&mut self.checker.typed.types, &mut self.substitutions)
                    })
                    .flatten()
                    .unwrap_or_else(|| self.checker.typed.intern_quantified(clause));
            }
        }
        if concrete_result.is_none()
            && let Some(deferred) = deferred_equations
        {
            self.record_deferred_callable_equation(
                (source, explicit, count, start),
                (output, projection_subject, projection, result),
                deferred,
            )?;
        }
        if !object
            && source_output.is_some()
            && let Syntax::Bound(_, _, _, qualifier) = self.checker.syntax(bound)
        {
            let application = if let Predicate::Trait(independent) = self.predicates[start].1 {
                independent
            } else {
                application
            };
            self.checker.record_const_bound(
                self.projection_owner,
                bound,
                qualifier,
                application,
                false,
            )?;
        }
        Ok(())
    }

    fn record_deferred_callable_equation(
        &mut self,
        (source, explicit, count, start): (Site, bool, u32, usize),
        (output, projection_subject, projection, result): (DefId, TypeId, TypeId, Term),
        deferred: &mut Vec<(Option<u32>, TypeId, Term)>,
    ) -> Result<()> {
        let (eq_binders, eq_projection) = if explicit {
            (None, projection)
        } else {
            match self.predicates[start].1 {
                Predicate::Trait(lowered) => {
                    if self
                        .terms
                        .has_free_bound_regions(&self.checker.typed.types, result)
                        .map_err(|failure| self.checker.error(source, failure.message()))?
                    {
                        return Err(self.checker.error(source, "type annotations needed"));
                    }
                    let lowered_projection = self.checker.typed.types.intern(Shape::Projection(
                        output,
                        projection_subject,
                        List::EMPTY,
                        lowered.arguments,
                    ));
                    (Some(0), lowered_projection)
                }
                Predicate::ForAll(clause) => (
                    Some(self.checker.typed.quantified(clause).regions),
                    projection,
                ),
                _ => (Some(count), projection),
            }
        };
        deferred.push((eq_binders, eq_projection, result));
        Ok(())
    }

    pub(super) fn call_trait_application(
        &mut self,
        site: Site,
        subject: TypeId,
        definition: DefId,
    ) -> Result<Application> {
        self.lower_call_trait_application(self.call_trait_syntax(site)?, subject, definition, None)
    }

    pub(super) fn call_trait_application_with_binder(
        &mut self,
        site: Site,
        subject: TypeId,
        definition: DefId,
        binder: Option<super::super::Binder>,
    ) -> Result<Application> {
        let mut syntax = self.call_trait_syntax(site)?;
        syntax.kind = SignatureKind::CallableObject;
        self.lower_call_trait_application(syntax, subject, definition, binder)
    }

    fn lower_call_trait_application(
        &mut self,
        syntax: Signature,
        subject: TypeId,
        definition: DefId,
        binder: Option<super::super::Binder>,
    ) -> Result<Application> {
        let (signature, _, _) = self.signature(syntax, 0, Children::default(), binder)?;
        Ok(Application {
            definition,
            subject,
            lifetimes: List::EMPTY,
            arguments: self
                .checker
                .typed
                .types
                .arguments
                .intern(&[Argument::Type(signature)]),
        })
    }

    fn call_trait_segment(&self, site: Site) -> Site {
        match self.checker.syntax(site) {
            Syntax::Path(_, segments) => {
                self.checker.children(site, segments).last().unwrap_or(site)
            }
            _ => site,
        }
    }

    fn call_trait_syntax(&self, site: Site) -> Result<Signature> {
        let segment = self.call_trait_segment(site);
        let Syntax::Applied(_, parameters, result, true) = self.checker.syntax(segment) else {
            return Err(self
                .checker
                .error(site, "call trait requires parenthesized arguments"));
        };
        let parameters = self
            .checker
            .children(segment, parameters)
            .map(InputType::Annotation)
            .collect();
        Ok(Signature {
            source: site,
            generics: Children::default(),
            parameters,
            result: result.map(|node| segment.child(node)),
            unsafe_: false,
            abi: Abi::Rust,
            variadic: false,
            asynchronous: false,
            kind: SignatureKind::Pointer,
            receiver_parameters: None,
            declaration: None,
        })
    }
}
