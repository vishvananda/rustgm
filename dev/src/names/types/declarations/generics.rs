use crate::names::types::FactResult;
use crate::source::output_index;
mod const_arguments;
mod formation;
mod parameter_constraints;
mod record_results;
mod signature_regions;
use crate::names::types::store::length_words;
pub(super) use formation::storage_requirement;
pub(in crate::names::types) use formation::{
    NominalApplications, rebase_callable_goal, rebase_callable_requirement, rebase_callable_types,
    rewrite_goal_regions,
};
pub(in crate::names::types) use parameter_constraints::{
    ConstraintParameter, ParameterConstraints,
};
pub(in crate::names::types) use record_results::ProjectedRecordResult;
pub(in crate::names::types) use signature_regions::SignatureRegions;
pub(in crate::names::types) mod substitute;

use crate::fasthash::HashSet;

use crate::names::Kind;
use crate::syntax::items::GenericKind;

use super::{
    Annotation, CONST_CAPTURE, Checker, Class, DefId, ExpansionError, Graph, HashMap, IntType,
    ItemKind, List, Literal, Missing, Namespace, NonZeroU32, Predicate, Primitive, Region,
    RegionFact, RegionOrigin, RegionUnit, Result, Shape, Site, Syntax, Term, Terms, TypeId,
    TypedCrate, Types, UnaryOp, instances, is_lifetime, path_arguments, regions, site_key, store,
};

#[derive(Clone, Copy)]
pub(in crate::names::types) struct ParameterDecl {
    pub(in crate::names::types) def: DefId,
    pub(in crate::names::types) owner: DefId,
    site: Site,
    pub(super) default: Option<Site>,
    pub(in crate::names::types) kind: GenericKind,
    pub(in crate::names::types) required: u8,
    pub(in crate::names::types) sized: bool,
}

pub(in crate::names::types) const SIZED: u8 = 1;
pub(in crate::names::types) const COPY: u8 = 2;
pub(in crate::names::types) const CLONE: u8 = 4;
// Source Copy is proved by a trait predicate. This bit describes storage
// of the rigid parameter inside its defining scope.
pub(in crate::names::types) const SOURCE_COPY: u8 = 8;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(in crate::names::types) enum ConstArgument {
    Scalar { ty: TypeId, bits: [u8; 16] },
    Variant { ty: TypeId, ordinal: u32 },
    Aggregate { ty: TypeId, value: u32 },
    Parameter(DefId),
    Infer(u32),
}

impl ConstArgument {
    pub(in crate::names::types) fn scalar(ty: TypeId, bits: u128) -> Self {
        Self::Scalar {
            ty,
            bits: bits.to_ne_bytes(),
        }
    }

    pub(in crate::names::types) fn is_closed(self) -> bool {
        matches!(
            self,
            Self::Scalar { .. } | Self::Variant { .. } | Self::Aggregate { .. }
        )
    }

    const INFERENCE_BIT: u32 = 1 << 31;

    pub(in crate::names::types) fn inference_parameter(index: u32) -> DefId {
        DefId::new((Self::INFERENCE_BIT | index) as usize)
    }

    pub(in crate::names::types) fn from_array_parameter(parameter: DefId) -> Self {
        let index = parameter.ordinal();
        if index & Self::INFERENCE_BIT != 0 {
            Self::Infer(index & !Self::INFERENCE_BIT)
        } else {
            Self::Parameter(parameter)
        }
    }

    pub(in crate::names::types) fn array(self) -> Option<[u32; 2]> {
        let Self::Scalar { ty, bits } = self else {
            return None;
        };
        debug_assert_eq!(ty, Primitive::Integer(IntType::Usize).ty());
        Some(length_words(u64::try_from(u128::from_ne_bytes(bits)).ok()?))
    }

    pub(in crate::names::types) fn array_length(length: u64) -> Self {
        Self::scalar(Primitive::Integer(IntType::Usize).ty(), u128::from(length))
    }
}

#[derive(Clone, Copy, Eq, Hash, PartialEq)]
pub(in crate::names::types) enum Argument {
    Type(Term),
    Const(ConstArgument),
}

#[derive(Clone, Copy, Eq, Hash, PartialEq)]
struct Application {
    owner: DefId,
    lifetimes: List,
    arguments: List,
}

#[derive(Default)]
pub(in crate::names::types) struct Generics {
    declarations: HashMap<DefId, (u32, u32)>,
    pub(in crate::names::types) parameters: Vec<ParameterDecl>,
    indices: HashMap<DefId, u32>,
    anonymous_starts: Option<Box<HashMap<DefId, u32>>>,
    arguments: store::Lists<Argument>,
    applications: HashMap<Application, TypeId>,
    pub(in crate::names::types) defaults: HashMap<DefId, Argument>,
    lifetime_types: Option<Box<HashSet<Site>>>,
    default_lifetime_bounds: Option<Box<HashSet<Site>>>,
    object_defaults: Option<Box<HashMap<DefId, ObjectDefault>>>,
    nominals_with_trait_bounds: HashMap<DefId, bool>,
    nominals_with_capabilities: HashSet<DefId>,
    active_defaults: Vec<DefId>,
    const_types: HashMap<DefId, TypeId>,
    active_const_types: Vec<DefId>,
    active_aliases: crate::fasthash::HashSet<DefId>,
    aliases_with_bounds: Vec<DefId>,
    pub(in crate::names::types) projection_aliases: HashSet<DefId>,
    deferred_object_aliases: Option<Box<HashSet<DefId>>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ObjectDefault {
    Static,
    Parameter(u32),
    Ambiguous,
}

impl Generics {
    pub(in crate::names::types) fn accepts_explicit_arguments(
        &self,
        owner: DefId,
        range: &std::ops::Range<usize>,
        written: usize,
    ) -> bool {
        written == 0
            || self
                .anonymous_start(owner)
                .map_or(written <= range.len(), |first| {
                    written == first - range.start
                })
    }

    pub(super) fn is_anonymous(&self, owner: DefId, def: DefId) -> bool {
        self.anonymous_start(owner).is_some_and(|first| {
            self.indices
                .get(&def)
                .is_some_and(|&index| (first..self.range(owner).end).contains(&(index as usize)))
        })
    }

    fn anonymous_start(&self, owner: DefId) -> Option<usize> {
        self.anonymous_starts
            .as_ref()?
            .get(&owner)
            .map(|&index| index as usize)
    }

    pub(in crate::names::types) fn anonymous_parameters(
        &self,
        owner: DefId,
    ) -> std::ops::Range<usize> {
        self.anonymous_start(owner)
            .map_or(0..0, |first| first..self.range(owner).end)
    }

    pub(super) fn record_lifetime_type(&mut self, site: Site) {
        self.lifetime_types
            .get_or_insert_with(Box::default)
            .insert(site);
    }

    pub(super) fn record_deferred_object_alias(&mut self, alias: DefId) {
        self.deferred_object_aliases
            .get_or_insert_with(Box::default)
            .insert(alias);
    }

    pub(super) fn has_deferred_object_alias(&self, alias: DefId) -> bool {
        self.deferred_object_aliases
            .as_ref()
            .is_some_and(|aliases| aliases.contains(&alias))
    }

    pub(super) fn has_lifetime_type(&self, site: Site) -> bool {
        self.lifetime_types
            .as_ref()
            .is_some_and(|sites| sites.contains(&site))
    }

    pub(super) fn record_default_lifetime_bound(&mut self, owner: DefId, bound: Site) {
        if let Some(last) = self.range(owner).next_back()
            && self.parameters[last].default.is_some()
        {
            self.default_lifetime_bounds
                .get_or_insert_with(Box::default)
                .insert(bound);
        }
    }

    pub(super) fn default_bound_has_lifetime(&self, site: Site) -> bool {
        self.default_lifetime_bounds
            .as_ref()
            .is_some_and(|sites| sites.contains(&site))
    }
    pub(super) fn alias_is_active(&self, def: DefId) -> bool {
        self.active_aliases.contains(&def)
    }

    pub(in crate::names::types) fn has_parameter_defaults(&self) -> bool {
        self.parameters
            .iter()
            .any(|parameter| parameter.default.is_some())
    }

    pub(in crate::names::types) fn has_nominal_traits(&self) -> bool {
        !self.nominals_with_trait_bounds.is_empty()
    }

