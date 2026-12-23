mod covariant_constructors;
mod folded;
mod formation_sites;

pub(super) use folded::{BoundEquationTemplates, FoldedCalls};
pub(super) use formation_sites::NominalFormationSites;

use crate::names::types::regions::substitute;
use crate::syntax::items::GenericKind;

use super::super::declarations::traits::TraitProof;
use super::super::declarations::traits::projections::{ProjectionInputs, ProjectionSubstitution};
use super::super::declarations::{
    Annotation,
    generics::{
        Argument, CLONE, COPY, ConstArgument, split_path_arguments, split_qualifier_arguments,
    },
};
use super::super::store::List;
use super::{
    BlockFlavor, Body, Capability, CapabilityCause, Checker, Children, Class, DefId, HashMap, Kind,
    Missing, NodeId, NodeLink, Predicate, Primitive, Region, RegionFact, RegionOrigin, Result,
    Shape, Site, Span, Syntax, Term, Terms, TypeId, TypedCrate, UNIT, UnaryOp, Value, declarations,
};
use crate::fasthash::HashSet;
use std::borrow::Cow;
use std::cmp::Reverse;

#[derive(Default)]
pub(super) struct ConstBoundWork {
    checked: HashSet<(DefId, List, List)>,
    pub(super) proof: TraitProof,
    pub(super) terms: Terms,
}

#[derive(Default)]
pub(super) struct NominalBindingSources {
    pending: Vec<NominalBinding>,
    active: Vec<NominalBinding>,
}

struct NominalBinding {
    items: std::ops::Range<usize>,
    source: Site,
    term: Term,
    ty: Option<TypeId>,
}

impl NominalBindingSources {
    fn prepare(&mut self) {
        // Bindings are discovered inside out. Open enclosing initializers
        // first, including bindings with the same generic item range.
        self.pending
            .sort_by_key(|binding| (Reverse(binding.items.start), binding.items.end));
    }

    fn source(
        &mut self,
        body: &mut Body<'_, '_>,
        index: usize,
        ty: TypeId,
    ) -> Result<Option<Site>> {
        while self
            .active
            .last()
            .is_some_and(|binding| binding.items.end <= index)
        {
            self.active.pop();
        }
        while self
            .pending
            .last()
            .is_some_and(|binding| binding.items.start <= index)
        {
            let binding = self.pending.pop().ok_or(Missing("pending obligation"))?;
            if index < binding.items.end {
                self.active.push(binding);
            }
        }
        for binding in &mut self.active {
            if binding.ty.is_none() {
                binding.ty = body
                    .scratch
                    .terms
                    .finish_known(&mut body.checker.typed.types, binding.term)
                    .map_err(|error| body.checker.error(binding.source, error.message()))?;
            }
            if binding.ty == Some(ty) {
                return Ok(Some(binding.source));
            }
        }
        Ok(None)
    }
}

#[derive(Clone, Copy)]
pub(super) enum NominalValue {
    Path,
    Unit,
    Constant(crate::names::NameId),
    Record {
        literal: Site,
        expected: Option<Term>,
        defer_fields: bool,
        borrowed_initializer: bool,
    },
}

#[derive(Clone, Copy)]
pub(super) enum NominalFieldUse {
    Read,
    Open(Option<Term>),
    ForwardedStorage,
}

#[derive(Clone, Copy)]
pub(super) enum NominalRequirementContext {
    Annotation(Option<CapabilityCause>),
    Value {
        capability_site: Option<Site>,
        trait_binding: Option<Site>,
    },
}

impl Body<'_, '_> {
    pub(super) fn scoped_constructor_context(&mut self, hint: Term) -> Option<TypeId> {
        if !self.checker.listing.semantics || !self.scratch.trait_work.has_universal_aliases() {
            return None;
        }
        let (hint, shape) = self.shape(hint);
        hint.concrete().filter(|&ty| {
            self.checker.generics.has_nominal_trait_bounds(shape)
                && self.checker.typed.types.has_regions(ty)
        })
    }

    pub(super) fn prepare_constructor_annotation(
        &mut self,
        index: usize,
        value: Site,
        hint: Term,
    ) -> Result<()> {
        let Some(hint) = self.scoped_constructor_context(hint) else {
            return Ok(());
        };
        let value = self.transparent(value);
        let Syntax::Call(callee, _) = self.checker.syntax(value) else {
            return Ok(());
        };
        if !self.call_has_constructor_context(self.transparent(value.child(callee))) {
            return Ok(());
        }
        let root = self.scratch.annotation_roots[index];
        let (source, _) = self.scratch.annotations[root.index as usize];
        if matches!(self.checker.syntax(source), Syntax::Name | Syntax::Path(..)) {
            // The written application supplies the constructor's context. Its
            // bounds are independent of the callable and its produced value.
            self.require_nominal_capabilities(
                source,
                hint,
                NominalRequirementContext::Annotation(Some(root.capability)),
            )?;
            self.scratch.annotation_roots[index].nominal_checked = true;
        }
        Ok(())
    }

    pub(super) fn contextual_generic_constructor(
        &mut self,
        site: Site,
        def: DefId,
        item: Term,
    ) -> Result<Option<Term>> {
        if !self.checker.listing.semantics || self.direct_callee != Some(site) {
            return Ok(None);
        }
        let Some((call, expected)) = self.constructor_hint else {
            return Ok(None);
        };
        if !self
            .checker
            .typed
            .aggregates
            .constructors
            .contains_key(&def)
        {
            return Ok(None);
        }
        if let Some(item) =
            self.contextual_projected_constructor(site, call, def, item, expected)?
        {
            return Ok(Some(item));
        }
        let (expected, shape) = self.shape(expected);
        let (Some(expected), Some(Shape::Aggregate(owner, _, regions, arguments))) =
            (expected.concrete(), shape)
        else {
            return Ok(None);
        };
        let inherent_result = self.inherent_owner.is_some_and(|implementation| {
            self.return_type == Some(expected.into())
                && self.checker.typed.definitions[implementation.index()] == Some(expected)
        });
        let constant_result = self.initializer.is_some_and(|member| {
            self.checker.typed.definitions[member.index()] == Some(expected)
                && self
                    .checker
                    .typed
                    .traits
                    .constants
                    .as_ref()
                    .is_some_and(|constants| constants.has_scoped_initializer(member))
        });
        if self.generic_owner(def) != owner
            || regions == List::EMPTY
            || arguments == List::EMPTY
            || !(inherent_result
                || constant_result
                || self.scratch.trait_work.has_universal_aliases()
                    && self.checker.generics.has_nominal_trait_bounds(shape))
        {
            return Ok(None);
        }
        let types = &self.checker.typed.types;
        let Some(Shape::Item(_, template, _, _)) = item.concrete().map(|item| types.get(item))
        else {
            return Ok(None);
        };
        let variant = self.checker.graph.def(def).kind == Kind::Variant;
        let (written_regions, written_arguments) =
            split_path_arguments(self.checker, site, variant)?;
        if !written_regions.is_empty() || !written_arguments.is_empty() {
            return Ok(None);
        }
        let mut arguments = self.checker.typed.types.arguments.get(arguments).to_vec();
        if self.scratch.trait_work.has_universal_aliases() {
            self.alias_callable_type_arguments(&mut arguments);
        }
        let count = self.checker.typed.types.region_lists.get(regions).len();
        self.scratch.call_binders.clear();
        for _ in 0..count {
            let region = self.region_var(site, RegionOrigin::ItemArgument);
            self.scratch.call_binders.push(region);
        }
        self.retain_constructor_input_schema(template);
        if inherent_result || constant_result {
            self.retain_universal_aliases(call);
        }
        self.inherent_receiver_context(expected)?;
        let signature = self.apply_constructor_context(site, template, owner, &arguments)?;
        let signature = signature.resolved_type()?;
        self.require_predicate(site, Predicate::WellFormed(signature));
        let types = &mut self.checker.typed.types;
        let lifetimes = types.region_lists.intern(&self.scratch.call_binders);
        let arguments = types.arguments.intern(&arguments);
        let item = types
            .intern(Shape::Item(def, signature, arguments, lifetimes))
            .into();
        self.scratch.generic_items.push((site, item));
        Ok(Some(item))
    }

    fn retain_constructor_input_schema(&mut self, template: TypeId) {
        let types = &mut self.checker.typed.types;
        let Shape::Function { parameters, .. } = types.get(template) else {
            unreachable!();
        };
        for position in 0..types.lists.get(parameters).len() {
            let parameter = types.lists.get(parameters)[position];
            if let Shape::Reference(mutable, Region::Bound { depth: 0, index }, referent) =
                types.get(parameter)
            {
                // Keep the constructor's input-side lifetime schema in the
                // call scope before applying the contextual type arguments.
                let region = self.scratch.call_binders[index as usize];
                types.intern(Shape::Reference(mutable, region, referent));
            }
        }
    }

    fn apply_constructor_context(
        &mut self,
        site: Site,
        template: TypeId,
        owner: DefId,
        arguments: &[Argument],
    ) -> Result<Term> {
        let types = &mut self.checker.typed.types;
        let terms = &mut self.scratch.terms;
        let generics = &self.checker.generics;
        declarations::generics::substitute::Substitute::new(
            types,
            terms,
            self.checker.graph,
            site,
            |parameter| generics.argument(owner, arguments, parameter),
        )
        .specialize_early_signature(
            template,
            &self.scratch.call_binders,
            (0, false),
            &mut self.scratch.call_substitution,
        )
    }

    pub(super) fn generic_item(
        &mut self,
        site: Site,
        def: DefId,
        item: Term,
        prepared: Option<Vec<Argument>>,
        expected: Option<Term>,
    ) -> Result<Term> {
        let Some(Shape::Item(_, signature, _, lifetimes)) = self.shape(item).1 else {
            return Ok(item);
        };
        let owner = self.generic_owner(def);
        let projected_constructor = signature
            .concrete()
            .is_some_and(|signature| self.projected_constructor(owner, signature));
        if !self.checker.parameterized(owner) && !projected_constructor {
            return Ok(item);
        }
        let variant = self.checker.graph.def(def).kind == crate::names::Kind::Variant;
        let (written, explicit) = split_path_arguments(self.checker, site, variant)?;
        let mut arguments = match prepared {
            Some(arguments) => arguments,
            // A tuple constructor takes its arguments from the nominal
            // declaration. With a turbofish, trailing defaults apply
            // even when no field mentions the omitted parameter.
            None if owner != def && !explicit.is_empty() => {
                self.nominal_value_arguments(site, owner, &explicit, lifetimes)?
            }
            None => self.value_arguments(site, owner, &explicit)?,
        };
        let direct = self.direct_callee == Some(site);
        if direct && explicit.is_empty() {
            self.apply_legacy_const_operands(site, owner, &mut arguments)?;
        }
        let projected = self.checker.has_projected_signature(owner);
        let captures_caller = projected && self.open_projected_type_captures(site, &mut arguments);
        if self.checker.inspect_traits
            && !captures_caller
            && !explicit.is_empty()
            && let Some(expected) = expected
            && let Some(initializer) = self.callable_alias_initializer(expected)?
            && arguments.iter().take(explicit.len()).any(|argument| {
                matches!(*argument, Argument::Type(term) if term.concrete().is_some_and(|ty|
                    has_caller_region(&self.checker.typed, &mut self.scratch.region_types, ty)))
            })
        {
            self.retain_universal_aliases(initializer);
            self.alias_callable_type_arguments(&mut arguments);
        }
        if !captures_caller
            && direct
            && self.checker.listing.semantics
            && !written.is_empty()
            && self.has_written_callable_lifetimes(lifetimes)
        {
            self.alias_callable_type_arguments(&mut arguments);
        }
        if projected_constructor && direct {
            self.constrain_projected_constructor(site, owner, &arguments)?;
        }
        if direct
            && (self.checker.has_captured_subject_equations(def)
                || self.checker.quantified_signature_captures(def) == Some(true))
        {
            self.open_callable_equations(site, def, &arguments)?;
        }
        if let Some(item) = self.specialize_deferred_folded_item(
            site,
            (def, item, signature, lifetimes),
            &arguments,
        )? {
            self.scratch.generic_items.push((site, item));
            return Ok(item);
        }
        let template = signature.resolved_type()?;
        let defer_binder = self.checker.typed.types.has_regions(template)
            && (!self.checker.inspect_traits
                || matches!(
                    self.checker.typed.types.get(template),
                    Shape::Function { binders: 1.., .. }
                ) && (!self.checker.early_projected_signature(owner)
                    || !arguments.iter().all(|argument| match *argument {
                        Argument::Type(ty) => ty.concrete().is_some(),
                        Argument::Const(value) => !matches!(value, ConstArgument::Infer(_)),
                    })));
        let deferred_projection = direct && (projected_constructor || projected && defer_binder);
        let signature = if deferred_projection {
            // These projections need the invocation's opened lifetimes.
            template.into()
        } else if direct && projected && self.checker.inspect_generics && lifetimes != List::EMPTY {
            self.specialize_function_signature(
                site,
                owner,
                template,
                &arguments,
                (false, lifetimes),
            )?
        } else {
            self.apply_function_arguments(site, owner, template, &arguments)?
        };
        if self.explicit_projection_call(site) {
            self.retain_captured_callable_use(site, signature);
        }
        let item = self
            .scratch
            .terms
            .item(def, signature, lifetimes, &arguments);
        if deferred_projection {
            self.scratch
                .unopened_projected_items
                .get_or_insert_with(Box::default)
                .insert(item);
        }
        if self.checker.for_lowir
            && projected
            && !direct
            && let Some(work) = self.scratch.local_projections.pending.as_mut()
        {
            work.record_projected_item(item, site);
        }
        self.scratch.template_signatures.insert(item, template);
        if let Some(calls) = &mut self.scratch.local_projections.captured_signature_calls
            && calls.sites.contains_key(&site)
        {
            calls
                .items
                .push(u32::try_from(self.scratch.generic_items.len())?);
        }
        self.scratch.generic_items.push((site, item));
        Ok(item)
    }