    pub(in crate::names::types) fn record_nominal_bounds(
        &mut self,
        owner: DefId,
        predicates: &[(Site, Predicate)],
    ) {
        let quantified = predicates
            .iter()
            .any(|&(_, p)| matches!(p, Predicate::ForAll(_)));
        if quantified
            || predicates
                .iter()
                .any(|&(_, p)| matches!(p, Predicate::Trait(_)))
        {
            self.nominals_with_trait_bounds.insert(owner, quantified);
        }
        if self.parameters[self.range(owner)]
            .iter()
            .any(|p| p.required & (COPY | CLONE) != 0)
            || predicates.iter().any(|&(_, p)| {
                matches!(
                    p,
                    Predicate::Capability(
                        _,
                        regions::Capability::Copy | regions::Capability::Clone,
                        _
                    )
                )
            })
        {
            self.nominals_with_capabilities.insert(owner);
        }
    }

    pub(super) fn has_nominal_requirements(&self) -> bool {
        self.has_nominal_traits() || !self.nominals_with_capabilities.is_empty()
    }

    pub(in crate::names::types) fn has_nominal_trait_bounds<T: Copy>(
        &self,
        shape: Option<Shape<T>>,
    ) -> bool {
        matches!(shape, Some(Shape::Aggregate(def, ..)) if self.nominals_with_trait_bounds.contains_key(&def))
    }

    pub(in crate::names::types) fn nominal_has_quantifiers<T: Copy>(
        &self,
        shape: Option<Shape<T>>,
    ) -> bool {
        matches!(shape, Some(Shape::Aggregate(def, ..)) if self.nominals_with_trait_bounds.get(&def) == Some(&true))
    }

    pub(super) fn has_const_parameters(&self) -> bool {
        self.parameters
            .iter()
            .any(|parameter| matches!(parameter.kind, GenericKind::Const))
    }

    pub(in crate::names::types) fn range(&self, owner: DefId) -> std::ops::Range<usize> {
        let (start, end) = self.declarations.get(&owner).copied().unwrap_or_default();
        start as usize..end as usize
    }

    pub(in crate::names::types) fn argument(
        &self,
        owner: DefId,
        arguments: &[Argument],
        parameter: DefId,
    ) -> Option<Argument> {
        self.argument_in_range(self.range(owner), arguments, parameter)
    }

    pub(in crate::names::types) fn argument_in_range(
        &self,
        range: std::ops::Range<usize>,
        arguments: &[Argument],
        parameter: DefId,
    ) -> Option<Argument> {
        let parameters = &self.parameters[range.clone()];
        if parameters.len() <= 8 {
            return parameters
                .iter()
                .position(|decl| decl.def == parameter)
                .and_then(|offset| arguments.get(offset).copied());
        }
        let &index = self.indices.get(&parameter)?;
        let index = index as usize;
        if !range.contains(&index) {
            return None;
        }
        arguments.get(index - range.start).copied()
    }

    pub(in crate::names::types) fn parameter_owner(&self, def: DefId) -> Option<DefId> {
        self.indices
            .get(&def)
            .map(|&slot| self.parameters[slot as usize].owner)
    }

    pub(in crate::names::types) fn const_parameter(&self, def: DefId) -> Option<TypeId> {
        self.const_types.get(&def).copied()
    }

    pub(in crate::names::types) fn export_generics(self) -> Option<Box<Self>> {
        if self.declarations.is_empty() {
            return None;
        }
        Some(Box::new(Self {
            declarations: self.declarations,
            parameters: self.parameters,
            defaults: self.defaults,
            const_types: self.const_types,
            anonymous_starts: self.anonymous_starts,
            ..Self::default()
        }))
    }

    pub(in crate::names::types) fn import_frame(
        &mut self,
        owner: DefId,
        site: Site,
        frame: impl Iterator<Item = (DefId, Option<TypeId>, Option<Argument>, u8, bool)>,
        explicit_count: usize,
    ) -> Option<std::ops::Range<usize>> {
        let first = self.parameters.len();
        for (def, const_ty, default, required, sized) in frame {
            let slot = u32::try_from(self.parameters.len()).ok()?;
            if self.indices.insert(def, slot).is_some() {
                return None;
            }
            let kind = if let Some(ty) = const_ty {
                self.const_types.insert(def, ty);
                GenericKind::Const
            } else {
                GenericKind::Type
            };
            self.parameters.push(ParameterDecl {
                def,
                owner,
                site,
                default: None,
                kind,
                required,
                sized,
            });
            if let Some(default) = default {
                self.defaults.insert(def, default);
            }
        }
        let end = self.parameters.len();
        if explicit_count > end - first {
            return None;
        }
        if explicit_count < end - first {
            self.anonymous_starts
                .get_or_insert_with(Box::default)
                .insert(owner, u32::try_from(first + explicit_count).ok()?);
        }
        if first != end {
            self.declarations.insert(
                owner,
                (u32::try_from(first).ok()?, u32::try_from(end).ok()?),
            );
        }
        Some(first..end)
    }
}

impl Checker<'_> {
    pub(in crate::names::types) fn check_signature_nominals(&mut self) -> Result<()> {
        if self.typed.contracts.nominals.is_empty() && !self.typed.types.has_generic_aggregates() {
            return Ok(());
        }
        let mut declared_capabilities = false;
        let mut declared_outlives = false;
        let declared_traits = self.generics.has_nominal_traits();
        for nominal in self.typed.contracts.nominals.values() {
            for &(_, predicate) in &nominal.declared {
                declared_capabilities |= matches!(predicate, Predicate::Capability(..));
                declared_outlives |= matches!(predicate, Predicate::Type(..));
            }
        }
        let scoped_storage = self.typed.types.scoped_storage_requirements;
        let check_capabilities = scoped_storage
            || declared_capabilities
            || self
                .generics
                .parameters
                .iter()
                .any(|param| param.required & (COPY | CLONE) != 0);
        if !check_capabilities && !declared_outlives && !declared_traits {
            return Ok(());
        }
        if self.generics.has_nominal_requirements() {
            self.check_initializer_nominal_traits()?;
        }
        let mut proof = regions::Proof::default();
        let inspect = self.listing.semantics && declared_traits;
        let mut inspection = signature_regions::SignatureInspection::default();
        let mut applications = formation::NominalApplications::default();
        let mut trait_assumptions = super::traits::Assumptions::default();
        let mut trait_proof = super::traits::TraitProof::default();
        let mut trait_terms = Terms::default();
        let mut substitutions = regions::substitute::Substituter::default();
        let mut previous_nominal = None;
        let mut previous_bounds = Vec::new();
        let destructors: crate::fasthash::HashSet<_> = self
            .typed
            .aggregates
            .destructors
            .values()
            .copied()
            .collect();
        let bodies = self.typed.functions.len();
        let members = if declared_traits || scoped_storage {
            self.typed.associated.members.len()
        } else {
            0
        };
        for index in 0..bodies + members {
            let (def, source, signature, body) = if index < bodies {
                let function = self.typed.functions[index];
                (
                    function.def,
                    function.source,
                    function.signature,
                    Some(function.body),
                )
            } else {
                let def = self.typed.associated.members[index - bodies].def;
                let Some(source) = self.graph.def(def).site else {
                    continue;
                };
                if !self.typed.traits.method_traits.contains_key(&def)
                    || self
                        .typed
                        .functions
                        .binary_search_by_key(&def, |function| function.def)
                        .is_ok()
                {
                    continue;
                }
                let Shape::Item(_, signature, ..) =
                    self.typed.types.get(self.typed.definition_type(def)?)
                else {
                    unreachable!();
                };
                (def, source, signature, None)
            };
            if destructors.contains(&def) {
                continue;
            }
            let types = &self.typed.types;
            let Shape::Function {
                binders,
                parameters,
                result,
                ..
            } = types.get(signature)
            else {
                unreachable!()
            };
            if inspect {
                inspection.inputs(self, source, signature);
                inspection.goals.clear();
                inspection.capabilities.clear();
            }
            let mut started = false;
            let mut started_traits = false;
            let mut scoped_size = false;
            let input_count = if inspect { inspection.inputs.len() } else { 1 };
            for index in 0..input_count {
                let site = if inspect {
                    let (site, ty) = inspection.inputs[index];
                    applications.start([ty]);
                    site
                } else {
                    applications.start(
                        std::iter::once(result)
                            .chain(self.typed.types.lists.get(parameters).iter().copied()),
                    );
                    source
                };
                while let Some((ty, depth)) = applications.next(&self.typed.types) {
                    let mut field_owner = (inspect && depth == 0 && body.is_some()).then_some(ty);
                    if previous_nominal != Some(ty) {
                        previous_bounds = self.nominal_requirements(source, ty, false)?;
                        previous_nominal = Some(ty);
                    }
                    for &bound in &previous_bounds {
                        if let Some(requirement) = formation::rebase_nominal_requirement(
                            &mut self.typed,
                            &mut substitutions,
                            bound,
                            depth,
                        ) {
                            if inspect && let Predicate::Trait(goal) = requirement {
                                inspection.goals.push((site, field_owner.take(), goal));
                                continue;
                            }
                            if !started_traits {
                                trait_assumptions.clear();
                                trait_assumptions.extend(self, def, source)?;
                                started_traits = true;
                                if !started {
                                    proof.start(binders, 0, &[]);
                                    started = true;
                                }
                                for &(site, predicate) in &trait_assumptions.implied {
                                    proof.predicate(&self.typed, predicate, true, site);
                                }
                            }
                            if !trait_proof.prove_type_requirement(
                                self,
                                source,
                                &mut trait_terms,
                                &trait_assumptions,
                                requirement,
                                &mut proof,
                            )? {
                                let message = if matches!(requirement, Predicate::ForAll(_)) {
                                    "nominal type argument must satisfy its quantified bound"
                                } else {
                                    "nominal type argument must implement its declared trait"
                                };
                                return Err(self.error(source, message));
                            }
                        }
                        if matches!(bound, Predicate::Type(..)) && depth == 0 {
                            self.typed
                                .contracts
                                .nominal_implied_types
                                .entry(def)
                                .or_default()
                                .push(bound);
                        }
                        if check_capabilities
                            && let Predicate::Capability(ty, capability, _) = bound
                            && !capability.holds(&self.typed.types, ty)
                        {
                            scoped_size |=
                                scoped_storage && capability == regions::Capability::Sized;
                            if inspect {
                                inspection.capabilities.push((source, bound));
                                continue;
                            }
                            if !started {
                                started = true;
                                proof.start(binders, 0, &[]);
                            }
                            proof.predicate(&self.typed, bound, false, source);
                        }
                    }
                }
            }
            if started {
                if started_traits {
                    // Nominal inputs can contribute implied outlives bounds.
                    // Install the full signature after collecting all inputs.
                    proof.signature(&self.typed, signature, def, source);
                } else if scoped_size {
                    trait_assumptions.clear();
                    trait_assumptions.extend(self, def, source)?;
                    for &(site, assumption) in &trait_assumptions.implied {
                        if matches!(assumption, Predicate::Capability(..)) {
                            proof.predicate(&self.typed, assumption, true, site);
                        }
                    }
                } else if let Some(signature) = self.typed.contracts.signatures.get(&def) {
                    for &(site, assumption) in &signature.predicates {
                        if matches!(assumption, Predicate::Capability(..)) {
                            proof.predicate(&self.typed, assumption, true, site);
                        }
                    }
                }
                proof.prove_capabilities(&self.typed, self.graph, source, [])?;
            }
            if started_traits {
                proof.check(self.graph, source).map_err(|_| self.error(
                    source,
                    "trait argument lifetime requirement is not satisfied: required lifetime does not outlive its target",
                ))?;
            }
            if inspect {
                inspection.check(
                    self,
                    def,
                    (source, body, signature),
                    (
                        &mut proof,
                        &mut trait_assumptions,
                        &mut trait_proof,
                        &mut trait_terms,
                    ),
                )?;
            }
        }
        Ok(())
    }