    fn check_manually_drop_arguments(&self, member: Site) -> Result<()> {
        let (lifetimes, arguments) = declarations::generics::split_arguments(self.checker, member)?;
        if !lifetimes.is_empty() || !arguments.is_empty() {
            return Err(self
                .checker
                .error(member, "incorrect number of type and const arguments"));
        }
        Ok(())
    }

    pub(super) fn manually_drop_method(
        &mut self,
        site: Site,
        member: Site,
        subject: Term,
    ) -> Result<Option<Value>> {
        let Some((manual, _)) = self.checker.graph.manually_drop.as_deref().copied() else {
            return Ok(None);
        };
        if self.method_name(member) != Some(self.checker.graph.def(manual.new).name) {
            return Ok(None);
        }
        let (root, Some(Shape::Aggregate(def, _, _, args))) = self.shape(subject) else {
            return Ok(None);
        };
        if def != manual.definition {
            return Ok(None);
        }
        self.check_manually_drop_arguments(member)?;
        let args = if root.concrete().is_some() {
            self.checker.typed.types.arguments.get(args)
        } else {
            self.scratch.terms.deferred_arguments(args)
        };
        let args = args.to_vec();
        self.checker.references.insert(site, manual.new);
        self.record_path_binding(site, manual.new);
        let item = self.checker.typed.definition_type(manual.new)?;
        self.generic_item(site, manual.new, item.into(), Some(args), None)
            .map(Value::new)
            .map(Some)
    }

    pub(super) fn open_projected_type_captures(
        &mut self,
        site: Site,
        arguments: &mut [Argument],
    ) -> bool {
        if self.scratch.trait_work.universal_count == 0
            || !arguments.iter().any(|&argument| {
                matches!(argument, Argument::Type(term) if term.concrete().is_some_and(|ty|
                    has_caller_region(&self.checker.typed, &mut self.scratch.region_types, ty)))
            })
        {
            return false;
        }
        self.open_dispatch_aliases(site);
        self.alias_callable_type_arguments(arguments);
        true
    }

    fn projected_constructor(&self, owner: DefId, signature: TypeId) -> bool {
        self.checker.typed.types.contains_projection(signature)
            && matches!(
                self.checker.graph.def(owner).kind,
                Kind::Struct | Kind::Enum
            )
    }

    fn constrain_projected_constructor(
        &mut self,
        site: Site,
        owner: DefId,
        arguments: &[Argument],
    ) -> Result<()> {
        if let Some((_, hint)) = self.constructor_hint
            && let Some(Shape::Aggregate(expected, index, regions, _)) = self.shape(hint).1
            && expected == owner
        {
            // Settle the constructor's type and const arguments before
            // lowering its projected fields. The result coercion owns the
            // relation between the constructor and context lifetimes.
            let applied = self.scratch.terms.nominal(
                &mut self.checker.typed.types,
                owner,
                index,
                regions,
                arguments,
            );
            self.unify(applied, hint, site)?;
        }
        Ok(())
    }

    pub(super) fn generic_owner(&self, def: DefId) -> DefId {
        let typed = &self.checker.typed;
        if let Some(&(ty, _)) = typed.aggregates.constructors.get(&def)
            && let Shape::Aggregate(owner, _, _, _) = typed.types.get(ty)
        {
            return owner;
        }
        def
    }

    fn apply_legacy_const_operands(
        &mut self,
        site: Site,
        owner: DefId,
        arguments: &mut [Argument],
    ) -> Result<()> {
        let Some(operands) = self
            .checker
            .graph
            .legacy_metadata
            .as_ref()
            .and_then(|legacy| legacy.operands.get(&site))
        else {
            return Ok(());
        };
        let target = self.checker.generics.range(owner);
        let parameters = self.checker.generics.parameters[target]
            .iter()
            .zip(arguments)
            .filter(|(parameter, _)| matches!(parameter.kind, GenericKind::Const))
            .map(|(parameter, argument)| (parameter.def, argument))
            .collect::<Vec<_>>();
        if operands.len() != parameters.len() {
            return Err(self.checker.error(
                site,
                "legacy const argument count disagrees with declaration",
            ));
        }
        let reject_capture = self.rejects_const_captures();
        for (&operand, (parameter, argument)) in operands.iter().zip(parameters) {
            let ty = self.checker.const_parameter_type(parameter)?;
            *argument = Argument::Const(self.checker.legacy_const_argument(
                site.child(operand),
                ty,
                reject_capture,
            )?);
        }
        Ok(())
    }

    pub(super) fn value_arguments(
        &mut self,
        site: Site,
        owner: DefId,
        explicit: &[Site],
    ) -> Result<Vec<Argument>> {
        self.value_arguments_with_defaults(site, owner, explicit, None)
    }

    pub(super) fn nominal_value_arguments(
        &mut self,
        site: Site,
        owner: DefId,
        explicit: &[Site],
        regions: List,
    ) -> Result<Vec<Argument>> {
        let ranges = self.checker.generics.range(owner);
        if explicit.is_empty() || explicit.len() >= ranges.len() {
            return self.value_arguments(site, owner, explicit);
        }
        let lifetimes = self.checker.typed.types.region_lists.get(regions).to_vec();
        self.value_arguments_with_defaults(site, owner, explicit, Some(&lifetimes))
    }

    fn value_arguments_with_defaults(
        &mut self,
        site: Site,
        owner: DefId,
        explicit: &[Site],
        lifetimes: Option<&[Region]>,
    ) -> Result<Vec<Argument>> {
        let range = self.checker.generics.range(owner);
        if !self
            .checker
            .generics
            .accepts_explicit_arguments(owner, &range, explicit.len())
        {
            return Err(self
                .checker
                .error(site, "incorrect number of type and const arguments"));
        }
        let mut arguments = Vec::with_capacity(range.len());
        let result_parameter = if !explicit.is_empty()
            && self.direct_callee == Some(site)
            && self.scratch.closure_body
            && self.checker.for_lowir
            && self.checker.graph.has_source_sysroot()
        {
            self.output_type_parameter(owner)
        } else {
            None
        };
        for (position, index) in range.enumerate() {
            let parameter = self.checker.generics.parameters[index];
            let source = explicit.get(position).copied();
            if source.is_none()
                && let Some(lifetimes) = lifetimes
            {
                let mut annotation = Annotation::new(
                    self.checker,
                    &mut self.scratch.terms,
                    &mut self.scratch.annotations,
                    None,
                    None,
                );
                let default = annotation
                    .applied_generic_default(site, owner, parameter, lifetimes, &arguments)?;
                arguments.push(default.ok_or_else(|| {
                    self.checker
                        .error(site, "missing required generic argument")
                })?);
                continue;
            }
            let argument = match parameter.kind {
                GenericKind::Type => {
                    let term = match source {
                        Some(argument) if result_parameter == Some(parameter.def) => {
                            let first = self.checker.typed.regions.len();
                            let term = self.annotation(argument)?;
                            for fact in &mut self.checker.typed.regions[first..] {
                                if let RegionFact::Variable { body, origin, .. } = fact
                                    && *body == self.regions.root
                                    && matches!(origin, RegionOrigin::Annotation)
                                {
                                    *origin = RegionOrigin::ResultArgument;
                                }
                            }
                            term
                        }
                        Some(argument) => self.annotation(argument)?,
                        None => self.scratch.terms.variable(Class::Any),
                    };
                    self.scratch.terms.mark_generic_argument(term);
                    Argument::Type(term)
                }
                GenericKind::Const => Argument::Const(match source {
                    Some(argument)
                        if !matches!(self.checker.syntax(argument), Syntax::InferType) =>
                    {
                        let ty = self.checker.const_parameter_type(parameter.def)?;
                        self.checker
                            .const_argument(argument, ty, self.rejects_const_captures())?
                    }
                    _ => ConstArgument::Infer(self.scratch.terms.const_variable()),
                }),
                GenericKind::Lifetime => unreachable!(),
            };
            arguments.push(argument);
        }
        if self.checker.inspect_generics
            && self.checker.typed.contracts.quantifiers.get().is_some()
            && !explicit.is_empty()
        {
            self.capture_quantified_type_arguments(site, explicit, &mut arguments);
        }
        Ok(arguments)
    }

    pub(super) fn output_type_parameter(&self, owner: DefId) -> Option<DefId> {
        let types = &self.checker.typed.types;
        let Shape::Item(_, signature, ..) =
            types.get(self.checker.typed.definitions[owner.index()]?)
        else {
            return None;
        };
        let Shape::Function {
            parameters, result, ..
        } = types.get(signature)
        else {
            return None;
        };
        let Shape::Parameter(output, _) = types.get(result) else {
            return None;
        };
        // A type argument flowing into an operand gets its region from the
        // caller's operand proof, even if it also appears in the result.
        (!types
            .lists
            .get(parameters)
            .iter()
            .any(|&input| match types.get(input) {
                Shape::Parameter(parameter, _) => parameter == output,
                _ => types.has_parameters(input) && types.type_parameters(input).contains(&output),
            }))
        .then_some(output)
    }

    pub(super) fn nominal_value(&mut self, site: Site, ty: TypeId) -> Result<Term> {
        self.nominal_value_at(site, ty, self.regions.root)
    }

    pub(super) fn nominal_value_at(
        &mut self,
        site: Site,
        ty: TypeId,
        formation: Site,
    ) -> Result<Term> {
        self.nominal_application(site, ty, formation, NominalValue::Path)
    }