    pub(in crate::names::types) fn nominal_requirements(
        &mut self,
        site: Site,
        ty: TypeId,
        keep_satisfied: bool,
    ) -> Result<Vec<Predicate>> {
        use regions::{Capability, CapabilityCause};
        let Shape::Aggregate(owner, _, lifetimes, arguments) = self.typed.types.get(ty) else {
            return Ok(Vec::new());
        };
        let types = &self.typed.types;
        let arguments = types.arguments.get(arguments);
        let mut predicates = Vec::new();
        let requirement_origin = CapabilityCause::NominalArgument;
        for (slot, argument) in self.generics.range(owner).zip(arguments) {
            let Argument::Type(ty) = *argument else {
                continue;
            };
            let param = self.generics.parameters[slot];
            let ty = ty.resolved_type()?;
            if param.sized && (keep_satisfied || !types.sized(ty)) {
                predicates.push(Predicate::Capability(
                    ty,
                    Capability::Sized,
                    requirement_origin,
                ));
            }
            if !types.well_formed(ty) {
                // An argument such as `[T::Out; N]` is well-formed where the
                // scope's assumptions make its elements sized.
                let mut elements = Vec::new();
                types.formation_sized_requirements(ty, &mut elements);
                predicates.extend(elements.into_iter().map(|element| {
                    Predicate::Capability(element, Capability::Sized, requirement_origin)
                }));
            }
            // A source Copy bound supplies the same rigid capability as the
            // builtin when comparing a Drop impl to its nominal declaration.
            // Ordinary formation still proves the actual source trait goal.
            if (param.required & COPY != 0 && (keep_satisfied || !types.is_copy(ty)))
                || (keep_satisfied && param.required & SOURCE_COPY != 0)
            {
                predicates.push(Predicate::Capability(
                    ty,
                    Capability::Copy,
                    requirement_origin,
                ));
            } else if param.required & CLONE != 0 && (keep_satisfied || !types.is_clone(ty)) {
                predicates.push(Predicate::Capability(
                    ty,
                    Capability::Clone,
                    requirement_origin,
                ));
            }
        }
        let Some(nominal) = self
            .typed
            .contracts
            .nominals
            .get(&owner)
            .filter(|nominal| !nominal.declared.is_empty())
        else {
            return Ok(predicates);
        };
        if let [(_, Predicate::Trait(goal))] = nominal.declared.as_slice()
            && types.has_regions(ty)
            && goal.arguments == List::EMPTY
            && let Shape::Parameter(parameter, _) = types.get(goal.subject)
            && let Some(Argument::Type(subject)) =
                self.generics.argument(owner, arguments, parameter)
            && let Some(subject) = subject.concrete()
        {
            let written = types.region_lists.get(goal.lifetimes);
            if written.len() == types.region_lists.get(lifetimes).len()
                && regions::substitute::is_identity(written)
            {
                // A forwarded bound uses the applied subject and the same
                // lifetime slots. The caller still owns its proof scope.
                predicates.push(Predicate::Trait(super::traits::Application {
                    subject,
                    lifetimes,
                    ..*goal
                }));
                return Ok(predicates);
            }
        }
        let arguments = arguments.to_vec();
        let lifetimes = types.region_lists.get(lifetimes).to_vec();
        let mut defined = nominal.declared.clone();
        let mut reuses_formed = false;
        if !types.has_regions(ty)
            && !types.has_parameters(ty)
            && !types.contains_projection(ty)
            && let Some(formed) = &self.typed.traits.normalized_predicates
        {
            // Formation proved these shapes under the other written bounds
            // of the same nominal. Keep those bounds when substituting, and
            // keep the original projections if the application carries an
            // independent lifetime or parameter proof.
            for (index, (_, predicate)) in defined.iter_mut().enumerate() {
                let Some(&revised) = formed.get(&(owner, index)) else {
                    continue;
                };
                let region_free = match (*predicate, revised) {
                    (Predicate::Trait(original), Predicate::Trait(revised)) => {
                        !original.has_regions(types) && !revised.has_regions(types)
                    }
                    (Predicate::Capability(original, ..), Predicate::Capability(revised, ..)) => {
                        !types.has_regions(original) && !types.has_regions(revised)
                    }
                    _ => false,
                };
                if region_free {
                    *predicate = revised;
                    reuses_formed = true;
                }
            }
        }
        let substitute_region = |region| match region {
            Region::Bound { depth: 0, index } => lifetimes[index as usize],
            _ => region,
        };
        let mut terms = Terms::default();
        let mut facts = Vec::new();
        let mut annotation = Annotation::new(self, &mut terms, &mut facts, None, None);
        for (_, predicate) in defined {
            let predicate = match predicate {
                Predicate::ForAll(id) => {
                    let checker = &mut *annotation.checker;
                    let mut clause = checker.typed.quantified(id);
                    clause.substitute_outer(
                        &mut checker.typed.types,
                        &mut annotation.substitutions,
                        &lifetimes,
                    );
                    clause.substitute_arguments(
                        &mut checker.typed.types,
                        annotation.terms,
                        checker.graph,
                        site,
                        |def| checker.generics.argument(owner, &arguments, def),
                    )?;
                    checker.typed.intern_quantified(clause)
                }
                Predicate::Capability(ty, capability, _) => {
                    let ty = annotation
                        .substitute_generic_type(site, owner, ty, &lifetimes, &arguments)?;
                    Predicate::Capability(ty.resolved_type()?, capability, requirement_origin)
                }
                Predicate::Type(ty, region) => {
                    let ty = annotation
                        .substitute_generic_type(site, owner, ty, &lifetimes, &arguments)?;
                    Predicate::Type(ty.resolved_type()?, substitute_region(region))
                }
                Predicate::Region(a, b) => {
                    Predicate::Region(substitute_region(a), substitute_region(b))
                }
                Predicate::Trait(goal) => Predicate::Trait(
                    annotation
                        .substitute_trait_application(site, goal, owner, &lifetimes, &arguments)?,
                ),
                Predicate::ProjectionEq(left, right) => Predicate::ProjectionEq(
                    annotation
                        .substitute_generic_type(site, owner, left, &lifetimes, &arguments)?
                        .resolved_type()?,
                    annotation
                        .substitute_generic_type(site, owner, right, &lifetimes, &arguments)?
                        .resolved_type()?,
                ),
                Predicate::WellFormed(_) => unreachable!(),
            };
            predicates.push(predicate);
        }
        if reuses_formed {
            let mut seen = crate::fasthash::HashSet::default();
            predicates.retain(|&predicate| {
                !matches!(predicate, Predicate::Trait(goal) if !goal.has_regions(&self.typed.types))
                    || seen.insert(predicate)
            });
        }
        Ok(predicates)
    }