    pub(super) fn nominal_application(
        &mut self,
        site: Site,
        ty: TypeId,
        formation: Site,
        context: NominalValue,
    ) -> Result<Term> {
        let Shape::Aggregate(def, index, regions, parameters) = self.checker.typed.types.get(ty)
        else {
            return Ok(ty.into());
        };
        let nominal = &self.checker.typed.aggregates.nominals[index as usize];
        let projected_fields = nominal.projected_fields;
        let inferred = self.nominal_result_origin(site, context);
        if parameters == List::EMPTY {
            let elided = match context {
                NominalValue::Record {
                    literal,
                    borrowed_initializer: true,
                    ..
                } => (literal, RegionOrigin::ItemArgument),
                _ => inferred,
            };
            let ty = self.region_nominal(site, ty, formation, elided)?;
            if projected_fields {
                self.scratch.generic_items.push((site, ty.into()));
            }
            return Ok(ty.into());
        }
        let deferred_record = match context {
            NominalValue::Record { defer_fields, .. } => projected_fields || defer_fields,
            _ => false,
        };
        let (source, origin) = match context {
            NominalValue::Record { literal, .. }
                if self.checker.inspect_traits && deferred_record =>
            {
                (literal, RegionOrigin::ItemArgument)
            }
            _ => inferred,
        };
        let (written, explicit) = split_path_arguments(self.checker, site, nominal.is_enum)?;
        if self.checker.inspect_traits
            && deferred_record
            && written.is_empty()
            && explicit.is_empty()
            && let NominalValue::Record {
                expected: Some(expected),
                ..
            } = context
            && let Some(expected) = self.completed_record_context(def, expected)
        {
            self.scratch.generic_items.push((site, expected));
            return Ok(expected);
        }
        let scoped = self.checker.inspect_traits
            && projected_fields
            && matches!(context, NominalValue::Record { .. })
            && !written.is_empty();
        if scoped {
            self.open_written_callable_lifetimes(&written);
        }
        let mut opened = self.open_nominal_regions(site, regions, &written, (source, origin))?;
        if scoped && self.scratch.trait_work.has_universal_aliases() {
            let types = &mut self.checker.typed.types;
            let aliases: Vec<_> = types
                .region_lists
                .get(opened)
                .iter()
                .map(|&region| self.scratch.trait_work.universal_alias(region))
                .collect();
            opened = types.region_lists.intern(&aliases);
        }
        if opened != List::EMPTY
            && matches!(
                origin,
                RegionOrigin::Inference | RegionOrigin::ResultArgument
            )
        {
            // Keep the opened declaration for ordinary value contexts.
            self.checker
                .typed
                .types
                .intern(Shape::Aggregate(def, index, opened, parameters));
        }
        let regions = opened;
        let mut arguments = self.nominal_value_arguments(site, def, &explicit, regions)?;
        if scoped && self.scratch.trait_work.has_universal_aliases() {
            self.alias_callable_type_arguments(&mut arguments);
        }
        if let NominalValue::Constant(name) = context {
            self.checker
                .prepare_inherent_constant_targets(formation, def, name)?;
        }
        let term = if self.checker.inspect_traits
            && (deferred_record
                || projected_fields
                || matches!(context, NominalValue::Constant(_))
                    && self.early_constant_owner_arguments(&arguments))
        {
            // Retain the projection inputs and opened constant owners before
            // interning the nominal application that uses them.
            self.scratch
                .terms
                .defer_nominal(def, index, regions, &arguments)
        } else {
            self.scratch.terms.nominal(
                &mut self.checker.typed.types,
                def,
                index,
                regions,
                &arguments,
            )
        };
        self.scratch.generic_items.push((site, term));
        Ok(term)
    }

    fn nominal_result_origin(&self, site: Site, context: NominalValue) -> (Site, RegionOrigin) {
        if self.scratch.closure_body
            && self.checker.for_lowir
            && self.checker.graph.has_source_sysroot()
        {
            // A unit constructor introduces no input that can choose its
            // elided lifetime. Like a tuple constructor with an owned
            // payload, it can supply a caller-selected result lifetime.
            if matches!(context, NominalValue::Unit) {
                return (site, RegionOrigin::ResultArgument);
            }
            let NominalValue::Record {
                literal,
                expected: Some(expected),
                ..
            } = context
            else {
                return (site, RegionOrigin::Inference);
            };
            let terms = &self.scratch.terms;
            let expected = terms.find_root(expected);
            if terms.variable_class(expected) == Some(Class::Any)
                && self
                    .return_type
                    .is_some_and(|result| terms.find_root(result) == expected)
            {
                // An elided argument of the result literal is local to
                // this callback. Its existing output proof may export a
                // caller-selected lifetime when no input determines it.
                return (literal, RegionOrigin::ResultArgument);
            }
        }
        (site, RegionOrigin::Inference)
    }

    fn completed_record_context(&mut self, def: DefId, expected: Term) -> Option<Term> {
        let (expected, shape) = self.shape(expected);
        let Some(Shape::Aggregate(owner, nominal, lifetimes, arguments)) = shape else {
            return None;
        };
        if owner != def {
            return None;
        }
        if let Some(ty) = expected.concrete() {
            if !self.scratch.trait_work.has_universal_aliases()
                || !self.checker.typed.types.has_regions(ty)
            {
                return None;
            }
            let types = &mut self.checker.typed.types;
            let regions: Vec<_> = types
                .region_lists
                .get(lifetimes)
                .iter()
                .map(|&region| self.scratch.trait_work.universal_alias(region))
                .collect();
            let opened_lifetimes = types.region_lists.intern(&regions);
            let opened_arguments = self.constructor_context_arguments(ty, arguments);
            if opened_lifetimes == lifetimes && opened_arguments == arguments {
                return None;
            }
            // Substitute the caller's aliases without interning the record
            // before its projected field types have finished.
            let arguments = self.checker.typed.types.arguments.get(opened_arguments);
            return Some(self.scratch.terms.defer_nominal(
                owner,
                nominal,
                opened_lifetimes,
                arguments,
            ));
        }
        // The enclosing field already supplies every argument. Keep its
        // pending nominal identity and give this literal its own formation site.
        let actuals =
            self.scratch
                .terms
                .item_arguments(&self.checker.typed.types, expected, arguments);
        actuals
            .iter()
            .all(|argument| match *argument {
                Argument::Type(ty) => ty.concrete().is_some(),
                Argument::Const(value) => !matches!(value, ConstArgument::Infer(_)),
            })
            .then_some(expected)
    }

    /// The type an alias names, either as the whole path or, when
    /// `qualifier` is set, as the type segment of `Alias::<A>::member`.
    pub(super) fn alias_value(&mut self, site: Site, def: DefId, qualifier: bool) -> Result<Term> {
        let ty = self.checker.typed.definitions[def.index()]
            .ok_or_else(|| self.checker.error(site, "missing value resolution"))?;
        let (lifetimes, explicit) = if qualifier {
            split_qualifier_arguments(self.checker, site)?
        } else {
            split_path_arguments(self.checker, site, false)?
        };
        let expected = self
            .checker
            .typed
            .contracts
            .arities
            .get(&def)
            .copied()
            .unwrap_or(0);
        if !lifetimes.is_empty() && lifetimes.len() != expected as usize {
            return Err(self
                .checker
                .error(site, "incorrect number of lifetime arguments"));
        }
        if !explicit.is_empty() && explicit.len() != self.checker.generics.range(def).len() {
            return Err(self
                .checker
                .error(site, "incorrect number of type and const arguments"));
        }
        let mut regions = Vec::new();
        for position in 0..expected as usize {
            regions.push(if let Some(&name) = lifetimes.get(position) {
                self.written_lifetime(site, name)?
            } else {
                self.region_var(site, RegionOrigin::Inference)
            });
        }
        let arguments = self.value_arguments(site, def, &explicit)?;
        let projected = self.checker.generics.projection_aliases.contains(&def);
        if projected {
            self.prepare_trait_assumptions()?;
        }
        let mut annotation = Annotation::new(
            self.checker,
            &mut self.scratch.terms,
            &mut self.scratch.annotations,
            None,
            None,
        );
        if projected {
            use declarations::traits::projections::ProjectionSubstitution;
            annotation
                .with_projection_regions(&mut self.regions)
                .with_local_projections(&mut self.scratch.local_projections)
                .with_projection_assumptions(&self.scratch.trait_work.assumptions)
                .apply_projected_type(
                    site,
                    def,
                    ty,
                    (&regions, &arguments),
                    ProjectionSubstitution::Alias,
                    Some(&mut self.scratch.call_substitution),
                )
        } else {
            annotation.substitute_generic_type(site, def, ty, &regions, &arguments)
        }
    }

    pub(super) fn selected_constructor(
        &mut self,
        site: Site,
        def: DefId,
        result: Term,
    ) -> Result<Term> {
        let (result, shape) = self.shape(result);
        let Some(Shape::Aggregate(owner, _, regions, arguments)) = shape else {
            unreachable!()
        };
        let typed = &self.checker.typed;
        let item = typed.definition_type(def)?;
        let Shape::Item(_, mut template, ..) = typed.types.get(item) else {
            self.scratch.generic_items.push((site, result));
            return Ok(result);
        };
        let lifetimes: Vec<_> = typed
            .types
            .region_lists
            .get(regions)
            .iter()
            .map(|&region| substitute::shift(region, 1))
            .collect();
        let arguments = self
            .scratch
            .terms
            .item_arguments(&typed.types, result, arguments)
            .to_vec();
        if !lifetimes.is_empty() {
            let env = substitute::Substitution {
                arguments: &lifetimes,
                captures: &[],
                remove_binder: false,
            };
            template = self.scratch.substitutions.signature(
                &mut self.checker.typed.types,
                template,
                0,
                &env,
            );
        }
        let signature = self.apply_function_arguments(site, owner, template, &arguments)?;
        let item = if arguments.is_empty() {
            self.scratch.terms.structure(
                &mut self.checker.typed.types,
                Shape::Item(def, signature, List::EMPTY, List::EMPTY),
                &[],
            )
        } else {
            let item = self
                .scratch
                .terms
                .item(def, signature, List::EMPTY, &arguments);
            self.scratch.template_signatures.insert(item, template);
            self.scratch.generic_items.push((site, item));
            item
        };
        Ok(item)
    }

    pub(super) fn nominal_field(&mut self, site: Site, owner: Term, field: u32) -> Result<Term> {
        self.nominal_field_type(site, owner, field, NominalFieldUse::Read)
    }

    pub(super) fn initialize_nominal_field(
        &mut self,
        site: Site,
        owner: Term,
        field: u32,
        enclosing: Option<Term>,
    ) -> Result<(Term, bool)> {
        if !self.checker.inspect_traits {
            return self.nominal_field(site, owner, field).map(|ty| (ty, false));
        }
        let before = self.local_projection_count();
        let result =
            self.nominal_field_type(site, owner, field, NominalFieldUse::Open(enclosing))?;
        if self
            .body_projected_record_result()
            .is_some_and(|result| result.field == field)
            && let Some(ty) = result.concrete()
            && matches!(self.checker.typed.types.get(ty), Shape::Projection(..))
        {
            let (_, application) = self.checker.projection_goal(ty);
            if self.scratch.trait_work.assumptions.contains(application) {
                self.retain_record_result_assumption(site, application);
            }
        }
        let opened = self.local_projection_count() != before
            && self
                .checker
                .typed
                .types
                .has_regions(self.checker.typed.aggregates.fields[field as usize].ty);
        Ok((result, opened))
    }

    pub(super) fn nominal_field_type(
        &mut self,
        site: Site,
        owner: Term,
        field: u32,
        usage: NominalFieldUse,
    ) -> Result<Term> {
        let (owner, shape) = self.shape(owner);
        let Some(Shape::Aggregate(def, index, regions, arguments)) = shape else {
            unreachable!()
        };
        if self.const_query {
            self.checker.require_nominal_fields(index, site)?;
        }
        let field_ty = self.checker.typed.aggregates.fields[field as usize].ty;
        if self.checker.inspect_traits
            && !self.const_query
            && let Shape::DependentArray(element, parameter) =
                self.checker.typed.types.get(field_ty)
            && matches!(self.checker.typed.types.get(element),
                Shape::Primitive(primitive) if primitive != Primitive::Str)
        {
            let types = &self.checker.typed.types;
            let arguments = self.scratch.terms.item_arguments(types, owner, arguments);
            if let Some(Argument::Const(length)) =
                self.checker.generics.argument(def, arguments, parameter)
            {
                let length = self.scratch.terms.const_root(length);
                if let Some(length) = length.array() {
                    // Formation can keep the field's declaration type.
                    // A read only needs the exact shape in the body terms.
                    if let Some((previous_element, previous_length, term)) =
                        self.scratch.last_dependent_array_field
                        && (previous_element, previous_length) == (element, length)
                    {
                        return Ok(term);
                    }
                    let term = self
                        .scratch
                        .terms
                        .defer_structure(Shape::Array(element.into(), length), &[]);
                    self.scratch.last_dependent_array_field = Some((element, length, term));
                    return Ok(term);
                }
            }
        }
        if self.checker.typed.types.contains_projection(field_ty) {
            // Formation of the nominal checks its predicates at the use
            // site. The field cache supplies only the substituted type.
            let scoped_lifetimes = self.scoped_lifetime_record(index, regions, arguments);
            let open_lifetimes = !matches!(usage, NominalFieldUse::Read)
                && self.checker.typed.types.has_regions(field_ty);
            if !open_lifetimes
                && !scoped_lifetimes
                && let Some(applied) = owner.concrete()
                && !self.checker.typed.types.has_parameters(applied)
                && self.checker.pending_fields.is_none()
            {
                self.checker.prepare_application(applied)?;
                if let Some(ty) = self.checker.resolve_applied_field(site, applied, field)?
                    && !self.checker.typed.types.contains_projection(ty)
                {
                    return Ok(ty.into());
                }
            }
            self.prepare_trait_assumptions()?;
            let types = &self.checker.typed.types;
            let arguments = self
                .scratch
                .terms
                .item_arguments(types, owner, arguments)
                .to_vec();
            let lifetimes = types.region_lists.get(regions);
            let (field_ty, field_lifetimes, context) =
                if matches!(usage, NominalFieldUse::ForwardedStorage) {
                    (
                        field_ty,
                        lifetimes.to_vec(),
                        ProjectionSubstitution::ForwardedStorage,
                    )
                } else {
                    let lowered = if substitute::is_identity(lifetimes) {
                        field_ty
                    } else {
                        let lifetimes = lifetimes.to_vec();
                        self.scratch.substitutions.nominal(
                            &mut self.checker.typed.types,
                            field_ty,
                            &lifetimes,
                        )
                    };
                    let enclosing = match usage {
                        NominalFieldUse::Open(enclosing) => enclosing,
                        _ => None,
                    };
                    let container = (self.checker.inspect_traits && owner.concrete().is_none())
                        .then_some(owner);
                    (
                        lowered,
                        Vec::new(),
                        ProjectionSubstitution::Field {
                            enclosing,
                            container,
                            open_lifetimes,
                        },
                    )
                };
            let mut annotation = Annotation::new(
                self.checker,
                &mut self.scratch.terms,
                &mut self.scratch.annotations,
                None,
                None,
            )
            .with_projection_regions(&mut self.regions)
            .with_local_projections(&mut self.scratch.local_projections)
            .with_projection_assumptions(&self.scratch.trait_work.assumptions);
            let scoped = if scoped_lifetimes {
                annotation.open_lifetime_record_field(site, field_ty)?
            } else {
                None
            };
            let result = if let Some(result) = scoped {
                result
            } else {
                annotation.apply_projected_type(
                    site,
                    def,
                    field_ty,
                    (&field_lifetimes, &arguments),
                    context,
                    Some(&mut self.scratch.call_substitution),
                )?
            };
            self.elaborate_local_result_contracts()?;
            return Ok(result);
        }
        if self.checker.inspect_traits
            && owner.concrete().is_none()
            && self.projected_nominal_field(field)
        {
            let types = &self.checker.typed.types;
            let arguments = self
                .scratch
                .terms
                .item_arguments(types, owner, arguments)
                .to_vec();
            let lifetimes = types.region_lists.get(regions).to_vec();
            let field_ty = self.scratch.substitutions.nominal(
                &mut self.checker.typed.types,
                field_ty,
                &lifetimes,
            );
            return declarations::generics::substitute::Substitute::new(
                &mut self.checker.typed.types,
                &mut self.scratch.terms,
                self.checker.graph,
                site,
                |parameter| self.checker.generics.argument(def, &arguments, parameter),
            )
            .defer_nominals()
            .apply_reusing(field_ty, &mut self.scratch.call_substitution);
        }
        if arguments == List::EMPTY
            || self.checker.listing.semantics
                && owner.concrete().is_some()
                && super::super::aggregates::has_independent_reference_region(
                    &self.checker.typed.types,
                    field_ty,
                )
        {
            let owner = owner.resolved_type()?;
            if arguments == List::EMPTY
                && let Some(applied) = self
                    .checker
                    .typed
                    .aggregates
                    .applied_field(owner, field)
                    .resolved()
            {
                return Ok(applied.into());
            }
            return Ok(self.region_field(owner, field_ty).into());
        }
        if self.checker.pending_fields.is_none()
            && let Some(owner) = owner.concrete()
        {
            self.checker.prepare_application(owner)?;
            if let Some(ty) = self.checker.resolve_applied_field(site, owner, field)? {
                return Ok(ty.into());
            }
        }
        let types = &self.checker.typed.types;
        let arguments = self
            .scratch
            .terms
            .item_arguments(types, owner, arguments)
            .to_vec();
        let lifetimes = types.region_lists.get(regions).to_vec();
        Annotation::new(
            self.checker,
            &mut self.scratch.terms,
            &mut self.scratch.annotations,
            None,
            None,
        )
        .substitute_generic_type(site, def, field_ty, &lifetimes, &arguments)
    }

    pub(super) fn projected_nominal_field(&self, field: u32) -> bool {
        let typed = &self.checker.typed;
        let field = typed.aggregates.fields[field as usize].ty;
        matches!(typed.types.get(field), Shape::Aggregate(_, nominal, _, arguments)
            if arguments != List::EMPTY && typed.types.has_parameters(field)
                && typed.aggregates.nominals[nominal as usize].projected_fields)
    }

    pub(super) fn projected_nominal_formation(&mut self, term: Term) -> Option<Term> {
        let (term, shape) = self.shape(term);
        if let Some(Shape::Aggregate(_, nominal, ..)) = shape
            && self.checker.typed.aggregates.nominals[nominal as usize].projected_fields
            && self.checker.generics.has_nominal_trait_bounds(shape)
        {
            Some(term)
        } else {
            None
        }
    }

    fn projected_nominal_result(&self, signature: TypeId) -> bool {
        let types = &self.checker.typed.types;
        matches!(types.get(signature), Shape::Function { result, .. }
            if matches!(types.get(result), Shape::Aggregate(_, nominal, ..)
                if self.checker.typed.aggregates.nominals[nominal as usize].projected_fields))
    }

    pub(super) fn apply_function_arguments(
        &mut self,
        site: Site,
        def: DefId,
        signature: TypeId,
        arguments: &[Argument],
    ) -> Result<Term> {
        self.specialize_function_signature(site, def, signature, arguments, (false, List::EMPTY))
    }

    pub(super) fn specialize_function_signature(
        &mut self,
        site: Site,
        def: DefId,
        signature: TypeId,
        arguments: &[Argument],
        (defer_bound_capture, captured): (bool, List),
    ) -> Result<Term> {
        let trait_method = self.checker.typed.traits.method_traits.get(&def).copied();
        let impl_owner = self.checker.inherent.methods.get(&def).copied();
        if trait_method.is_none()
            && impl_owner.is_none()
            && !matches!(
                self.checker.typed.types.get(signature),
                Shape::Function { .. }
            )
        {
            return Annotation::new(
                self.checker,
                &mut self.scratch.terms,
                &mut self.scratch.annotations,
                None,
                None,
            )
            .substitute_generic_type(site, def, signature, &[], arguments);
        }
        if self.checker.inspect_traits
            && let Some(written) = self.checker.folded_signature(def)
            && matches!(
                self.checker.typed.types.get(signature),
                Shape::Function { .. }
            )
        {
            self.retain_folded_signature(site, def, written, (Cow::Borrowed(arguments), false))?;
        }
        let defer_signature = self.checker.listing.semantics
            && trait_method.is_some()
            && (self.direct_callee == Some(site)
                || matches!(
                    self.checker.syntax(site),
                    Syntax::MethodCall(..) | Syntax::GenericMethodCall(..),
                ))
            && (defer_bound_capture
                || self.pending_reference_self(def, arguments.first().copied()));
        let trait_opaque = self.checker.inspect_generics
            && trait_method.is_some()
            && self.has_trait_opaque_result(def);
        let closed_opaque_result = trait_opaque
            && matches!(self.checker.typed.types.get(signature), Shape::Function { binders: 0, result, .. }
                if !self.checker.typed.types.has_regions(result));
        let qualified_opaque_signature = if trait_opaque && self.direct_callee == Some(site) {
            let parent = trait_method.is_some_and(|(owner, _)| {
                self.checker.typed.traits.identities[&owner].lifetimes != List::EMPTY
            });
            match self.checker.syntax(site) {
                Syntax::Qualified(_, Some(_), _) => {
                    parent
                        || matches!(
                            self.checker.typed.types.get(signature),
                            Shape::Function { binders: 1.., .. }
                        )
                }
                Syntax::Path(..) => parent,
                _ => false,
            }
        } else {
            false
        };
        let scoped_opaque_signature = trait_opaque
            && self.direct_callee == Some(site)
            && matches!(
                self.checker.syntax(site),
                Syntax::Path(..) | Syntax::Qualified(_, Some(_), _)
            )
            && matches!(self.checker.typed.types.get(signature), Shape::Function { binders: 1.., result, .. }
                if self.checker.typed.types.has_regions(result)
                    && matches!(self.checker.typed.types.get(result), Shape::Tuple(..) | Shape::Opaque(..)));
        let deferred_family_receiver = self.checker.inspect_generics
            && self
                .scratch
                .local_projections
                .pending
                .as_deref()
                .is_some_and(|work| work.preopened_family_call(site));
        let deferred_opaque_receiver = defer_bound_capture
            && matches!(arguments.first(), Some(Argument::Type(subject))
                if self.has_pending_opaque_producer(*subject)
                    || subject.concrete().is_some_and(|subject| self.deferred_opaque_lookup(subject, def)));
        let projected_constructor = self.projected_constructor(def, signature);
        let projected_signature =
            self.checker.has_projected_signature(def) || projected_constructor;
        let defer_nominal = self.checker.inspect_traits
            && (projected_constructor
                || projected_signature
                    && (self.projected_nominal_result(signature)
                        || self.checker.forwarded_record_result(def)));
        let capture_parents = defer_nominal
            && !projected_constructor
            && self.direct_callee == Some(site)
            && !self.checker.typed.types.has_regions(signature);
        let retain_scopes = self.checker.inspect_generics
            && self.has_quantified_signature_projections(def)
            && self.checker.typed.definitions[def.index()].is_some_and(|ty| {
                matches!(self.checker.typed.types.get(ty), Shape::Item(_, declared, ..) if declared == signature)
            })
            && arguments.iter().all(|&argument| match argument {
                Argument::Type(ty) => self.scratch.terms.root(ty).concrete().is_some_and(|ty| !self.checker.typed.types.has_parameters(ty)),
                Argument::Const(value) => value.is_closed(),
            });
        let mut scopes = retain_scopes.then(|| self.take_signature_scopes());
        let generics = &self.checker.generics;
        // Checking a method's callback bounds also specializes signatures
        // at this site. Only the method returns the projected result. A
        // callback such as FnMut(usize) -> T still returns T.
        let projected = self.scratch.trait_work.projected_result(site).filter(|projection| {
            let types = &self.checker.typed.types;
            matches!(types.get(signature), Shape::Function { result, .. }
                if matches!(types.get(result), Shape::Parameter(member, _) | Shape::Projection(member, ..)
                    if member == projection.declaration))
        });
        let argument = |parameter| {
            if let Some(result) = projected
                && result.declaration == parameter
            {
                return Some(Argument::Type(result.callable));
            }
            function_argument(
                generics,
                trait_method,
                impl_owner,
                def,
                arguments,
                parameter,
            )
        };
        let substitution = super::super::declarations::generics::substitute::Substitute::new(
            &mut self.checker.typed.types,
            &mut self.scratch.terms,
            self.checker.graph,
            site,
            argument,
        )
        .with_callable_result(projected.map(|result| result.callable))
        .with_reversed_tuples(closed_opaque_result);
        let mut pending = Vec::new();
        let substitution = if defer_nominal {
            substitution.defer_nominals()
        } else {
            substitution
        };
        let substitution = if projected_signature {
            substitution
                .collect_projections(&mut pending)
                .in_callable_scopes(scopes.as_mut())
        } else {
            substitution
        };
        let substitution = if scoped_opaque_signature {
            substitution.defer_references().defer_tuples()
        } else if deferred_family_receiver || deferred_opaque_receiver {
            substitution.defer_references()
        } else {
            substitution
        };
        let applied = substitution.apply_callable(
            signature,
            defer_signature
                || deferred_family_receiver
                || closed_opaque_result
                || qualified_opaque_signature
                || scoped_opaque_signature,
            &mut self.scratch.call_substitution,
        )?;
        let inputs = if projected_constructor
            || self.projected_inherent_target(impl_owner)
            || matches!(self.checker.syntax(site), Syntax::For(..))
        {
            ProjectionInputs::Fixed
        } else {
            ProjectionInputs::Infer
        };
        if capture_parents && !pending.is_empty() {
            let parents = self
                .scratch
                .local_projections
                .callable_parents
                .get_or_insert_with(Box::default);
            debug_assert!(parents.0.is_none() && parents.1.is_empty());
            parents.0 = Some(site);
        }
        if let Some(mut scopes) = scopes {
            let projected = !pending.is_empty();
            if projected {
                self.retain_applied_signature_projections(site, &mut pending, &mut scopes)?;
            }
            self.return_signature_scopes(scopes);
            if projected && pending.is_empty() {
                return self
                    .scratch
                    .terms
                    .finish_known(&mut self.checker.typed.types, applied)
                    .map(|ty| ty.map_or(applied, Term::from))
                    .map_err(|failure| self.checker.error(site, failure.message()));
            }
        }
        let context = if deferred_family_receiver {
            Some(ProjectionSubstitution::BorrowedFamily(&[]))
        } else {
            (captured != List::EMPTY)
                .then_some(ProjectionSubstitution::CapturedSignature(captured, &[]))
        };
        self.resolve_signature_projections(site, applied, pending, (false, inputs, context))
    }