    pub(super) fn reserve_generic_parameters(
        &mut self,
        drop_impls: &super::destruction::DropImpls,
        associated: &super::receivers::Associated,
    ) -> Result<()> {
        if self.graph.anonymous_type_inputs().is_empty()
            && self
                .graph
                .modules
                .files
                .iter()
                .all(|file| file.arena.items.generics.is_empty())
        {
            return Ok(());
        }
        let mut parameters = Vec::new();
        let mut where_bounds = HashMap::<DefId, Vec<Site>>::default();
        let mut anonymous_inputs = self.graph.anonymous_type_inputs();
        for (index, def) in self.graph.definitions.locals() {
            let Some(source) = def.site else { continue };
            let Syntax::Item(item, _) = self.syntax(source) else {
                continue;
            };
            let item = &self.graph.modules.file(source.file).arena.items.records[item.0 as usize];
            let associated_owner = def.kind == Kind::SelfType
                && matches!(item.kind, ItemKind::Impl { .. })
                && (drop_impls.owns(def.scope) || associated.owns(def.scope))
                || def.kind == Kind::Trait && (self.for_lowir || self.listing.semantics);
            let generic_impl = associated_owner && matches!(item.kind, ItemKind::Impl { .. });
            if !associated_owner
                && !matches!(
                    def.kind,
                    Kind::Alias | Kind::Struct | Kind::Enum | Kind::Function
                )
            {
                continue;
            }
            let owner = DefId::new(index);
            let count = anonymous_inputs
                .iter()
                .take_while(|&&(function, _)| function == owner)
                .count();
            let (anonymous, remaining) = anonymous_inputs.split_at(count);
            anonymous_inputs = remaining;
            if self.children(source, item.generics).len() == 0 && anonymous.is_empty() {
                continue;
            }
            parameters.clear();
            parameters.extend(
                self.children(source, item.generics)
                    .filter_map(|s| self.graph.unwrapped(s)),
            );
            where_bounds.clear();
            for predicate in self.children(source, item.where_clause) {
                if let Syntax::Where(None, subject, bounds) = self.syntax(predicate)
                    && let Some(&parameter) = self.references.get(&predicate.child(subject))
                    && self.graph.def(parameter).kind == Kind::Generic
                {
                    where_bounds
                        .entry(parameter)
                        .or_default()
                        .extend(self.children(predicate, bounds));
                }
            }
            let range_start = u32::try_from(self.generics.parameters.len())?;
            let (mut value_parameter, mut default_seen) = (false, false);
            for &site in &parameters {
                let Syntax::Generic(id) = self.syntax(site) else {
                    unreachable!()
                };
                let generic = &self.graph.modules.file(site.file).arena.items.generics[id as usize];
                if matches!(generic.kind, GenericKind::Lifetime) {
                    if value_parameter {
                        return Err(self.error(
                            site,
                            "lifetime parameters must precede type and const parameters",
                        ));
                    }
                    continue;
                }
                value_parameter = true;
                if def.kind == Kind::Function && generic.default.is_some() {
                    return Err(
                        self.error(site, "function generic parameters cannot have defaults")
                    );
                }
                if generic_impl && generic.default.is_some() {
                    return Err(self.error(site, "impl generic parameters cannot have defaults"));
                }
                if default_seen && generic.default.is_none() {
                    return Err(
                        self.error(site, "generic parameters with defaults must be trailing")
                    );
                }
                default_seen |= generic.default.is_some();
                let parameter = self.bindings[&site];
                self.typed.generic_parameters.push(parameter);
                self.generics
                    .indices
                    .insert(parameter, u32::try_from(self.generics.parameters.len())?);
                let (mut required, mut sized) = (0, false);
                if matches!(generic.kind, GenericKind::Type) {
                    let bounds = || {
                        self.children(site, generic.bounds)
                            .chain(where_bounds.get(&parameter).into_iter().flatten().copied())
                    };
                    let default = (self.for_lowir && self.graph.syntax_features.trait_objects)
                        .then(|| self.object_parameter_default(&parameters, bounds()))
                        .flatten();
                    let (relaxed, flags) = self.parameter_capabilities(bounds(), true)?;
                    required = flags;
                    sized = !relaxed || flags & (SIZED | COPY | CLONE | SOURCE_COPY) != 0;
                    if let Some(default) = default {
                        self.generics
                            .object_defaults
                            .get_or_insert_with(Box::default)
                            .insert(parameter, default);
                    }
                }
                self.generics.parameters.push(ParameterDecl {
                    def: parameter,
                    owner: DefId::new(index),
                    site,
                    default: generic.default.map(|node| site.child(node)),
                    kind: generic.kind,
                    required,
                    sized,
                });
            }
            if !anonymous.is_empty() {
                self.reserve_anonymous_parameters(owner, anonymous)?;
            }
            if value_parameter || !anonymous.is_empty() {
                if def.kind == Kind::Function {
                    self.typed.templates.insert(
                        DefId::new(index),
                        instances::Template::new(
                            self.generics.parameters[range_start as usize..]
                                .iter()
                                .map(|parameter| parameter.def),
                        ),
                    );
                }
                self.generics.declarations.insert(
                    DefId::new(index),
                    (range_start, u32::try_from(self.generics.parameters.len())?),
                );
            }
        }
        self.typed.generic_parameters.sort_unstable();
        Ok(())
    }

    fn reserve_anonymous_parameters(
        &mut self,
        owner: DefId,
        parameters: &[(DefId, DefId)],
    ) -> Result<()> {
        let start = u32::try_from(self.generics.parameters.len())?;
        self.generics
            .anonymous_starts
            .get_or_insert_with(Box::default)
            .insert(owner, start);
        for &(_, def) in parameters {
            let site = self.graph.def(def).source_site()?;
            let Syntax::TraitType(true, bounds) = self.syntax(site) else {
                unreachable!()
            };
            let (relaxed, required) =
                self.parameter_capabilities(self.children(site, bounds), true)?;
            self.typed.generic_parameters.push(def);
            self.generics
                .indices
                .insert(def, u32::try_from(self.generics.parameters.len())?);
            self.generics.parameters.push(ParameterDecl {
                def,
                owner,
                site,
                default: None,
                kind: GenericKind::Type,
                required,
                sized: !relaxed || required & (SIZED | COPY | CLONE | SOURCE_COPY) != 0,
            });
        }
        Ok(())
    }

    pub(in crate::names::types) fn parameterized(&self, def: DefId) -> bool {
        self.generics.declarations.contains_key(&def)
    }

    pub(in crate::names::types) fn inherit_library_parameters(
        &mut self,
        method: DefId,
        owner: DefId,
    ) {
        let range = self.generics.declarations[&owner];
        self.generics.declarations.insert(method, range);
    }

    pub(in crate::names::types) fn reserve_library_parameters(
        &mut self,
        owner: DefId,
        defs: &[DefId],
        site: Site,
    ) -> std::result::Result<(), Missing> {
        let first = self.generics.parameters.len();
        for &def in defs {
            let slot = output_index(self.generics.parameters.len())?;
            self.generics.parameters.push(ParameterDecl {
                def,
                owner,
                site,
                default: None,
                kind: GenericKind::Type,
                required: 0,
                sized: true,
            });
            self.generics.indices.insert(def, slot);
        }
        let end = self.generics.parameters.len();
        self.generics
            .declarations
            .insert(owner, (output_index(first)?, output_index(end)?));
        for slot in first..end {
            self.reserve_rigid_parameter(slot)?;
        }
        Ok(())
    }

    pub(in crate::names::types) fn rigid_arguments(&self, def: DefId) -> FactResult<Vec<Argument>> {
        self.rigid_argument_iter(def).collect()
    }

    pub(in crate::names::types) fn rigid_argument_iter(
        &self,
        def: DefId,
    ) -> impl ExactSizeIterator<Item = FactResult<Argument>> + '_ {
        self.generics.parameters[self.generics.range(def)]
            .iter()
            .map(|parameter| match parameter.kind {
                GenericKind::Type => self.typed.definition_type(parameter.def).map(Into::into),
                GenericKind::Const => Ok(Argument::Const(ConstArgument::Parameter(parameter.def))),
                GenericKind::Lifetime => unreachable!(),
            })
    }

    pub(in crate::names::types) fn reserve_rigid_parameter(
        &mut self,
        slot: usize,
    ) -> FactResult<()> {
        let parameter = self.generics.parameters[slot];
        if !matches!(parameter.kind, GenericKind::Type)
            || self.typed.definitions[parameter.def.index()].is_some()
        {
            return Ok(());
        }
        let ordinal = output_index(slot - self.generics.range(parameter.owner).start)?;
        let ty = self.typed.types.parameter(
            parameter.def,
            parameter.sized,
            parameter.required & (COPY | SOURCE_COPY) != 0,
            parameter.required & CLONE != 0,
        );
        self.typed
            .types
            .parameter_origins
            .insert(parameter.def, (parameter.owner, ordinal));
        self.typed.definitions[parameter.def.index()] = Some(ty);
        if self.listing.types && matches!(self.syntax(parameter.site), Syntax::Generic(_)) {
            self.record(parameter.site, ty, Some(parameter.def));
        }
        Ok(())
    }

    pub(super) fn capability(&self, name: Site) -> Option<u8> {
        let def = *self.references.get(&name)?;
        if self
            .constant_language
            .as_ref()
            .is_some_and(|language| language.sized == Some(def))
        {
            return Some(SIZED);
        }
        let info = self.graph.def(def);
        if info.kind != Kind::BuiltinTrait {
            return None;
        }
        match self.graph.names.get(info.name) {
            "Sized" => Some(SIZED),
            "Copy" => Some(COPY),
            "Clone" => Some(CLONE),
            _ => None,
        }
    }

    fn object_parameter_default(
        &self,
        parameters: &[Site],
        bounds: impl Iterator<Item = Site>,
    ) -> Option<ObjectDefault> {
        let mut chosen = None;
        for bound in bounds {
            let Syntax::Bound(false, None, path, _) = self.syntax(bound) else {
                continue;
            };
            let path = bound.child(path);
            if !is_lifetime(self, path) {
                continue;
            }
            let region = if self.name(path) == "static" {
                ObjectDefault::Static
            } else if let Some(&def) = self.references.get(&path)
                && let Some(index) = parameters
                    .iter()
                    .position(|site| self.bindings.get(site) == Some(&def))
            {
                ObjectDefault::Parameter(u32::try_from(index).ok()?)
            } else {
                continue;
            };
            match chosen {
                None => chosen = Some(region),
                Some(old) if old == region => {}
                _ => return Some(ObjectDefault::Ambiguous),
            }
        }
        chosen
    }

    pub(super) fn parameter_capabilities(
        &self,
        bounds: impl Iterator<Item = Site>,
        parameter: bool,
    ) -> Result<(bool, u8)> {
        let mut relaxed_sized = false;
        let mut wider_sizing = false;
        let mut flags = 0;
        for bound in bounds {
            let Syntax::Bound(relaxed, binder, name, _) = self.syntax(bound) else {
                continue;
            };
            if binder.is_some() && (relaxed || !(self.inspect_generics || self.for_lowir)) {
                continue;
            }
            let name = bound.child(name);
            if parameter && !relaxed && self.wider_sizing_bound(name) {
                wider_sizing = true;
            }
            if !relaxed
                && self
                    .graph
                    .role(crate::names::source_bindings::Role::Copy)
                    .is_some_and(|copy| self.resolved_type(name) == Some(copy))
            {
                flags |= SOURCE_COPY;
            }
            let Some(capability) = self.capability(name) else {
                continue;
            };
            if path_arguments(self, name, false)?.is_some_and(|args| !args.is_empty()) {
                return Err(self.error(name, "builtin traits do not accept generic arguments"));
            }
            if relaxed && capability == SIZED {
                if relaxed_sized {
                    return Err(
                        self.error(bound, "type parameter has repeated relaxed Sized bounds")
                    );
                }
                relaxed_sized = true;
            } else if !relaxed {
                flags |= capability;
            }
        }
        Ok((relaxed_sized || wider_sizing, flags))
    }

    pub(super) fn wider_sizing_bound(&self, name: Site) -> bool {
        let Some(language) = self
            .constant_language
            .as_deref()
            .filter(|_| self.graph.has_source_sysroot())
        else {
            return false;
        };
        self.resolved_type(name).is_some_and(|def| {
            language.pointee_sized == Some(def) || language.meta_sized == Some(def)
        })
    }

    pub(super) fn complete_parameter_declarations(&mut self, owner: DefId) -> Result<()> {
        for index in self.generics.range(owner) {
            let param = self.generics.parameters[index];
            if matches!(param.kind, GenericKind::Const) {
                self.const_parameter_type(param.def)?;
                if self.listing.semantics
                    || self.listing.types && self.graph.requests_feature("repr_simd")
                {
                    let ordinal = u32::try_from(index - self.generics.range(owner).start)?;
                    self.typed
                        .types
                        .parameter_origins
                        .insert(param.def, (owner, ordinal));
                }
            } else {
                self.reserve_rigid_parameter(index)?;
            }
        }
        Ok(())
    }

    pub(super) fn validate_alias_parameters(&mut self, owner: DefId, ty: TypeId) -> Result<()> {
        let range = self.generics.range(owner);
        if range.is_empty() {
            return Ok(());
        }
        let used = self.typed.types.type_parameters(ty);
        if self.generics.parameters[range]
            .iter()
            .any(|param| matches!(param.kind, GenericKind::Type) && !used.contains(&param.def))
        {
            return Err(self.error(
                self.graph.def(owner).source_site()?,
                "unused type parameter in alias",
            ));
        }
        Ok(())
    }

    pub(super) fn validate_defaults(&mut self) -> Result<()> {
        for index in 0..self.generics.parameters.len() {
            let param = self.generics.parameters[index];
            if param.default.is_none() {
                continue;
            }
            self.generic_default(param.owner, param)?;
        }
        Ok(())
    }

    pub(in crate::names::types) fn validate_closed_capabilities(&self) -> Result<()> {
        if !self.listing.semantics && self.typed.associated.owners.is_empty() {
            return Ok(());
        }
        let contracts = &self.typed.contracts;
        let predicates = self
            .typed
            .associated
            .predicates
            .values()
            .map(Vec::as_slice)
            .chain(
                contracts
                    .signatures
                    .values()
                    .map(|record| record.predicates.as_slice()),
            )
            .chain(
                contracts
                    .nominals
                    .values()
                    .map(|record| record.declared.as_slice()),
            );
        let types = &self.typed.types;
        let failure = predicates
            .flatten()
            .filter_map(|&(site, predicate)| {
                let Predicate::Capability(ty, capability, _) = predicate else {
                    return None;
                };
                if !capability.holds(types, ty)
                    && !self.has_erased_binder(site)
                    && super::traits::closed_type(types, ty, false)
                {
                    Some(site)
                } else {
                    None
                }
            })
            .min_by_key(|&site| site_key(site));
        if let Some(site) = failure {
            return Err(self.error(site, "non-generic bound is not satisfied at declaration"));
        }
        Ok(())
    }

    pub(in crate::names::types) fn validate_default_capabilities(&self) -> Result<()> {
        let types = &self.typed.types;
        for param in &self.generics.parameters {
            if param.default.is_none() {
                continue;
            }
            let Some(Argument::Type(default)) = self.generics.defaults.get(&param.def) else {
                continue;
            };
            let default = default.resolved_type()?;
            if types.has_parameters(default) {
                continue;
            }
            if self.typed.traits.schemas.contains_key(&param.owner)
                && (!types.well_formed(default) || param.sized && !types.sized(default))
            {
                return Err(self.error(
                    param.site,
                    "parameter default must be well-formed and satisfy sizedness",
                ));
            }
            // Direct bounds on the written parameter contain no lifetime.
            let available = (u8::from(types.sized(default)) * SIZED)
                | (u8::from(types.is_copy(default)) * COPY)
                | (u8::from(types.is_clone(default)) * CLONE);
            let missing = param.required & (SIZED | COPY | CLONE) & !available;
            if missing != 0 {
                return Err(self.error(
                    param.site,
                    "non-generic bound is not satisfied by a parameter default",
                ));
            }
        }
        Ok(())
    }

    pub(super) fn generic_default(
        &mut self,
        owner: DefId,
        param: ParameterDecl,
    ) -> Result<Argument> {
        if let Some(&value) = self.generics.defaults.get(&param.def) {
            return Ok(value);
        }
        if self.generics.active_defaults.contains(&param.def) {
            return Err(self.error(param.site, "recursive generic default"));
        }
        if self.generics.active_defaults.len() >= 128 {
            return Err(self.error(param.site, "generic default work budget exhausted"));
        }
        self.generics.active_defaults.push(param.def);
        if self.typed.traits.schemas.contains_key(&owner) {
            self.require_trait_identity(owner)?;
        }
        let site = param.default.ok_or(Missing("default type"))?;
        let value = match param.kind {
            GenericKind::Type => self
                .lower_nominal_annotation(
                    &mut Terms::default(),
                    &mut Vec::new(),
                    owner,
                    site,
                    true,
                )?
                .into(),
            GenericKind::Const => {
                let ty = self.const_parameter_type(param.def)?;
                Argument::Const(self.const_argument(site, ty, false)?)
            }
            GenericKind::Lifetime => unreachable!(),
        };
        if self.header_readiness.is_some()
            && let Argument::Type(ty) = value
            && let Shape::Projection(member, subject, ..) =
                self.typed.types.get(ty.resolved_type()?)
            && let Some(schema) = self.typed.traits.schemas.get(&owner)
            && matches!(self.typed.types.get(subject), Shape::Parameter(def, _) if def == schema.self_def)
        {
            let position =
                self.generics.indices[&param.def] as usize - self.generics.range(owner).start;
            self.complete_supertrait_default(owner, position, member)?;
        }
        self.generics.active_defaults.pop();
        self.generics.defaults.insert(param.def, value);
        Ok(value)
    }
}