    pub(super) fn pending_reference_self(&mut self, def: DefId, arg: Option<Argument>) -> bool {
        self.method_receiver_shape(def)
            .is_some_and(|(_, depth)| depth == 0)
            && matches!(arg, Some(Argument::Type(subject))
                if matches!(self.shape(subject).1, Some(Shape::Reference(_, Region::Pending(_), _))))
    }

    pub(super) fn function_argument(
        &self,
        def: DefId,
        arguments: &[Argument],
        parameter: DefId,
    ) -> Option<Argument> {
        function_argument(
            &self.checker.generics,
            self.checker.typed.traits.method_traits.get(&def).copied(),
            self.checker.inherent.methods.get(&def).copied(),
            def,
            arguments,
            parameter,
        )
    }

    pub(super) fn open_generic_call(
        &mut self,
        site: Site,
        item: Term,
        shape: Option<Shape<Term>>,
        base: TypeId,
        (defer_receiver, projected, opened_binders, defer_signature): (
            bool,
            Option<super::traits::ProjectedResult>,
            Option<List>,
            bool,
        ),
    ) -> Result<(Term, Option<Shape<Term>>)> {
        let Some(Shape::Item(def, signature, list, ..)) = shape else {
            unreachable!();
        };
        let types = &self.checker.typed.types;
        if projected.is_some() || opened_binders.is_some() || defer_signature {
            let arguments = self
                .scratch
                .terms
                .item_arguments(types, item, list)
                .to_vec();
            let signature = self.open_call_template(
                site,
                def,
                base,
                &arguments,
                (defer_receiver, opened_binders, defer_signature),
                projected,
            )?;
            return Ok(self.shape(signature));
        }
        if self
            .scratch
            .unopened_projected_items
            .as_ref()
            .is_some_and(|items| items.contains(&item))
        {
            let arguments = self
                .scratch
                .terms
                .item_arguments(types, item, list)
                .to_vec();
            let signature = self.open_call_template(
                site,
                def,
                base,
                &arguments,
                (defer_receiver, None, false),
                None,
            )?;
            return Ok(self.shape(signature));
        }
        if self.checker.inspect_traits && self.checker.has_projected_signature(def) {
            if matches!(types.get(base), Shape::Function { binders: 0, .. }) {
                return Ok(self.shape(signature));
            }
            if signature.concrete().is_some() && self.checker.early_projected_signature(def) {
                // The item already resolved the projections. Open the late
                // value lifetimes without replaying their parent selection.
                return self.call_regions(site, item, shape);
            }
        }
        let applied = if self.checker.for_lowir
            && signature
                .concrete()
                .is_some_and(|signature| types.has_regions(signature))
        {
            // Concrete type arguments are already shifted under this
            // signature's binder. Open it directly so a caller lifetime in
            // a generic result returns to the caller's own scope.
            self.call_regions(site, item, shape)?.0
        } else {
            let template_has_regions = types.has_regions(base);
            let caller_regions = (!template_has_regions || !self.checker.for_lowir)
                && signature.concrete().is_none_or(|ty| types.has_regions(ty))
                && self.has_caller_regions(site, item, list)?;
            if !template_has_regions && !caller_regions {
                return Ok(self.shape(signature));
            }
            let arguments = self
                .scratch
                .terms
                .item_arguments(&self.checker.typed.types, item, list)
                .to_vec();
            self.open_generic_template(
                site,
                (def, item),
                base,
                &arguments,
                defer_receiver,
                caller_regions,
            )?
        };
        let opened = self.shape(applied);
        if let Some(Shape::Function { result, .. }) = opened.1
            && matches!(self.shape(result).1, Some(Shape::Aggregate(..)))
        {
            self.scratch.inferred_well_formed.push((site, result));
        }
        Ok(opened)
    }