impl From<TypeId> for Argument {
    fn from(ty: TypeId) -> Self {
        Self::Type(ty.into())
    }
}

impl Annotation<'_, '_> {
    pub(super) fn generic_const_argument(
        &mut self,
        site: Site,
        parameter: DefId,
    ) -> Result<Argument> {
        let value = if self.local && matches!(self.checker.syntax(site), Syntax::InferType) {
            ConstArgument::Infer(self.terms.const_variable())
        } else {
            let ty = self.checker.const_parameter_type(parameter)?;
            let value =
                self.checker
                    .const_argument(site, ty, self.elision.reject_const_captures)?;
            if self.checker.listing.types
                && self.checker.graph.requests_feature("repr_simd")
                && matches!(self.checker.syntax(site), Syntax::Literal(_))
                && let ConstArgument::Scalar { bits, .. } = value
                && self.checker.typed.facts[site.file.index()][site.node.index()].is_none()
            {
                self.checker.record(site, ty, None);
                self.checker.typed.push_primitive_scalar(site, ty, bits)?;
            }
            value
        };
        Ok(Argument::Const(value))
    }

    pub(super) fn apply_generic_type(
        &mut self,
        site: Site,
        def: DefId,
        ty: TypeId,
        depth: usize,
        defer_nominal: bool,
    ) -> Result<Term> {
        let range = self.checker.generics.range(def);
        let (explicit_lifetimes, explicit) = split_arguments(self.checker, site)?;
        if explicit.len() > range.len() {
            return Err(self.checker.error(site, "too many generic arguments"));
        }
        let mut arguments = Vec::with_capacity(range.len());
        let mut object_lifetimes = None;
        for (slot, arg) in range.clone().zip(explicit.iter().copied()) {
            let param = self.checker.generics.parameters[slot];
            arguments.push(match param.kind {
                GenericKind::Type => {
                    if self.uses_container_object_default(arg, param.def)
                        && object_lifetimes.is_none()
                    {
                        object_lifetimes = Some(self.nominal_lifetime_arguments(
                            site,
                            def,
                            ty,
                            &explicit_lifetimes,
                            false,
                        )?);
                    }
                    Argument::Type(self.lower_type_argument(
                        arg,
                        depth + 1,
                        param.def,
                        object_lifetimes.as_deref().unwrap_or_default(),
                    )?)
                }
                GenericKind::Const => self.generic_const_argument(arg, param.def)?,
                GenericKind::Lifetime => unreachable!(),
            });
        }
        let callable_alias = self.retains_closed_callable_alias(
            def,
            ty,
            &explicit_lifetimes,
            &arguments,
            range.len(),
        );
        let lifetimes = if let Some(lifetimes) = object_lifetimes {
            lifetimes
        } else {
            self.nominal_lifetime_arguments(site, def, ty, &explicit_lifetimes, callable_alias)?
        };
        for slot in range.skip(arguments.len()) {
            let param = self.checker.generics.parameters[slot];
            let Some(value) =
                self.applied_generic_default(site, def, param, &lifetimes, &arguments)?
            else {
                return Err(self
                    .checker
                    .error(site, "missing required generic argument"));
            };
            arguments.push(value);
        }
        if self.checker.graph.def(def).kind != Kind::Alias
            && let Shape::Aggregate(_, index, _, _) = self.checker.typed.types.get(ty)
        {
            let crate_data = &mut self.checker.typed;
            let defer_nominal = defer_nominal
                && explicit
                    .iter()
                    .all(|&child| crate_data.normalized_node(child).is_none());
            let types = &mut crate_data.types;
            let regions = types.region_lists.intern(&lifetimes);
            let result = if defer_nominal {
                self.terms.defer_nominal(def, index, regions, &arguments)
            } else {
                self.terms.nominal(types, def, index, regions, &arguments)
            };
            if self.retains_written_projections() {
                self.retain_original_nominal(site, result, &explicit);
            }
            return Ok(result);
        }
        if callable_alias {
            return self.apply_closed_callable_alias(site, def, ty, &lifetimes, &arguments);
        }
        let result = self.apply_alias(site, def, ty, &lifetimes, &arguments)?;
        self.check_deferred_object_alias(site, def, result.concrete().unwrap_or(ty))?;
        // An alias can hide a projection of Self inside another projection.
        // Substitute its original arguments without selecting any members.
        if self.projection_parent.is_some()
            && self.signature_source.is_some()
            && let Some(result) = result.concrete()
        {
            let mut changed = false;
            for (&child, argument) in explicit.iter().zip(&mut arguments) {
                if let Argument::Type(current) = *argument
                    && let Some(original) = self.checker.typed.source_type(child, current)
                {
                    *argument = original.into();
                    changed = true;
                }
            }
            if changed
                && let Some(original) = self
                    .substitute_generic_type(site, def, ty, &lifetimes, &arguments)?
                    .concrete()
            {
                self.checker
                    .typed
                    .retain_normalized_node(site, original, result);
            }
        }
        Ok(result)
    }

    fn apply_alias(
        &mut self,
        site: Site,
        def: DefId,
        ty: TypeId,
        lifetimes: &[Region],
        arguments: &[Argument],
    ) -> Result<Term> {
        if self.checker.generics.projection_aliases.contains(&def) {
            return self.apply_projected_type(
                site,
                def,
                ty,
                (lifetimes, arguments),
                super::traits::projections::ProjectionSubstitution::Alias,
                None,
            );
        }
        // An unresolved term belongs to the current inference unit. Only
        // canonical argument lists can be shared across uses.
        let key = self.application_key(def, ty, lifetimes, arguments);
        if let Some(result) = key.and_then(|key| self.checker.generics.applications.get(&key)) {
            return Ok((*result).into());
        }
        let result = self.substitute_generic_type(site, def, ty, lifetimes, arguments)?;
        if let Some((key, result)) = key.zip(result.concrete()) {
            self.checker.generics.applications.insert(key, result);
        }
        Ok(result)
    }

    fn uses_container_object_default(&self, site: Site, parameter: DefId) -> bool {
        self.checker
            .generics
            .object_defaults
            .as_ref()
            .is_some_and(|defaults| defaults.contains_key(&parameter))
            && self.object_lifetime_omitted(site)
    }

    pub(super) fn lower_type_argument(
        &mut self,
        site: Site,
        depth: usize,
        parameter: DefId,
        lifetimes: &[Region],
    ) -> Result<Term> {
        let default = if self.uses_container_object_default(site, parameter) {
            match self
                .checker
                .generics
                .object_defaults
                .as_ref()
                .ok_or(Missing("object defaults"))?[&parameter]
            {
                ObjectDefault::Static => Some(Region::Static),
                ObjectDefault::Parameter(index) => lifetimes.get(index as usize).copied(),
                ObjectDefault::Ambiguous => {
                    return Err(self.checker.error(
                        site,
                        "ambiguous container object lifetime requires an explicit bound",
                    ));
                }
            }
        } else {
            None
        };
        self.lower_type_with_object_default(site, depth, false, default)
    }

    fn object_lifetime_omitted(&self, mut site: Site) -> bool {
        loop {
            match self.checker.syntax(site) {
                Syntax::TraitType(false, bounds) => return !self.checker.children(site, bounds).any(|bound| {
                    matches!(self.checker.syntax(bound), Syntax::Bound(_, _, path, _) if is_lifetime(self.checker, bound.child(path)))
                }),
                Syntax::Group(inner) | Syntax::Attributed(_, _, inner) | Syntax::Expansion(_, Some(inner)) => site = site.child(inner),
                _ => return false,
            }
        }
    }

    pub(super) fn substitute_callable_alias(
        &mut self,
        site: Site,
        def: DefId,
        ty: TypeId,
        lifetimes: &[Region],
        arguments: &[Argument],
        scratch: &mut substitute::Scratch,
    ) -> Result<TypeId> {
        let key = self.application_key(def, ty, lifetimes, arguments);
        if let Some(&original) = key.and_then(|key| self.checker.generics.applications.get(&key)) {
            return Ok(original);
        }
        let generics = &self.checker.generics;
        let original = substitute::Substitute::new(
            &mut self.checker.typed.types,
            self.terms,
            self.checker.graph,
            site,
            |parameter| generics.argument(def, arguments, parameter),
        )
        .with_region_arguments(lifetimes)
        .apply_reusing(ty, scratch)?
        .resolved_type()?;
        // The written application is structural. The local phase still
        // checks all of its projection parents for each use.
        if let Some(key) = key {
            self.checker.generics.applications.insert(key, original);
        }
        Ok(original)
    }

    fn application_key(
        &mut self,
        owner: DefId,
        ty: TypeId,
        lifetimes: &[Region],
        arguments: &[Argument],
    ) -> Option<Application> {
        let types = &mut self.checker.typed.types;
        let generics = &mut self.checker.generics;
        let small = match types.get(ty) {
            Shape::Parameter(..) => true,
            Shape::DependentArray(element, _) => {
                !types.has_parameters(element) && !types.has_regions(element)
            }
            _ => false,
        };
        if small
            || !(types.has_parameters(ty) || types.has_regions(ty))
            || generics.applications.len() >= 100_000
            || arguments.iter().any(|arg| match arg {
                Argument::Type(term) => term.concrete().is_none(),
                Argument::Const(ConstArgument::Infer(_)) => true,
                Argument::Const(_) => false,
            })
        {
            return None;
        }
        Some(Application {
            owner,
            lifetimes: types.region_lists.intern(lifetimes),
            arguments: generics.arguments.intern(arguments),
        })
    }

    pub(in crate::names::types) fn substitute_generic_type(
        &mut self,
        site: Site,
        def: DefId,
        ty: TypeId,
        lifetimes: &[Region],
        arguments: &[Argument],
    ) -> Result<Term> {
        let ty = self.substitute_nominal_lifetimes(def, ty, lifetimes);
        let argument = |parameter| self.checker.generics.argument(def, arguments, parameter);
        match self.checker.typed.types.get(ty) {
            Shape::Parameter(parameter, _) => {
                if let Some(Argument::Type(term)) = argument(parameter) {
                    return Ok(term);
                }
                return Ok(ty.into());
            }
            Shape::DependentArray(element, parameter)
                if !self.checker.typed.types.has_parameters(element) =>
            {
                let shape = substitute_length(element.into(), parameter, argument(parameter))?;
                return Ok(self.structure(shape, &[]));
            }
            _ => {}
        }
        let generics = &self.checker.generics;
        let mut walk = substitute::Substitute::new(
            &mut self.checker.typed.types,
            self.terms,
            self.checker.graph,
            site,
            |parameter| generics.argument(def, arguments, parameter),
        );
        walk.apply(ty)
    }

    pub(in crate::names::types) fn applied_generic_default(
        &mut self,
        site: Site,
        def: DefId,
        parameter: ParameterDecl,
        lifetimes: &[Region],
        arguments: &[Argument],
    ) -> Result<Option<Argument>> {
        if parameter.default.is_none()
            && !self.checker.generics.defaults.contains_key(&parameter.def)
        {
            return Ok(None);
        }
        let value = self.checker.generic_default(def, parameter)?;
        self.inherit_type_lifetimes(parameter.default);
        Ok(Some(match value {
            Argument::Type(term) => {
                let ty = term.resolved_type()?;
                // As with an alias body, instantiate projection parents in the
                // caller's environment, retaining any inputs still under inference.
                let applied = if self.checker.typed.types.contains_projection(ty) {
                    self.apply_projected_type(
                        site,
                        def,
                        ty,
                        (lifetimes, arguments),
                        super::traits::projections::ProjectionSubstitution::Alias,
                        None,
                    )?
                } else {
                    self.substitute_generic_type(site, def, ty, lifetimes, arguments)?
                };
                Argument::Type(applied)
            }
            Argument::Const(ConstArgument::Parameter(parameter)) => self
                .checker
                .generics
                .argument(def, arguments, parameter)
                .unwrap_or(value),
            Argument::Const(_) => value,
        }))
    }

    pub(super) fn array_type(
        &mut self,
        source: Site,
        site: Site,
        element: Term,
    ) -> Result<Shape<Term>> {
        if self.local && matches!(self.checker.syntax(site), Syntax::InferType) {
            let length = ConstArgument::inference_parameter(self.terms.const_variable());
            return Ok(Shape::DependentArray(element, length));
        }
        let usize_ty = Primitive::Integer(IntType::Usize).ty();
        if !self.checker.flow.regions
            || self.checker.listing.types && matches!(self.checker.syntax(site), Syntax::Literal(_))
        {
            let length = self.checker.array_length(site)?;
            return Ok(Shape::Array(element, length_words(length)));
        }
        let length = self.checker.const_argument_for_length(
            site,
            source,
            usize_ty,
            self.elision.reject_const_captures,
        )?;
        Ok(match length {
            ConstArgument::Parameter(def) => Shape::DependentArray(element, def),
            ConstArgument::Scalar { bits, .. } => Shape::Array(
                element,
                length_words(u64::try_from(u128::from_ne_bytes(bits))?),
            ),
            ConstArgument::Infer(_)
            | ConstArgument::Aggregate { .. }
            | ConstArgument::Variant { .. } => unreachable!(),
        })
    }
}

pub(in crate::names::types) fn substitute_length<T>(
    element: T,
    parameter: DefId,
    value: Option<Argument>,
) -> FactResult<Shape<T>> {
    Ok(match value {
        Some(Argument::Const(value @ ConstArgument::Scalar { .. })) => Shape::Array(
            element,
            value.array().ok_or(Missing("constant array length"))?,
        ),
        Some(Argument::Const(ConstArgument::Parameter(replacement))) => {
            Shape::DependentArray(element, replacement)
        }
        Some(Argument::Const(ConstArgument::Infer(index))) => {
            Shape::DependentArray(element, ConstArgument::inference_parameter(index))
        }
        _ => Shape::DependentArray(element, parameter),
    })
}

pub(in crate::names::types) fn split_arguments(
    checker: &Checker<'_>,
    site: Site,
) -> Result<(Vec<Site>, Vec<Site>)> {
    split_path_arguments(checker, site, false)
}