    fn has_caller_regions(&mut self, site: Site, item: Term, list: List) -> Result<bool> {
        let crate_data = &self.checker.typed;
        let types = &crate_data.types;
        let terms = &mut self.scratch.terms;
        let count = terms.item_arguments(types, item, list).len();
        for index in 0..count {
            let Argument::Type(argument) = terms.item_arguments(types, item, list)[index] else {
                continue;
            };
            let root = terms.find_root(argument);
            // An inferred tuple can already contain a reference from the
            // caller. Use the same binder boundary as argument insertion.
            let captured = if let Some(ty) = root.concrete() {
                has_caller_region(crate_data, &mut self.scratch.region_types, ty)
            } else {
                terms.shape(types, root).is_some()
                    && terms
                        .has_free_bound_regions(types, root)
                        .map_err(|failure| self.checker.error(site, failure.message()))?
            };
            if captured {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn open_generic_template(
        &mut self,
        site: Site,
        (def, item): (DefId, Term),
        base: TypeId,
        arguments: &[Argument],
        defer_receiver: bool,
        caller_regions: bool,
    ) -> Result<Term> {
        let trait_method = self.checker.typed.traits.method_traits.get(&def).copied();
        let branch_item = item
            .concrete()
            .is_some_and(|item| self.scratch.branch_items.contains(&item));
        if !branch_item
            && (self.checker.for_lowir
                || trait_method.is_some()
                || self.inspects_call_template(def, base, arguments)
                || caller_regions
                || self.inspects_callable_opaque_return(def)
                || self.checker.inherent.methods.contains_key(&def))
        {
            return self.open_call_template(
                site,
                def,
                base,
                arguments,
                (defer_receiver, None, false),
                None,
            );
        }
        let (opened, _) = self.call_regions(
            site,
            item,
            Some(Shape::Item(def, base.into(), List::EMPTY, List::EMPTY)),
        )?;
        let owner = self.generic_owner(def);
        self.apply_function_arguments(site, owner, opened.resolved_type()?, arguments)
    }

    fn inspects_call_template(
        &self,
        def: DefId,
        signature: TypeId,
        arguments: &[Argument],
    ) -> bool {
        if !self.checker.inspect_generics {
            return false;
        }
        if self.has_scoped_callable_capability(def) {
            return true;
        }
        if !arguments
            .iter()
            .any(|&argument| matches!(argument, Argument::Type(term) if term.concrete().is_none()))
        {
            return false;
        }
        let types = &self.checker.typed.types;
        let Shape::Function {
            binders: 1,
            parameters,
            result,
            ..
        } = types.get(signature)
        else {
            return false;
        };
        matches!(types.get(result), Shape::Opaque(_, _, List::EMPTY, arguments) if arguments != List::EMPTY)
            || self.method_returns_borrowed_opaque(def)
            || matches!(types.lists.get(parameters), [input] if matches!(types.get(*input),
            Shape::Reference(_, Region::Bound { depth: 0, index: 0 }, ty)
                if matches!(types.get(ty), Shape::Parameter(..))))
    }

    fn open_call_template(
        &mut self,
        site: Site,
        def: DefId,
        signature: TypeId,
        arguments: &[Argument],
        (defer_receiver, opened_binders, defer_signature): (bool, Option<List>, bool),
        projected: Option<super::traits::ProjectedResult>,
    ) -> Result<Term> {
        let Shape::Function { binders, .. } = self.checker.typed.types.get(signature) else {
            unreachable!();
        };
        if let Some(opened) = opened_binders {
            self.scratch.call_binders.clear();
            self.scratch
                .call_binders
                .extend_from_slice(self.checker.typed.types.region_lists.get(opened));
            debug_assert_eq!(self.scratch.call_binders.len(), binders as usize);
        } else if binders == 1
            && let Some(region) = self.forwarded_family_call_lifetime(site)
        {
            self.scratch.call_binders.clear();
            self.scratch.call_binders.push(region);
        } else {
            self.open_call_binders(site, binders);
        }
        let owner = self.generic_owner(def);
        let trait_method = self.checker.typed.traits.method_traits.get(&def).copied();
        let impl_owner = self.checker.inherent.methods.get(&def).copied();
        let generics = &self.checker.generics;
        let projected_constructor = self.projected_constructor(owner, signature);
        let projected_signature =
            self.checker.has_projected_signature(def) || projected_constructor;
        let defer_nominal = self.checker.inspect_traits
            && (projected_constructor
                || projected_signature
                    && (self.projected_nominal_result(signature)
                        || self.checker.forwarded_record_result(def)));
        let substitution = declarations::generics::substitute::Substitute::new(
            &mut self.checker.typed.types,
            &mut self.scratch.terms,
            self.checker.graph,
            site,
            |parameter| {
                if let Some(result) = projected
                    && result.declaration == parameter
                {
                    return Some(Argument::Type(result.invocation));
                }
                function_argument(
                    generics,
                    trait_method,
                    impl_owner,
                    owner,
                    arguments,
                    parameter,
                )
            },
        )
        .with_callable_result(projected.map(|result| result.invocation));
        let mut pending = Vec::new();
        let substitution = if defer_nominal {
            substitution.defer_nominals()
        } else {
            substitution
        };
        let substitution = if projected_signature {
            substitution.collect_projections(&mut pending)
        } else {
            substitution
        };
        let applied = substitution.open_call(
            signature,
            &self.scratch.call_binders,
            (
                defer_receiver || opened_binders.is_some(),
                opened_binders.is_some() || defer_signature,
            ),
            &mut self.scratch.call_substitution,
        )?;
        let inputs = if projected_constructor || self.projected_inherent_target(impl_owner) {
            ProjectionInputs::Fixed
        } else {
            ProjectionInputs::Infer
        };
        let context = opened_binders.map(|_| ProjectionSubstitution::BorrowedFamily(&[]));
        self.resolve_signature_projections(site, applied, pending, (true, inputs, context))
    }

    fn projected_inherent_target(&self, owner: Option<DefId>) -> bool {
        owner
            .and_then(|owner| self.checker.typed.definitions[owner.index()])
            .is_some_and(|target| self.checker.typed.types.contains_projection(target))
    }

    pub(super) fn constructor_type_arguments(
        &mut self,
        result: Option<Shape<Term>>,
        hint: Term,
    ) -> Option<Term> {
        if !self.scratch.trait_work.has_universal_aliases() {
            return None;
        }
        let (hint, shape) = self.shape(hint);
        if !self.checker.generics.has_nominal_trait_bounds(shape) {
            return None;
        }
        let Some(Shape::Aggregate(def, index, _, arguments)) = shape else {
            return None;
        };
        let Some(Shape::Aggregate(_, _, regions, _)) = result else {
            return None;
        };
        let hint = hint.concrete()?;
        if !self.checker.typed.types.has_regions(hint) {
            return None;
        }
        let arguments = self.constructor_context_arguments(hint, arguments);
        // The expected type supplies the constructor's type arguments in
        // the caller's proof scope. Its operand and the enclosing
        // result coercion can each retain their own region types.
        Some(
            self.checker
                .typed
                .types
                .intern(Shape::Aggregate(def, index, regions, arguments))
                .into(),
        )
    }

    pub(super) fn select_constructor_lifetimes(&mut self, source: Site, item: Term, hint: Term) {
        let Some(Shape::Aggregate(_, _, lifetimes, _)) = self.shape(hint).1 else {
            return;
        };
        let typed = &self.checker.typed;
        if lifetimes != List::EMPTY
            && self
                .checker
                .references
                .get(&source)
                .is_some_and(|def| typed.aggregates.constructors.contains_key(def))
            && typed
                .types
                .region_lists
                .get(lifetimes)
                .iter()
                .all(|region| matches!(region, Region::Static | Region::Bound { .. }))
        {
            // A fixed result context selects the constructor's early
            // arguments. Keep the original signature for the coercion proof.
            self.scratch.terms.select_item_lifetimes(item, lifetimes);
        }
    }

    pub(super) fn record_callable(&mut self, source: Site, item: Term) {
        if !self.retain_dependencies || self.scratch.nonproducing.contains(&source) {
            return;
        }
        let (item, Some(Shape::Item(def, signature, arguments, lifetimes))) = self.shape(item)
        else {
            unreachable!()
        };
        let typed = &mut self.checker.typed;
        // A monomorphic application can still have a different checked
        // signature, for example after instantiating an inherent lifetime.
        // Imported portable bodies must select the same item as their CFG.
        let portable_application = self.checker.graph.source_options.bodies.portable
            && (lifetimes != List::EMPTY
                || !typed.definitions[def.index()].is_some_and(|declared| {
                    matches!(typed.types.get(declared), Shape::Item(_, written, ..)
                    if signature.concrete() == Some(written))
                }));
        let links = &mut typed.links;
        let link = if arguments == List::EMPTY
            && !typed.templates.contains_key(&def)
            && !portable_application
            && self.checker.graph.atomic_op(def).is_none()
            && !self
                .checker
                .graph
                .source_intrinsic(def)
                .is_some_and(crate::names::source_bindings::SourceIntrinsic::direct)
        {
            // Selection visits an ordinary body only on its first demand.
            // Keep repeated direct calls out of the retained dependency list.
            if self.last_direct_dependency == Some(def) {
                return;
            }
            self.last_direct_dependency = Some(def);
            NodeLink::Direct(def)
        } else {
            self.scratch.callable_uses.push((links.len(), item));
            NodeLink::Callable(UNIT)
        };
        links.push((source, link));
    }

    pub(super) fn require_capability(
        &mut self,
        site: Site,
        ty: TypeId,
        capability: Capability,
        cause: CapabilityCause,
    ) -> Result<()> {
        self.checker.prepare_storage_use(ty)?;
        let types = &self.checker.typed.types;
        if capability.holds(types, ty) {
            return Ok(());
        }
        if types.contains_projection(ty) {
            let ty = self.normalize_required_type(site, ty)?;
            if !capability.holds(&self.checker.typed.types, ty) {
                self.require_predicate(site, Predicate::Capability(ty, capability, cause));
            }
        } else {
            self.require_predicate(site, Predicate::Capability(ty, capability, cause));
        }
        Ok(())
    }

    fn require_argument_capabilities(
        &mut self,
        site: Site,
        def: DefId,
        arguments: &[Argument],
        cause: CapabilityCause,
    ) -> Result<()> {
        for (slot, argument) in self.checker.generics.range(def).zip(arguments) {
            let Argument::Type(argument) = *argument else {
                continue;
            };
            let argument = argument.resolved_type()?;
            let parameter = self.checker.generics.parameters[slot];
            let types = &self.checker.typed.types;
            let sized = self.checker.typed.definitions[parameter.def.index()]
                .is_some_and(|ty| types.sized(ty));
            let nominal = matches!(types.get(argument), Shape::Aggregate(..));
            let unsized_argument = !types.sized(argument);
            for (needed, capability) in [
                (sized, Capability::Sized),
                (parameter.required & COPY != 0, Capability::Copy),
                (
                    parameter.required & CLONE != 0 && parameter.required & COPY == 0,
                    Capability::Clone,
                ),
            ] {
                if needed {
                    let cause = if self.checker.for_lowir
                        && capability == Capability::Sized
                        && (nominal
                            || unsized_argument
                                && declarations::path_argument_sites(self.checker, site, false)
                                    .is_ok_and(|args| args.is_some()))
                    {
                        CapabilityCause::GenericTypeArgument
                    } else {
                        cause
                    };
                    self.require_capability(site, argument, capability, cause)?;
                }
            }
        }
        Ok(())
    }

    pub(super) fn retain_local_nominal_context(
        &mut self,
        pattern: Site,
        (ty, initializer, value): (Term, Option<Site>, Option<Value>),
        first_initializer_item: usize,
    ) {
        let (_, shape) = self.shape(ty);
        if self.checker.generics.has_nominal_trait_bounds(shape)
            && (self.checker.listing.semantics
                || value.is_some_and(|value| {
                    self.scratch.terms.root(value.term) != self.scratch.terms.root(ty)
                }))
        {
            let source = self.transparent(pattern);
            let shared_value = self.checker.inspect_traits
                && value.is_some_and(|value| {
                    self.scratch.terms.root(value.term) == self.scratch.terms.root(ty)
                });
            let projected_value = shared_value
                && matches!(shape, Some(Shape::Aggregate(_, nominal, ..))
                    if self.checker.typed.aggregates.nominals[nominal as usize].projected_fields);
            if shared_value
                && let Some(initializer) = initializer.map(|site| self.transparent(site))
                && let Syntax::Struct(path, ..) = self.checker.syntax(initializer)
                && let Some(item) = self.scratch.generic_items[first_initializer_item..]
                    .iter_mut()
                    .find(|(site, _)| *site == initializer.child(path))
            {
                // This binding and its record literal use the same
                // application. The binding owns the shared formation.
                item.0 = source;
            } else if !projected_value
                || !initializer.is_some_and(|site| {
                    self.place_definition(site).is_some_and(|def| {
                        matches!(
                            self.checker.graph.def(def).kind,
                            Kind::Local | Kind::Parameter
                        )
                    })
                })
            {
                // Moving or copying a value of the same applied nominal
                // has no new type formation. A reshaped value or an
                // uninitialized binding must still prove its bounds.
                self.scratch.generic_items.push((source, ty));
            }
        }
    }

    fn check_unconditional_const_bounds(
        &mut self,
        site: Site,
        def: DefId,
        item: TypeId,
    ) -> Result<()> {
        use crate::syntax::BoundConst;
        let typed = &self.checker.typed;
        if !typed
            .const_callable_bounds(def)
            .any(|(_, qualifier)| qualifier == BoundConst::Always)
        {
            return Ok(());
        }
        let Shape::Item(_, _, arguments, lifetimes) = typed.types.get(item) else {
            unreachable!()
        };
        let cache = self
            .scratch
            .const_bound_work
            .get_or_insert_with(Box::default);
        let key = (def, arguments, lifetimes);
        let open = typed.types.has_parameters(item);
        if open || !cache.checked.contains(&key) {
            let scope = open
                .then_some(self.scratch.closure_contract_owner)
                .flatten();
            self.checker.check_const_callable_bounds(
                site,
                item,
                (false, scope),
                (&mut cache.proof, &mut cache.terms),
            )?;
            if !open && cache.checked.len() < 65_536 {
                cache.checked.insert(key);
            }
        }
        Ok(())
    }

    fn take_item_predicates(&mut self, site: Site, def: DefId) -> Vec<Predicate> {
        self.scratch
            .generic_predicates
            .remove(&(site, def))
            .unwrap_or_else(|| {
                self.checker
                    .typed
                    .contracts
                    .signatures
                    .get(&def)
                    .into_iter()
                    .flat_map(|signature| {
                        signature.predicates.iter().filter_map(|&(_, predicate)| {
                            matches!(
                                predicate,
                                Predicate::Capability(..)
                                    | Predicate::Type(..)
                                    | Predicate::ProjectionEq(..)
                                    | Predicate::ForAll(_)
                            )
                            .then_some(predicate)
                        })
                    })
                    .collect()
            })
    }

    fn known_equation_arguments(
        &mut self,
        site: Site,
        item: Term,
        args: List,
    ) -> Result<Option<Vec<Argument>>> {
        let terms = &mut self.scratch.terms;
        let types = &mut self.checker.typed.types;
        let mut arguments = terms.item_arguments(types, item, args).to_vec();
        for argument in &mut arguments {
            *argument = match *argument {
                Argument::Type(ty) => {
                    let Some(ty) = terms.finish_known(types, ty).map_err(|failure| {
                        self.checker.graph.type_diagnostic(site, failure.message())
                    })?
                    else {
                        return Ok(None);
                    };
                    Argument::Type(ty.into())
                }
                Argument::Const(value) => match terms.const_root(value) {
                    ConstArgument::Infer(_) => return Ok(None),
                    value => Argument::Const(value),
                },
            };
        }
        Ok(Some(arguments))
    }

    pub(super) fn settle_output_projection_equations(&mut self, targets: &[Region]) -> Result<()> {
        // The capture proof needs selected item equalities before it chooses
        // result bounds. Inspect settled arguments without defaulting an
        // item's still-open signature or committing unrelated predicates.
        if self.scratch.opaque_capture_uses.is_some() {
            return Ok(());
        }
        let indexed = (targets.len() > 8).then(|| {
            targets
                .iter()
                .copied()
                .collect::<crate::fasthash::HashSet<_>>()
        });
        let is_output = |region| {
            matches!(region, Region::Pending(_))
                && indexed.as_ref().map_or_else(
                    || targets.contains(&region),
                    |index| index.contains(&region),
                )
        };
        let is_equation = |predicate| matches!(predicate, Predicate::ProjectionEq(..));
        let mut equations = Vec::new();
        for index in 0..self.scratch.generic_items.len() {
            let (site, item) = self.scratch.generic_items[index];
            let (item, Some(Shape::Item(def, _, args, _))) = self.shape(item) else {
                continue;
            };
            let key = (site, def);
            let specialized = self.scratch.generic_predicates.get(&key);
            let has_equation = specialized.map_or_else(
                || {
                    self.checker
                        .typed
                        .contracts
                        .signatures
                        .get(&def)
                        .is_some_and(|signature| {
                            signature
                                .predicates
                                .iter()
                                .any(|&(_, predicate)| is_equation(predicate))
                        })
                },
                |predicates| predicates.iter().copied().any(is_equation),
            );
            if !has_equation {
                continue;
            }
            let Some(arguments) = self.known_equation_arguments(site, item, args)? else {
                continue;
            };
            let as_equation = |predicate| match predicate {
                Predicate::ProjectionEq(left, right) => Some((left, right)),
                _ => None,
            };
            let written: Vec<_> =
                if let Some(predicates) = self.scratch.generic_predicates.get(&key) {
                    predicates.iter().copied().filter_map(as_equation).collect()
                } else {
                    self.checker.typed.contracts.signatures[&def]
                        .predicates
                        .iter()
                        .filter_map(|&(_, predicate)| as_equation(predicate))
                        .collect()
                };
            for (left, right) in written {
                let (left, right) =
                    self.instantiate_callable_equality(site, def, &arguments, left, right)?;
                let typed = &self.checker.typed;
                let walk = &mut self.scratch.region_types;
                if (walk.any_free_region(typed, left, is_output)
                    || walk.any_free_region(typed, right, is_output))
                    && self
                        .scratch
                        .local_projections
                        .ready_equations
                        .get_or_insert_with(Box::default)
                        .insert((site, left, right))
                {
                    equations.push((site, left, right));
                }
            }
        }
        if !equations.is_empty() {
            self.check_projection_equalities(&mut equations)?;
        }
        Ok(())
    }

    // An unsuffixed field can be determined by the aggregate's own bound.
    // Use the same open terms as call inference before numeric fallback.
    // Formation still checks every predicate on the completed application.
    pub(super) fn infer_nominal_numbers(&mut self) -> Result<()> {
        let terms = &self.scratch.terms;
        if !self.checker.generics.has_nominal_traits()
            || !self.scratch.literals.iter().any(|literal| {
                matches!(
                    terms.variable_class(terms.find_root(literal.term)),
                    Some(Class::Integer | Class::Float)
                )
            })
        {
            return Ok(());
        }
        for index in 0..self.scratch.generic_items.len() {
            let (site, item) = self.scratch.generic_items[index];
            self.infer_nominal_arguments(site, item, None)?;
        }
        // A write constrains the field directly. Reading an unknown field
        // as an operand of `field + 1` does not by itself determine the
        // field's type, since the operator can take a different RHS.
        let mut writes = HashSet::default();
        for (_, operation) in &self.scratch.operations {
            if let super::PendingOp::Known(super::Operation::AssignProject(
                super::BinaryOp::Assign,
                field,
                _,
            )) = operation
            {
                writes.insert(self.scratch.terms.find_root(*field));
            }
        }
        if !writes.is_empty() {
            for index in 0..self.scratch.annotations.len() {
                let (site, ty) = self.scratch.annotations[index];
                self.infer_nominal_arguments(site, ty, Some(&writes))?;
            }
        }
        Ok(())
    }

    fn infer_nominal_arguments(
        &mut self,
        site: Site,
        item: Term,
        writes: Option<&HashSet<Term>>,
    ) -> Result<()> {
        let terms = &self.scratch.terms;
        let item = terms.find_root(item);
        if item.concrete().is_some() {
            return Ok(());
        }
        let typed = &self.checker.typed;
        let (owner, regions, list) = match terms.shape(&typed.types, item) {
            Some(Shape::Aggregate(def, _, regions, list)) => (def, regions, list),
            Some(Shape::Item(def, _, list, regions)) => (self.generic_owner(def), regions, list),
            _ => return Ok(()),
        };
        let Some(nominal) = typed.contracts.nominals.get(&owner) else {
            return Ok(());
        };
        let args = terms.deferred_arguments(list);
        let mut bounds = Vec::new();
        for &(_, predicate) in &nominal.declared {
            if let Predicate::Trait(bound) = predicate
                && let Shape::Parameter(param, _) = typed.types.get(bound.subject)
                && let Some(Argument::Type(arg)) =
                    self.checker.generics.argument(owner, args, param)
                && matches!(
                    terms.variable_class(terms.find_root(arg)),
                    Some(Class::Integer | Class::Float)
                )
                && writes.is_none_or(|fields| fields.contains(&terms.find_root(arg)))
            {
                bounds.push(bound);
            }
        }
        if !bounds.is_empty() {
            let arguments = args.to_vec();
            let lifetimes = typed.types.region_lists.get(regions).to_vec();
            for bound in bounds {
                let goal = self.scratch.trait_work.proof.instantiate(
                    (self.checker, site, &mut self.scratch.terms),
                    bound,
                    Some(owner),
                    &lifetimes,
                    &arguments,
                )?;
                self.prove_body_trait(site, &goal)?;
            }
        }
        Ok(())
    }

    pub(super) fn finish_generic_items(&mut self) -> Result<()> {
        self.finish_captured_signature_calls()?;
        let mut next_qualifier = 0;
        let mut next_parent = 0;
        let mut borrowed_family_calls = self.scratch.borrowed_family_calls.take();
        let mut nominal_sources = self.scratch.nominal_quantifier_sources.take();
        if let Some(sources) = &mut nominal_sources {
            sources.prepare();
        }
        for index in 0..self.scratch.generic_items.len() {
            let (site, item) = self.scratch.generic_items[index];
            self.finish_refined_opaque_item(site)?;
            let borrowed_family = borrowed_family_calls
                .as_mut()
                .and_then(|calls| calls.remove(&site));
            if let Some((_, borrow)) = borrowed_family
                && let (_, Some(Shape::Reference(mutable, _, base))) = self.shape(borrow)
            {
                let base = self.scratch.terms.root(base);
                if mutable {
                    self.retain_receiver_shape(base, false);
                }
                self.retain_receiver_shape(base, mutable);
            }
            if self.checker.inspect_traits {
                self.complete_folded_item(site, item)?;
                self.retain_folded_application(site, item)?;
            }
            let ordered = self.take_ordered_callable_proof(site);
            let scoped_arguments = if ordered {
                None
            } else {
                self.finish_scoped_callable_quantifiers(site, item)?
            };
            if ordered {
                self.retain_inherent_call_borrows(site);
            }
            let opaque_operands = self.finish_opaque_capture_destination(site)?;
            let qualifier = self
                .scratch
                .constant_qualifiers
                .as_ref()
                .and_then(|qualifiers| qualifiers.nominal_values.get(next_qualifier));
            let is_qualifier = qualifier == Some(&u32::try_from(index)?);
            let (receiver_borrows, parent_borrows) =
                self.parent_opaque_argument_borrows(site, &mut next_parent);
            self.publish_call_argument_borrows(receiver_borrows)?;
            let captured = self
                .scratch
                .local_projections
                .captured_signature_calls
                .as_ref()
                .and_then(|calls| calls.sites.get(&site).copied())
                .unwrap_or_default();
            if let Some(input) = captured.local_input {
                self.finish_term(input)?;
            }
            if self
                .checker
                .typed
                .traits
                .inherited_callable_quantifiers
                .is_some()
            {
                self.prove_inherited_callable_quantifiers(site, item)?;
            }
            let ty = if let Some(call) = self.take_scoped_opaque_item(site) {
                self.publish_scoped_opaque_item(item, call)?
            } else if is_qualifier {
                next_qualifier += 1;
                self.resolve_term(item)?
            } else {
                self.finish_term(item)?
            };
            self.publish_call_argument_borrows(captured.argument_borrows)?;
            self.finish_opaque_capture_operands(opaque_operands)?;
            self.publish_call_argument_borrows(parent_borrows)?;
            if let Some((signature, borrow)) = borrowed_family {
                // All borrowed results have settled. Materialize the bound
                // item, invocation and actual auto-borrow in call order.
                self.finish_term(signature)?;
                self.finish_term(borrow)?;
            }
            let types = &self.checker.typed.types;
            let (def, list, nominal) = match types.get(ty) {
                Shape::Item(def, _, list, ..) => (def, list, false),
                Shape::Aggregate(def, _, _, list) => {
                    self.require_predicate(site, Predicate::WellFormed(ty));
                    (def, list, true)
                }
                _ => unreachable!(),
            };
            if !nominal && self.checker.typed.traits.const_qualifications.is_some() {
                self.check_unconditional_const_bounds(site, def, ty)?;
            }
            let quantified = ordered || scoped_arguments.is_some();
            let arguments = scoped_arguments
                .unwrap_or_else(|| self.checker.typed.types.arguments.get(list).to_vec());
            let owner = self.generic_owner(def);
            let cause = if self.checker.inspect_generics && self.has_trait_opaque_result(def) {
                CapabilityCause::OpaqueMethodArgument
            } else {
                CapabilityCause::Argument
            };
            if nominal
                || self
                    .checker
                    .typed
                    .aggregates
                    .constructors
                    .contains_key(&def)
            {
                let nominal_ty = if nominal {
                    ty
                } else if let Some(result) = self.constructor_result_formation(ty, list) {
                    result
                } else {
                    continue;
                };
                let formation = self
                    .scratch
                    .nominal_formation_sites
                    .get(&site)
                    .copied()
                    .unwrap_or_default();
                let source = formation.expression.map_or(site, |node| site.child(node));
                let binding = if let Some(sources) = &mut nominal_sources {
                    sources.source(self, index, nominal_ty)?
                } else {
                    None
                };
                self.require_nominal_capabilities(
                    source,
                    nominal_ty,
                    NominalRequirementContext::Value {
                        capability_site: (!is_qualifier)
                            .then_some(formation.binding.map_or(source, |node| site.child(node))),
                        trait_binding: binding,
                    },
                )?;
            } else if let Some(&(trait_def, _)) = self.checker.typed.traits.method_traits.get(&def)
            {
                let (applied, own) =
                    arguments[1..].split_at(self.checker.generics.range(trait_def).len());
                self.require_argument_capabilities(site, trait_def, applied, cause)?;
                self.require_argument_capabilities(site, def, own, cause)?;
            } else if let Some(&implementation) = self.checker.inherent.methods.get(&def) {
                let (impl_args, method_args) =
                    arguments.split_at(self.checker.generics.range(implementation).len());
                self.require_argument_capabilities(site, implementation, impl_args, cause)?;
                self.require_argument_capabilities(site, def, method_args, cause)?;
            } else {
                self.require_argument_capabilities(site, owner, &arguments, cause)?;
            }
            let predicates = self.take_item_predicates(site, def);
            for predicate in predicates {
                if let Predicate::ForAll(id) = predicate {
                    if !quantified {
                        self.prove_callable_quantified(site, def, id, &arguments, None)?;
                    }
                    continue;
                }
                if let Predicate::ProjectionEq(left, right) = predicate {
                    let (left, right) =
                        self.instantiate_callable_equality(site, def, &arguments, left, right)?;
                    self.queue_projection_equality(site, left, right);
                    continue;
                }
                let subject = match predicate {
                    Predicate::Capability(ty, ..)
                    | Predicate::Type(ty, _)
                    | Predicate::WellFormed(ty) => ty,
                    Predicate::Trait(_) => continue,
                    _ => unreachable!(),
                };
                let ty =
                    self.apply_item_predicate(site, (owner, ty), predicate, subject, &arguments)?;
                match predicate {
                    Predicate::Capability(_, capability, _) => {
                        self.require_capability(site, ty, capability, cause)?;
                    }
                    Predicate::Type(_, region) => {
                        if self.explicit_projection_call(site) {
                            self.retain_captured_projection_use(site, ty.into());
                        }
                        let ty = if self.checker.typed.types.contains_projection(ty) {
                            self.normalize_required_type(site, ty)?
                        } else {
                            ty
                        };
                        let ty = self.caller_predicate_type(ty);
                        let source = self.outlives_argument_source(site, ty);
                        self.require_predicate(source, Predicate::Type(ty, region));
                    }
                    Predicate::WellFormed(_) => {
                        self.require_predicate(site, Predicate::WellFormed(ty));
                    }
                    _ => unreachable!(),
                }
            }
        }
        self.scratch.generic_items.clear();
        self.scratch.borrowed_family_calls =
            borrowed_family_calls.filter(|calls| calls.capacity() <= 64 && calls.is_empty());
        if let Some(sources) = &mut nominal_sources {
            sources.pending.clear();
            sources.active.clear();
        }
        self.scratch.nominal_quantifier_sources = nominal_sources;
        if let Some(qualifiers) = &mut self.scratch.constant_qualifiers {
            qualifiers.nominal_values.clear();
        }
        for index in 0..self.scratch.inferred_well_formed.len() {
            let (site, term) = self.scratch.inferred_well_formed[index];
            let ty = self.finish_term(term)?;
            if matches!(self.checker.typed.types.get(ty), Shape::Function { .. })
                && matches!(self.checker.syntax(site), Syntax::Closure { .. })
            {
                // Relations between inputs are premises of a call. A free
                // lifetime required to be static must already be static
                // where the closure is created.
                let typed = &mut self.checker.typed;
                let summary = self.scratch.region_types.summary(typed, ty);
                for region in summary.required_static_regions() {
                    typed.contracts.uses.push((
                        self.regions.root,
                        site,
                        Predicate::Region(region, Region::Static),
                    ));
                }
                if self.scratch.region_types.exhausted {
                    return Err(self
                        .checker
                        .error(site, "closure formation work budget exhausted"));
                }
            } else {
                self.require_predicate(site, Predicate::WellFormed(ty));
            }
        }
        self.scratch.inferred_well_formed.clear();
        self.finish_callable_uses()
    }

    fn finish_callable_uses(&mut self) -> Result<()> {
        for index in 0..self.scratch.callable_uses.len() {
            let (link, item) = self.scratch.callable_uses[index];
            let item = self.finish_term(item)?;
            let link = &mut self.checker.typed.links[link].1;
            *link = if matches!(link, NodeLink::ClosurePointer(_)) {
                NodeLink::ClosurePointer(item)
            } else {
                NodeLink::Callable(item)
            };
        }
        self.scratch.callable_uses.clear();
        Ok(())
    }

    // Item bounds are obligations in the caller. A hole inferred from the
    // input of a function pointer may still mention the caller's lifetime
    // under that pointer's binder. Remove the extra depth only from free
    // references. Higher-ranked lifetimes owned by the argument stay bound.
    fn caller_predicate_type(&mut self, ty: TypeId) -> TypeId {
        let slots = self.universal_slots;
        if slots == 0 || !self.scratch.region_types.any_free_region(&self.checker.typed, ty, |region|
            matches!(region, Region::Bound { depth, index } if depth != 0 && index < slots)
        ) {
            return ty;
        }
        self.scratch.substitutions.reset();
        self.scratch.substitutions.rewrite(
            &mut self.checker.typed.types,
            ty,
            0,
            &|region, nesting| match region {
                Region::Bound { depth, index } if depth > nesting && index < slots => {
                    Region::Bound {
                        depth: nesting,
                        index,
                    }
                }
                _ => region,
            },
        )
    }

    fn apply_item_predicate(
        &mut self,
        site: Site,
        (owner, item): (DefId, TypeId),
        predicate: Predicate,
        subject: TypeId,
        arguments: &[Argument],
    ) -> Result<TypeId> {
        let term = if matches!(predicate, Predicate::Capability(..))
            && let Some(applied) = self.inherited_header_capability(item, subject)
        {
            applied
        } else if matches!(predicate, Predicate::WellFormed(_))
            && self.checker.for_lowir
            && self.checker.graph.has_source_sysroot()
            && self.projected_constructor(owner, subject)
        {
            // Formation checks the written projections in the specialized
            // constructor's scope. The call owns field inference.
            Annotation::new(
                self.checker,
                &mut self.scratch.terms,
                &mut self.scratch.annotations,
                None,
                None,
            )
            .substitute_generic_type(site, owner, subject, &[], arguments)?
        } else {
            self.apply_function_arguments(site, owner, subject, arguments)?
        };
        self.finish_term(term)
    }

    fn retain_folded_application(&mut self, site: Site, item: Term) -> Result<()> {
        let (item, Some(Shape::Item(def, _, list, lifetimes))) = self.shape(item) else {
            return Ok(());
        };
        let Some(written) = self.checker.folded_signature(def) else {
            return Ok(());
        };
        if lifetimes != List::EMPTY || self.checker.typed.types.has_regions(written) {
            return Ok(());
        }
        if item.concrete().is_some()
            && self
                .checker
                .reuse_folded_application((def, list), Some(site))
        {
            return Ok(());
        }
        let arguments = self
            .scratch
            .terms
            .item_arguments(&self.checker.typed.types, item, list)
            .to_vec();
        self.retain_folded_signature(site, def, written, (Cow::Owned(arguments), true))
    }

    fn retain_folded_signature(
        &mut self,
        site: Site,
        def: DefId,
        written: TypeId,
        (mut arguments, publish): (Cow<'_, [Argument]>, bool),
    ) -> Result<()> {
        if self.checker.typed.types.has_regions(written) {
            return Ok(());
        }
        let types = &mut self.checker.typed.types;
        let terms = &mut self.scratch.terms;
        for index in 0..arguments.len() {
            let written = arguments[index];
            let resolved = match written {
                Argument::Type(term) => {
                    let Some(ty) = terms.finish_known(types, term).map_err(|failure| {
                        self.checker.graph.type_diagnostic(site, failure.message())
                    })?
                    else {
                        return Ok(());
                    };
                    if types.has_regions(ty) {
                        return Ok(());
                    }
                    ty.into()
                }
                Argument::Const(value) => {
                    let value = terms.const_root(value);
                    if matches!(value, ConstArgument::Infer(_)) {
                        return Ok(());
                    }
                    Argument::Const(value)
                }
            };
            if resolved != written {
                arguments.to_mut()[index] = resolved;
            }
        }
        let key = (def, types.arguments.intern(&arguments));
        if !self
            .checker
            .reuse_folded_application(key, publish.then_some(site))
        {
            let generics = &self.checker.generics;
            let trait_method = self.checker.typed.traits.method_traits.get(&def).copied();
            let dispatch = trait_method.map(|(trait_def, _)| trait_def);
            let impl_owner = self.checker.inherent.methods.get(&def).copied();
            let independent_inputs = self.checker.folded_inputs(def).is_some();
            let checkpoint = independent_inputs.then(|| terms.checkpoint());
            let substitution = declarations::generics::substitute::Substitute::new(
                &mut self.checker.typed.types,
                terms,
                self.checker.graph,
                site,
                |parameter| {
                    function_argument(
                        generics,
                        trait_method,
                        impl_owner,
                        def,
                        &arguments,
                        parameter,
                    )
                },
            );
            let mut selections = Vec::new();
            let signature = if let Some(checkpoint) = checkpoint {
                let mut pending = Vec::new();
                let root = substitution
                    .collect_projections(&mut pending)
                    .apply_callable(written, true, &mut self.scratch.call_substitution)?;
                let memo = self
                    .trait_owner
                    .is_none()
                    .then_some(&mut self.scratch.trait_work.proof);
                let signature = self.checker.complete_folded_inputs(
                    site,
                    def,
                    terms,
                    (root, pending),
                    (memo, dispatch, &mut selections),
                )?;
                terms.resolve_checkpoint(checkpoint, false);
                signature
            } else {
                substitution.function_shape(written, &mut self.scratch.call_substitution)?
            };
            self.checker.retain_folded_application(
                site,
                key,
                signature,
                (dispatch, publish),
                selections,
            )?;
        }
        Ok(())
    }

    fn constructor_result_formation(&mut self, item: TypeId, arguments: List) -> Option<TypeId> {
        let types = &mut self.checker.typed.types;
        let Shape::Item(_, signature, ..) = types.get(item) else {
            unreachable!()
        };
        let Shape::Function {
            result, binders, ..
        } = types.get(signature)
        else {
            unreachable!()
        };
        // The callable region owner selects constructor lifetimes before
        // checking the obligations of the result application.
        if binders != 0 {
            return None;
        }
        let Shape::Aggregate(def, index, lifetimes, _) = types.get(result) else {
            unreachable!()
        };
        let lifetimes: Vec<_> = types
            .region_lists
            .get(lifetimes)
            .iter()
            .map(|&region| match region {
                Region::Bound { depth, index } if depth != 0 => Region::Bound {
                    depth: depth - 1,
                    index,
                },
                _ => region,
            })
            .collect();
        let lifetimes = types.region_lists.intern(&lifetimes);
        Some(types.intern(Shape::Aggregate(def, index, lifetimes, arguments)))
    }

    pub(super) fn retain_nominal_binding_source(
        &mut self,
        (local, first): (Term, usize),
        binding: Site,
    ) {
        let end = self.scratch.generic_items.len();
        if first == end {
            return;
        }
        let (term, shape) = self.shape(local);
        if self.checker.generics.nominal_has_quantifiers(shape)
            || self.checker.opaque_readiness.is_some()
                && self.checker.generics.has_nominal_trait_bounds(shape)
        {
            let source = self.transparent(binding);
            self.scratch
                .nominal_quantifier_sources
                .get_or_insert_with(Box::default)
                .pending
                .push(NominalBinding {
                    items: first..end,
                    source,
                    term,
                    ty: term.concrete(),
                });
        }
    }

    pub(super) fn require_nominal_capabilities(
        &mut self,
        site: Site,
        ty: TypeId,
        context: NominalRequirementContext,
    ) -> Result<()> {
        let shape = self.checker.typed.types.get(ty);
        let Shape::Aggregate(_, nominal, regions, args) = shape else {
            return Ok(());
        };
        let projected = self.checker.typed.aggregates.nominals[nominal as usize].projected_fields;
        let trait_bounds = self.checker.generics.has_nominal_trait_bounds(Some(shape));
        if !trait_bounds && args == List::EMPTY && (regions == List::EMPTY || !projected) {
            return Ok(());
        }
        let (capability_site, annotation, nominal_binding) = match context {
            NominalRequirementContext::Annotation(cause) => (None, cause, None),
            NominalRequirementContext::Value {
                capability_site,
                trait_binding,
            } => (capability_site, None, trait_binding),
        };
        let lifetime_binding = annotation.is_none()
            && self.scoped_lifetime_record(nominal, regions, args)
            && matches!(self.checker.syntax(site), Syntax::Binding { .. });
        let scoped_traits = annotation.is_some() && trait_bounds;
        if !scoped_traits {
            self.checker.prepare_applications()?;
        }
        self.with_nominal_requirements(site, ty, trait_bounds, |body, predicates| {
            if scoped_traits {
                for &predicate in predicates {
                    if let Predicate::Trait(goal) = predicate {
                        body.queue_annotation_trait(site, goal);
                    }
                }
                // The written annotation determines its trait application.
                // Applied field properties complete before capability checks.
                body.checker.prepare_applications()?;
            }
            let mut quantified = None;
            for &predicate in predicates {
                match predicate {
                    Predicate::Capability(ty, capability, cause) => {
                        let (source, cause) = if let Some(source) = capability_site {
                            (source, CapabilityCause::ValueNominalArgument)
                        } else {
                            (site, annotation.unwrap_or(cause))
                        };
                        body.require_capability(source, ty, capability, cause)?;
                    }
                    Predicate::Trait(_) if scoped_traits => {}
                    Predicate::Trait(goal)
                        if body.checker.is_auto_trait(goal.definition)
                            && matches!(
                                body.checker.typed.types.get(goal.subject),
                                Shape::Opaque(..)
                            )
                            && let Some(binding) = nominal_binding =>
                    {
                        body.queue_annotation_trait(binding, goal);
                    }
                    Predicate::Trait(goal) if lifetime_binding => {
                        body.queue_lifetime_record_trait(site, goal);
                    }
                    Predicate::Trait(goal) if projected => {
                        body.queue_projected_nominal_trait(site, goal);
                    }
                    Predicate::Trait(goal) => body.queue_trait(site, goal),
                    Predicate::ForAll(id) => {
                        if *quantified.get_or_insert_with(|| body.first_nominal_quantifiers(ty)) {
                            body.queue_nominal_quantified(nominal_binding.unwrap_or(site), ty, id);
                        }
                    }
                    Predicate::ProjectionEq(left, right) => {
                        body.queue_projection_equality(site, left, right);
                    }
                    _ => body.require_predicate(site, predicate),
                }
            }
            Ok(())
        })
    }

    pub(super) fn instantiate_callable_equality(
        &mut self,
        site: Site,
        def: DefId,
        arguments: &[Argument],
        left: TypeId,
        right: TypeId,
    ) -> Result<(TypeId, TypeId)> {
        let generics = &self.checker.generics;
        let trait_method = self.checker.typed.traits.method_traits.get(&def).copied();
        let impl_owner = self.checker.inherent.methods.get(&def).copied();
        let mut substitute = declarations::generics::substitute::Substitute::new(
            &mut self.checker.typed.types,
            &mut self.scratch.terms,
            self.checker.graph,
            site,
            |parameter| {
                function_argument(
                    generics,
                    trait_method,
                    impl_owner,
                    def,
                    arguments,
                    parameter,
                )
            },
        );
        let left = substitute.apply(left)?.resolved_type()?;
        let right = substitute.apply(right)?.resolved_type()?;
        Ok((left, right))
    }
}

fn has_caller_region(
    crate_data: &TypedCrate,
    walk: &mut super::super::regions::types::Walk,
    ty: TypeId,
) -> bool {
    let types = &crate_data.types;
    if !types.has_regions(ty) {
        return false;
    }
    if let Shape::Reference(_, region, referent) = types.get(ty)
        && !types.has_regions(referent)
    {
        return matches!(region, Region::Bound { .. });
    }
    walk.summary(crate_data, ty)
        .free
        .iter()
        .any(|region| matches!(region, Region::Bound { .. }))
}

pub(super) fn function_argument(
    generics: &declarations::Generics,
    trait_method: Option<(DefId, DefId)>,
    impl_owner: Option<DefId>,
    def: DefId,
    arguments: &[Argument],
    parameter: DefId,
) -> Option<Argument> {
    if let Some((trait_def, self_def)) = trait_method {
        let (capture, own) = arguments.split_at(1 + generics.range(trait_def).len());
        return if parameter == self_def {
            Some(capture[0])
        } else {
            generics
                .argument(trait_def, &capture[1..], parameter)
                .or_else(|| generics.argument(def, own, parameter))
        };
    }
    if let Some(owner) = impl_owner {
        let (capture, own) = arguments.split_at_checked(generics.range(owner).len())?;
        return generics
            .argument(owner, capture, parameter)
            .or_else(|| generics.argument(def, own, parameter));
    }
    generics.argument(def, arguments, parameter)
}