pub(in crate::names::types) fn split_path_arguments(
    checker: &Checker<'_>,
    site: Site,
    variant: bool,
) -> Result<(Vec<Site>, Vec<Site>)> {
    let args = path_arguments(checker, site, variant)?.unwrap_or_default();
    split_lifetime_arguments(checker, args)
}

/// `Alias::<A>::member` takes the alias's arguments from the alias segment
/// alone. The member segment's arguments belong to the member.
pub(in crate::names::types) fn split_qualifier_arguments(
    checker: &Checker<'_>,
    site: Site,
) -> Result<(Vec<Site>, Vec<Site>)> {
    let args = qualifier_arguments(checker, site)?;
    split_lifetime_arguments(checker, args)
}

fn qualifier_arguments(checker: &Checker<'_>, site: Site) -> Result<Vec<Site>> {
    let Syntax::Path(_, segments) = checker.syntax(site) else {
        return Ok(Vec::new());
    };
    let mut segments = checker.children(site, segments).rev().skip(1);
    let selected = segments
        .next()
        .and_then(|segment| segment_arguments(checker, segment));
    reject_unselected_arguments(checker, site, segments)?;
    Ok(selected.map(Iterator::collect).unwrap_or_default())
}

pub(super) fn segment_arguments<'a>(
    checker: &'a Checker<'_>,
    segment: Site,
) -> Option<impl ExactSizeIterator<Item = Site> + 'a> {
    if let Syntax::Applied(_, arguments, _, _) = checker.syntax(segment) {
        Some(checker.children(segment, arguments))
    } else {
        None
    }
}

pub(super) fn reject_unselected_arguments(
    checker: &Checker<'_>,
    site: Site,
    segments: impl Iterator<Item = Site>,
) -> Result<()> {
    for segment in segments {
        if segment_arguments(checker, segment).is_some_and(|args| args.len() != 0) {
            return Err(checker.error(
                site,
                "lifetime arguments require the selected type or enum path segment",
            ));
        }
    }
    Ok(())
}

fn split_lifetime_arguments(
    checker: &Checker<'_>,
    args: Vec<Site>,
) -> Result<(Vec<Site>, Vec<Site>)> {
    let lifetime_count = args
        .iter()
        .take_while(|&&arg| is_lifetime(checker, arg))
        .count();
    let mut lifetimes = args;
    let remaining = lifetimes.split_off(lifetime_count);
    if let Some(&arg) = remaining.iter().find(|&&arg| is_lifetime(checker, arg)) {
        return Err(checker.error(
            arg,
            "lifetime arguments must precede type and const arguments",
        ));
    }
    Ok((lifetimes, remaining))
}

impl Checker<'_> {
    pub(super) fn validate_alias_predicates(&mut self) -> Result<()> {
        let mut aliases = std::mem::take(&mut self.generics.aliases_with_bounds);
        aliases.sort_unstable();
        let source_sysroot = self.graph.has_source_sysroot();
        let retain_for_lint = self.attributes.as_ref().is_some_and(|attributes| {
            attributes.lint_active(
                self.graph,
                super::super::attributes::LintKind::PrivateBounds,
            )
        });
        for &def in &aliases {
            let source = self.graph.def(def).source_site()?;
            let Syntax::Item(id, _) = self.syntax(source) else {
                unreachable!()
            };
            let item = &self.graph.modules.file(source.file).arena.items.records[id.0 as usize];
            let predicates = self.nominal_predicates(def, source, item)?;
            if (self.inspect_traits || source_sysroot || retain_for_lint) && !predicates.is_empty()
            {
                // Alias bounds can name a projection while elaborating its
                // template. They are not additional obligations at alias uses.
                self.typed
                    .associated
                    .alias_predicates
                    .get_or_insert_with(Box::default)
                    .insert(def, predicates);
            }
        }
        if source_sysroot {
            self.generics.aliases_with_bounds = aliases;
        }
        Ok(())
    }

    pub(in crate::names::types) fn complete_alias(
        &mut self,
        alias: DefId,
        terms: &mut Terms,
        facts: &mut Vec<(Site, Term)>,
    ) -> Result<()> {
        if self.typed.definitions[alias.index()].is_some() {
            return Ok(());
        }
        let mut stack = vec![(alias, None)];
        let mut deps = Vec::new();
        let mut syntax = Vec::new();
        while let Some((alias, value)) = stack.pop() {
            if self.typed.definitions[alias.index()].is_some() {
                continue;
            }
            let site = self.graph.def(alias).source_site()?;
            if let Some(value) = value {
                self.complete_parameter_declarations(alias)?;
                let binder = self
                    .typed
                    .traits
                    .results
                    .as_ref()
                    .and_then(|results| results.impl_owner(self.graph.def(alias).scope))
                    .unwrap_or(alias);
                let family = self.family(alias).is_some();
                let ty = if family {
                    self.lower_family_definition(terms, facts, binder, alias, value)?
                } else {
                    self.nominal_annotation(terms, facts, binder, value)?
                };
                if self.has_erased_binder(value) {
                    self.record_erased_binder(site);
                }
                if self.generics.has_lifetime_type(value) {
                    self.generics.record_lifetime_type(site);
                }
                if !family {
                    self.validate_alias_parameters(alias, ty)?;
                }
                self.typed.definitions[alias.index()] = Some(ty);
                if let Some((original, result)) = self.typed.normalized_node(value) {
                    self.typed
                        .normalized_definitions
                        .get_or_insert_with(Box::default)
                        .insert(alias, (original, result));
                }
                self.record(site, ty, None);
                self.generics.active_aliases.remove(&alias);
                continue;
            }
            if !self.generics.active_aliases.insert(alias) {
                return Err(self.error(site, "recursive type alias"));
            }
            let Syntax::Item(item, _) = self.syntax(site) else {
                unreachable!()
            };
            let item = &self.graph.modules.file(site.file).arena.items.records[item.0 as usize];
            let ItemKind::TypeAlias(_, Some(value)) = item.kind else {
                return Err(self.error(site, "type alias requires a definition"));
            };
            if !self.flow.regions && self.children(site, item.generics).len() != 0 {
                return Err(self.error(
                    site,
                    "generic type aliases are outside the type inspection profile",
                ));
            }
            if self.flow.regions
                && self.family(alias).is_none()
                && (self.parameterized(alias) || self.children(site, item.where_clause).len() != 0)
            {
                self.generics.aliases_with_bounds.push(alias);
            }
            let value = site.child(value);
            stack.push((alias, Some(value)));
            deps.clear();
            self.alias_dependencies(value, &mut syntax, &mut deps);
            stack.extend(deps.iter().rev().map(|&def| (def, None)));
        }
        Ok(())
    }
}

impl Annotation<'_, '_> {
    pub(super) fn check_capability_bound(
        &mut self,
        bound: Site,
        name: Site,
        subject: Predicate,
    ) -> Result<()> {
        let Predicate::Type(ty, _) = subject else {
            return Err(self.checker.error(bound, "unsupported outlives bound"));
        };
        let Some(capability) = self.checker.capability(name) else {
            return Err(self.checker.error(bound, "unsupported outlives bound"));
        };
        if path_arguments(self.checker, name, false)?.is_some_and(|args| !args.is_empty()) {
            return Err(self
                .checker
                .error(name, "builtin traits do not accept generic arguments"));
        }
        let types = &self.checker.typed.types;
        if !types.well_formed(ty) {
            return Err(self
                .checker
                .error(bound, "bound subject must be well-formed"));
        }
        let satisfied = match capability {
            SIZED => types.sized(ty),
            COPY => types.is_copy(ty),
            CLONE => types.is_clone(ty),
            _ => unreachable!(),
        };
        if !satisfied
            && !types.has_parameters(ty)
            && !types.has_regions(ty)
            && !matches!(types.get(ty), Shape::Aggregate(..))
        {
            return Err(self
                .checker
                .error(bound, "non-generic bound is not satisfied at declaration"));
        }
        let Syntax::Bound(relaxed, ..) = self.checker.syntax(bound) else {
            unreachable!();
        };
        if !relaxed
            && (self.checker.listing.semantics
                || !self.checker.typed.traits.schemas.is_empty()
                || !matches!(types.get(ty), Shape::Parameter(..))
                || !satisfied)
        {
            use regions::Capability;
            let capability = match capability {
                SIZED => Capability::Sized,
                COPY => Capability::Copy,
                CLONE => Capability::Clone,
                _ => unreachable!(),
            };
            self.predicates.push((
                bound,
                Predicate::Capability(ty, capability, regions::CapabilityCause::Argument),
            ));
        }
        Ok(())
    }
}
