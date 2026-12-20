use super::super::generics::{rebase_callable_goal, rewrite_goal_regions};
use super::{
    ASSOCIATED_LIFETIME, Annotation, Application, Argument, Assumptions, CallableParents, Checker,
    DefId, DeferredProjection, EquationOrigin, Evidence, FileId, Goal, GoalOrigin, HashMap,
    HashSet, ItemKind, List, MISSING_IMPLEMENTATION, MISSING_VALIDATED_IMPLEMENTATION, Missing,
    NodeId, NominalApplications, Predicate, ProjectionRequirement, ProofWork, Region, RegionUnit,
    Relation, Result, Selection, Shape, Site, Syntax, Term, Terms, TraitProof, TypeEnvironment,
    TypeId, Types, regions,
};
use crate::names::Kind;
use crate::names::types::FactResult;
use crate::source::output_index;
use std::cell::RefCell;

type BoundEquations = HashMap<DefId, Box<[(TypeId, TypeId)]>>;

pub(super) struct DeclarationProjection {
    owner: DefId,
    source: Site,
    projection: TypeId,
    nesting: u32,
    requirement: ProjectionRequirement<NodeId>,
}

#[cfg(test)]
const _: () = assert!(std::mem::size_of::<DeclarationProjection>() == 28);

#[derive(Default)]
pub(super) struct FoldedSignatures {
    written: HashMap<DefId, TypeId>,
    static_families: Option<Box<HashMap<TypeId, TypeId>>>,
    applied: HashMap<(DefId, List), Box<[Selection]>>,
    inputs: Option<Box<HashMap<DefId, HashMap<TypeId, FoldedInput>>>>,
    conditional: Option<Box<HashMap<DefId, ConditionalResult>>>,
    receiver_scopes: Option<Box<HashMap<DefId, bool>>>,
    result_parents: HashMap<DefId, Box<[(DefId, Application)]>>,
    bound_equations: Option<Box<BoundEquations>>,
    caller_equations: Option<Box<HashMap<DefId, CallerEquations>>>,
    quantified_captures: HashMap<DefId, bool>,
    captured_result_proofs: Option<Box<HashMap<DefId, TypeId>>>,
}

#[derive(Default)]
struct CallerEquations {
    pairs: Box<[(TypeId, TypeId)]>,
    captured_subjects: bool,
    nested_subjects: bool,
}

struct ConditionalResult {
    written: TypeId,
    implementation: DefId,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::names::types) enum FoldedInput {
    Normalize,
    RetainAndNormalize,
    RecursiveEquation,
}

impl ProjectionRequirement<Site> {
    fn in_file(self, file: FileId) -> ProjectionRequirement<NodeId> {
        match self {
            Self::Bound(site) if site.file == file => ProjectionRequirement::Bound(site.node),
            Self::ContainingType(site) if site.file == file => {
                ProjectionRequirement::ContainingType(site.node)
            }
            Self::Callable(depth) => ProjectionRequirement::Callable(depth),
            _ => ProjectionRequirement::Written,
        }
    }
}

impl Annotation<'_, '_> {
    pub(in crate::names::types::declarations) fn retain_closed_alias_projection(
        &mut self,
        source: Site,
        original: TypeId,
        result: TypeId,
    ) -> Result<()> {
        let checker = &mut *self.checker;
        let types = &checker.typed.types;
        if !checker.inspect_traits {
            return Ok(());
        }
        if types.has_regions(original)
            && types.contains_projection(original)
            && let Some(regions) = self.regions.as_deref_mut()
        {
            // The written alias supplies a closed type, but this occurrence
            // needs its own region witness for the selected declaration.
            if matches!(types.get(original), Shape::Projection(..))
                && !checker
                    .projection_goal(original)
                    .1
                    .contains_projection(types)
            {
                if let Some(goal) = checker.closed_alias_parent(source, original)? {
                    checker.retain_alias_parent(source, goal, regions)?;
                }
            } else {
                checker.retain_nested_alias_parents(source, original, regions)?;
            }
            checker
                .typed
                .retain_normalized_node(source, original, result);
        } else if !types.has_regions(result) {
            checker
                .typed
                .retain_normalized_node(source, original, result);
        }
        Ok(())
    }

    pub(in crate::names::types::declarations) fn retain_callable_predicate_subject(
        &mut self,
        site: Site,
        subject: Term,
    ) {
        let typed = &mut self.checker.typed;
        if self.checker.inspect_generics
            && let Some(ty) = subject.concrete()
            && matches!(
                typed.types.get(ty),
                Shape::Function { binders: 1.., .. } | Shape::Tuple(_)
            )
            && typed.normalized_node(site).is_none()
            && super::super::generics::NominalApplications::default()
                .has_callable_projection(&typed.types, ty)
        {
            // Keep the callable's symbolic projection with its binder
            // until the predicate is specialized.
            typed.retain_normalized_node(site, ty, ty);
        }
    }

    pub(in crate::names::types::declarations) fn retain_trait_predicate_subject(
        &mut self,
        site: Site,
        checked: Term,
        start: usize,
    ) -> Option<(DefId, TypeId)> {
        let owner = self.projection_owner?;
        let typed = &mut self.checker.typed;
        if !self.checker.inspect_traits || !typed.traits.schemas.contains_key(&owner) {
            return None;
        }
        let original = typed.source_type(site, checked)?;
        // The checked subject pays the declaration's obligations. Retain
        // the original graph for this occurrence in the trait template.
        for &(source, term) in &self.facts[start..] {
            if let Some(original) = typed.source_type(source, term) {
                typed.retain_normalized_node(source, original, original);
            }
        }
        Some((owner, original))
    }

    pub(in crate::names::types::declarations) fn retain_trait_predicate_template(
        &mut self,
        template: Option<(DefId, TypeId)>,
    ) {
        let Some((owner, original)) = template else {
            return;
        };
        let index = self.predicates.len() - 1;
        let predicate = match self.predicates[index].1 {
            Predicate::Capability(_, capability, cause) => {
                Predicate::Capability(original, capability, cause)
            }
            Predicate::Type(_, region) => Predicate::Type(original, region),
            Predicate::Trait(goal) => Predicate::Trait(Application {
                subject: original,
                ..goal
            }),
            _ => unreachable!(),
        };
        self.checker
            .typed
            .traits
            .normalized_predicates
            .get_or_insert_with(Box::default)
            .insert((owner, index), predicate);
    }

    pub(in crate::names::types::declarations) fn retain_predicate_annotations(
        &mut self,
        start: usize,
    ) {
        let Some(owner) = self.projection_owner else {
            return;
        };
        let kind = self.checker.graph.def(owner).kind;
        if !(self.checker.inspect_traits || matches!(kind, Kind::Struct | Kind::Enum)) {
            return;
        }
        let typed = &mut self.checker.typed;
        if typed.traits.identities.contains_key(&owner) || kind == Kind::Alias {
            return;
        }
        let Some(results) = &mut typed.traits.results else {
            return;
        };
        for &(site, term) in &self.facts[start..] {
            // Witness-bearing roots use the scoped region proof. This
            // queue forms roots whose inputs need no region rebasing.
            if let Some(ty) = term.concrete()
                && typed.types.contains_projection(ty)
                && !typed.types.has_regions(ty)
            {
                results
                    .projections
                    .predicate_annotations
                    .get_or_insert_with(Box::default)
                    .entry(owner)
                    .or_default()
                    .push((site, ty));
            }
        }
    }

    pub(in crate::names::types::declarations::traits) fn normalize_scoped_callable(
        &mut self,
        source: Site,
        original: TypeId,
        member: DefId,
        goal: Application,
        written: bool,
    ) -> Result<TypeId> {
        let Some(owner) = self.projection_owner else {
            return Ok(original);
        };
        let family = self.checker.family(member).is_some();
        if !family
            && written
            && let Some(result) =
                self.normalize_compound_result_equation(source, owner, original)?
        {
            return Ok(result);
        }
        if !family
            && written
            && self.projections.receiver
            && let Some(selected) =
                self.normalize_signature_receiver(source, original, member, goal)?
        {
            return Ok(selected);
        }
        if !family
            && written
            && self.checker.inspect_generics
            && self.signature_source.is_none()
            && self.frames.len() > 1
            && goal.has_concrete_inputs(&self.checker.typed.types)
            && !self
                .checker
                .typed
                .traits
                .results()?
                .members(owner)
                .is_empty()
            && let Some(result) = self.checker.normalize_associated_callable_result(
                source,
                member,
                goal,
                self.frames.iter().map(|binder| binder.next),
            )?
        {
            self.checker
                .typed
                .retain_normalized_node(source, original, result);
            return Ok(result);
        }
        let index_output = self.checker.for_lowir
            && self
                .checker
                .graph
                .index_operator(false)
                .is_some_and(|header| Some(member) == header.output);
        // A concrete receiver can name a member from another impl.
        // This includes a supertrait's member for a struct borrowing
        // through an impl lifetime. Select its storage for the signature
        // while the declaration still proves the lifetime obligations.
        let receiver_member = self.checker.for_lowir
            && !family
            && written
            && match self.checker.typed.types.get(goal.subject) {
                Shape::Reference(..) => true,
                Shape::Aggregate(..) => self.projection_parent.is_some_and(|parent| {
                    self.checker
                        .typed
                        .traits
                        .results
                        .as_ref()
                        .and_then(|results| results.impl_application(parent))
                        .is_some_and(|current| {
                            current.subject == goal.subject && current.definition != goal.definition
                        })
                }),
                _ => false,
            };
        if self.signature_source.is_none()
            || self.projection_parent.is_some() && !index_output && !receiver_member
            || self.checker.header_readiness.is_some()
            || self.checker.parameterized(owner)
            || self
                .checker
                .owner_predicates(owner)
                .iter()
                .any(|&(_, predicate)| {
                    matches!(predicate, Predicate::Trait(_) | Predicate::ProjectionEq(..))
                })
        {
            return Ok(original);
        }
        let types = &self.checker.typed.types;
        if !goal.has_concrete_inputs(types) {
            return Ok(original);
        }
        // The declaration owns the parent proof, including the original
        // lifetime inputs. The signature and its ABI can use the selected
        // shape as soon as the registered impl determines it.
        let captured = if !family && written && self.checker.inspect_traits {
            self.normalize_concrete_capture(source, original, member, goal)?
        } else {
            None
        };
        let body_binders = if family
            && written
            && self.checker.inspect_generics
            && self.frames.len() == 1
            && self.checker.borrowed_family_projection(original)
            && let Some(signature) = self.signature_source
            && matches!(self.checker.item(signature).kind, ItemKind::Function { body: Some(_), result, .. }
                if self.signature_component == Some(source)
                    || result.is_some_and(|result| signature.child(result) == source))
        {
            self.frames[0].next
        } else {
            0
        };
        let checker = &mut *self.checker;
        let result = match captured {
            Some(result) => Some(result),
            None => {
                checker.selected_projection_view(source, original, (member, goal), body_binders)?
            }
        };
        let Some(result) = result else {
            return Ok(original);
        };
        // A concrete implementation may forward its member to another
        // projection containing a signature lifetime. Resolve that member
        // before using the selected type as a receiver or ABI input. The
        // declaration still proves the forwarding lifetime obligations.
        let result = if checker.for_lowir
            && written
            && !family
            && matches!(checker.typed.types.get(result), Shape::Projection(..))
        {
            checker.normalize_projected_storage(source, result)?
        } else {
            result
        };
        if written && checker.inspect_traits {
            checker
                .typed
                .retain_normalized_node(source, original, result);
        }
        Ok(result)
    }

    pub(super) fn normalize_assumed_projection(
        &mut self,
        source: Site,
        original: TypeId,
        nesting: u32,
        written: bool,
    ) -> Result<TypeId> {
        let mut roots = [original];
        if let Some(assumptions) = self.projection_assumptions {
            assumptions.normalize_equations(self.checker, source, &mut roots, nesting)?;
        }
        if written && self.checker.inspect_traits && original != roots[0] {
            self.checker
                .typed
                .retain_normalized_node(source, original, roots[0]);
        }
        Ok(roots[0])
    }

    pub(super) fn queue_result_contract(
        &mut self,
        site: Site,
        member: DefId,
        goal: Application,
    ) -> FactResult<()> {
        let Some(work) = &mut self.local_projections else {
            return Ok(());
        };
        let results = self.checker.typed.traits.results()?;
        if !results.written_contract(member).is_empty()
            || !results.where_contract(member).is_empty()
        {
            work.assumed_contracts.push((site, member, goal));
        }
        Ok(())
    }

    pub(super) fn assumed_projection(
        &mut self,
        goal: Application,
        nesting: u32,
    ) -> Option<Application> {
        let assumptions = self.projection_assumptions?;
        rebase_callable_goal(
            &mut self.checker.typed.types,
            &mut self.substitutions,
            goal,
            nesting,
        )
        .filter(|&goal| assumptions.contains(goal))
    }

    pub(super) fn retain_scoped_projection(
        &mut self,
        source: Site,
        member: DefId,
        goal: Application,
        nesting: u32,
        written: bool,
    ) -> FactResult<TypeId> {
        let typed = &mut self.checker.typed;
        let ty = typed.types.intern(goal.projection(member));
        self.retain_projection_application(source, ty, nesting, written)?;
        Ok(ty)
    }

    pub(in crate::names::types::declarations::traits) fn retain_projection_application(
        &mut self,
        source: Site,
        ty: TypeId,
        nesting: u32,
        written: bool,
    ) -> FactResult<()> {
        let (member, goal) = self.checker.projection_goal(ty);
        let family = self.checker.family(member).is_some();
        let requirement = if family
            && (self.checker.for_lowir || self.checker.inspect_generics)
            && self.signature_source.is_some()
            && matches!(self.projection_requirement, ProjectionRequirement::Written)
            && let Some(frame) = self.callable_frame
        {
            ProjectionRequirement::Callable(
                output_index(self.frames.len())?
                    .checked_sub(frame.get() - 1)
                    .ok_or(Missing("projection frame"))?,
            )
        } else {
            self.projection_requirement
        };
        if let Some(alias) = self.projection_alias {
            // The alias is a template. Its application must establish its
            // projection parents in the consumer's environment.
            self.checker.generics.projection_aliases.insert(alias);
            if !family {
                self.retain_captured_alias_receiver(member, goal, nesting)?;
            }
        } else if let Some(owner) = self.projection_owner
            // The default is a template until its caller omits this argument.
            // Closed nominal and trait defaults still need a declaration proof.
            && (!self.projections.generic_default || self.checker.closed_trait(goal))
        {
            let typed = &mut self.checker.typed;
            let projections = &mut typed.traits.results_mut()?.projections;
            projections.declarations.push(DeclarationProjection {
                owner,
                source,
                projection: ty,
                nesting,
                requirement: requirement.in_file(source.file),
            });
        }
        if written && self.checker.inspect_traits {
            self.checker.typed.retain_normalized_node(source, ty, ty);
        }
        Ok(())
    }
}

impl Checker<'_> {
    pub(in crate::names::types::declarations::traits) fn record_static_family_signature(
        &mut self,
        written: TypeId,
        restricted: TypeId,
    ) -> FactResult<()> {
        self.typed
            .traits
            .results_mut()?
            .projections
            .folded_signatures
            .get_or_insert_with(Box::default)
            .static_families
            .get_or_insert_with(Box::default)
            .insert(written, restricted);
        Ok(())
    }

    pub(in crate::names::types::declarations::traits) fn static_family_signature(
        &self,
        written: TypeId,
    ) -> Option<TypeId> {
        self.typed
            .traits
            .results
            .as_ref()?
            .projections
            .folded_signatures
            .as_ref()?
            .static_families
            .as_ref()?
            .get(&written)
            .copied()
    }

    pub(in crate::names::types::declarations) fn retain_family_body_result(
        &mut self,
        normalized: Shape<TypeId>,
        original: Option<Shape<TypeId>>,
    ) -> FactResult<()> {
        let Some(Shape::Function {
            binders,
            result: written,
            ..
        }) = original
        else {
            return Ok(());
        };
        let Shape::Function { result, .. } = normalized else {
            return Ok(());
        };
        if binders == 0 || !self.borrowed_family_projection(written) {
            return Ok(());
        }
        if let Some(parent) = self.reference_forwarded_family(written, result) {
            self.retain_forwarded_family_parent(parent, binders)?;
        }
        // Retain the body's initial output view before forming either of
        // the public callable shapes. The view uses the body's slot numbers.
        self.retain_scoped_family_body_type(result, binders)?;
        Ok(())
    }

    pub(in crate::names::types) fn borrowed_family_projection(&self, ty: TypeId) -> bool {
        let types = &self.typed.types;
        matches!(types.get(ty), Shape::Projection(member, _, _, arguments)
            if self.family(member).is_some()
                && types.region_lists.get(types.arguments.family_arguments(arguments).0).iter()
                    .any(|&region| matches!(region, Region::Bound { depth: 0, .. })))
    }

    pub(in crate::names::types) fn reference_forwarded_family(
        &self,
        written: TypeId,
        selected: TypeId,
    ) -> Option<TypeId> {
        let types = &self.typed.types;
        let Shape::Projection(member, subject, regions, arguments) = types.get(written) else {
            return None;
        };
        let Shape::Reference(_, Region::Bound { depth: 0, .. }, referent) = types.get(subject)
        else {
            return None;
        };
        (types.get(selected) == Shape::Projection(member, referent, regions, arguments)
            && self.borrowed_family_projection(written))
        .then_some(subject)
    }

    pub(in crate::names::types) fn borrowed_family_method(
        &self,
        method: DefId,
    ) -> Option<(DefId, u32)> {
        let (result, binders) = self.borrowed_family_result(method)?;
        let Shape::Projection(member, ..) = self.typed.types.get(result) else {
            unreachable!()
        };
        Some((member, binders))
    }

    pub(in crate::names::types) fn borrowed_family_result(
        &self,
        method: DefId,
    ) -> Option<(TypeId, u32)> {
        if !self.typed.traits.method_traits.contains_key(&method) {
            return None;
        }
        let types = &self.typed.types;
        let Shape::Item(_, signature, ..) = types.get(self.typed.definitions[method.index()]?)
        else {
            return None;
        };
        let Shape::Function {
            binders, result, ..
        } = types.get(signature)
        else {
            return None;
        };
        (binders != 0 && self.borrowed_family_projection(result)).then_some((result, binders))
    }

    pub(in crate::names::types::declarations::traits) fn record_quantified_signature_captures(
        &mut self,
        owner: DefId,
        empty_capture: bool,
    ) -> FactResult<()> {
        self.typed
            .traits
            .results_mut()?
            .projections
            .folded_signatures
            .get_or_insert_with(Box::default)
            .quantified_captures
            .entry(owner)
            .and_modify(|empty| *empty |= empty_capture)
            .or_insert(empty_capture);
        Ok(())
    }

    pub(in crate::names::types) fn quantified_signature_captures(
        &self,
        owner: DefId,
    ) -> Option<bool> {
        let signatures = self
            .typed
            .traits
            .results
            .as_ref()?
            .projections
            .folded_signatures
            .as_ref()?;
        // True means one of the captured equations has an empty binder.
        signatures.quantified_captures.get(&owner).copied()
    }

    pub(in crate::names::types) fn has_captured_signature_equations(&self) -> bool {
        self.typed
            .traits
            .results
            .as_ref()
            .and_then(|results| results.projections.folded_signatures.as_ref())
            .is_some_and(|signatures| signatures.quantified_captures.values().any(|&empty| !empty))
    }

    pub(in crate::names::types::declarations::traits) fn record_captured_result_proof(
        &mut self,
        owner: DefId,
        projection: TypeId,
    ) -> FactResult<()> {
        self.typed
            .traits
            .results_mut()?
            .projections
            .folded_signatures
            .get_or_insert_with(Box::default)
            .captured_result_proofs
            .get_or_insert_with(Box::default)
            .insert(owner, projection);
        Ok(())
    }

    pub(in crate::names::types) fn captured_result_proof(&self, owner: DefId) -> Option<TypeId> {
        let signatures = self
            .typed
            .traits
            .results
            .as_ref()?
            .projections
            .folded_signatures
            .as_ref()?;
        signatures
            .captured_result_proofs
            .as_ref()?
            .get(&owner)
            .copied()
    }

    pub(in crate::names::types::declarations) fn retain_signature_family_regions(
        &mut self,
        owner: DefId,
        body: Site,
        binders: u32,
    ) -> FactResult<()> {
        if !self.has_associated_families() || !self.has_associated_equations() {
            return Ok(());
        }
        let mut regions = regions::types::Walk::default();
        // The body owns the opened version of every written premise, even
        // when no parameter or return type consumes its associated result.
        let alias = |region: Region, nesting| region.signature_alias(nesting, binders);
        let mut substitute = regions::substitute::Substituter::default();
        let mut retained = false;
        for index in 0..self.owner_predicates(owner).len() {
            if let Predicate::ProjectionEq(left, right) = self.owner_predicates(owner)[index].1
                && self.family_equation_uses_signature_slot((left, right), &mut regions)
            {
                substitute.rewrite(&mut self.typed.types, left, 0, &alias);
                substitute.rewrite(&mut self.typed.types, right, 0, &alias);
                retained = true;
            }
        }
        if retained {
            self.body_regions.signatures.insert(
                body,
                super::super::generics::SignatureRegions::aliases(binders)?,
            );
        }
        Ok(())
    }

    fn family_equation_uses_signature_slot(
        &self,
        (projection, result): (TypeId, TypeId),
        walk: &mut regions::types::Walk,
    ) -> bool {
        let types = &self.typed.types;
        let Shape::Projection(member, _, trait_regions, arguments) = types.get(projection) else {
            return false;
        };
        if self.family(member).is_none() {
            return false;
        }
        let (family_regions, _) = types.arguments.family_arguments(arguments);
        let belongs_to_signature =
            |&region: &Region| matches!(region, Region::Bound { depth: 0, .. });
        types
            .region_lists
            .get(family_regions)
            .iter()
            .chain(types.region_lists.get(trait_regions))
            .any(belongs_to_signature)
            || [projection, result].into_iter().any(|ty| {
                types.has_regions(ty)
                    && walk
                        .summary(&self.typed, ty)
                        .free
                        .iter()
                        .any(belongs_to_signature)
            })
    }

    pub(in crate::names::types::declarations::traits) fn retain_bound_signature_equations(
        &mut self,
        owner: DefId,
        binders: u32,
        mut equations: Vec<(TypeId, TypeId)>,
    ) -> FactResult<()> {
        equations.retain(|&(projection, result)| {
            let (_, goal) = self.projection_goal(projection);
            projection != result
                && self
                    .forwarded_result_parent(goal)
                    .is_some_and(|(_, parent, _)| {
                        self.typed
                            .types
                            .region_lists
                            .get(parent.lifetimes)
                            .iter()
                            .any(|&region| matches!(region, Region::Bound { depth: 0, .. }))
                    })
        });
        if equations.is_empty() {
            return Ok(());
        }
        let mut regions = regions::Proof::default();
        regions.start_default_scope(binders);
        let lifetimes: Vec<_> = (0..binders)
            .map(|_| regions.open_projection_binder())
            .collect();
        let mut substitute = regions::substitute::Substituter::default();
        let mut static_scope = regions::substitute::Substituter::default();
        let opened = regions::substitute::Substitution {
            arguments: &lifetimes,
            captures: &[],
            remove_binder: false,
        };
        for &(projection, result) in &equations {
            let (member, goal) = self.projection_goal(projection);
            let (parent_member, parent) = self.projection_goal(goal.subject);
            let types = &mut self.typed.types;
            let parent_opened = parent.substitute_regions(types, &mut substitute, &opened);
            let subject = types.intern(parent_opened.projection(parent_member));
            // The universal premise also supplies the parent with static inputs.
            let static_parent =
                static_scope.application(types, parent, &|region, nesting| match region {
                    Region::Bound { depth, .. } if depth == nesting => Region::Static,
                    _ => region,
                });
            types.intern(static_parent.projection(parent_member));
            types.intern(Shape::Projection(
                member,
                subject,
                parent_opened.lifetimes,
                parent_opened.arguments,
            ));
            substitute.apply(types, result, 0, &opened);
        }
        let folded = self
            .typed
            .traits
            .results_mut()?
            .projections
            .folded_signatures
            .get_or_insert_with(Box::default);
        folded
            .bound_equations
            .get_or_insert_with(Box::default)
            .insert(owner, equations.into_boxed_slice());
        Ok(())
    }

    pub(in crate::names::types) fn bound_signature_equations(
        &self,
        owner: DefId,
    ) -> &[(TypeId, TypeId)] {
        self.typed
            .traits
            .results
            .as_ref()
            .and_then(|results| {
                results
                    .projections
                    .folded_signatures
                    .as_ref()?
                    .bound_equations
                    .as_ref()?
                    .get(&owner)
            })
            .map_or(&[], Box::as_ref)
    }

    pub(in crate::names::types::declarations::traits) fn retain_caller_signature_equations(
        &mut self,
        owner: DefId,
        binders: u32,
        mut equations: Vec<(TypeId, TypeId)>,
    ) -> FactResult<()> {
        let types = &self.typed.types;
        let mut walk = regions::types::Walk::default();
        equations.retain(|&(projection, result)| {
            let (_, goal) = self.projection_goal(projection);
            projection != result
                && (self.family_equation_uses_signature_slot((projection, result), &mut walk)
                    || matches!(types.get(goal.subject), Shape::Projection(..))
                        && types
                            .region_lists
                            .get(self.projection_goal(goal.subject).1.lifetimes)
                            .iter()
                            .any(|region| matches!(region, Region::Bound { depth: 0, .. })))
        });
        if equations.is_empty() {
            return Ok(());
        }
        // The written premise and its terminal comparison open independently
        // in the declaration before the signature drops the projection.
        let mut proof = regions::Proof::default();
        proof.start_default_scope(0);
        let premises = (0..binders)
            .map(|_| proof.open_projection_binder())
            .collect::<Vec<_>>();
        let comparison = (0..binders)
            .map(|_| proof.open_projection_binder())
            .collect::<Vec<_>>();
        let mut premise_types = regions::substitute::Substituter::default();
        let mut comparison_types = regions::substitute::Substituter::default();
        for &(projection, result) in &equations {
            for (arguments, scope) in [
                (&premises, &mut premise_types),
                (&comparison, &mut comparison_types),
            ] {
                let env = regions::substitute::Substitution {
                    arguments,
                    captures: &[],
                    remove_binder: false,
                };
                scope.apply(&mut self.typed.types, projection, 0, &env);
                scope.apply(&mut self.typed.types, result, 0, &env);
            }
        }
        self.record_caller_signature_equations(owner, equations, false)?;
        Ok(())
    }

    pub(super) fn record_caller_signature_equations(
        &mut self,
        owner: DefId,
        mut pairs: Vec<(TypeId, TypeId)>,
        captured_subjects: bool,
    ) -> FactResult<()> {
        let folded = self
            .typed
            .traits
            .results_mut()?
            .projections
            .folded_signatures
            .get_or_insert_with(Box::default);
        let record = folded
            .caller_equations
            .get_or_insert_with(Box::default)
            .entry(owner)
            .or_default();
        pairs.extend_from_slice(&record.pairs);
        pairs.sort_unstable_by_key(|&(left, right)| (left.index(), right.index()));
        pairs.dedup();
        record.pairs = pairs.into_boxed_slice();
        record.captured_subjects |= captured_subjects;
        record.nested_subjects |= !captured_subjects;
        Ok(())
    }

    fn caller_equations(&self, owner: DefId) -> Option<&CallerEquations> {
        self.typed.traits.results.as_ref().and_then(|results| {
            results
                .projections
                .folded_signatures
                .as_ref()?
                .caller_equations
                .as_ref()?
                .get(&owner)
        })
    }

    pub(in crate::names::types) fn caller_signature_equations(
        &self,
        owner: DefId,
    ) -> &[(TypeId, TypeId)] {
        self.caller_equations(owner)
            .map_or(&[], |record| &record.pairs)
    }

    pub(in crate::names::types) fn has_captured_subject_equations(&self, owner: DefId) -> bool {
        self.inspect_traits
            && self
                .caller_equations(owner)
                .is_some_and(|record| record.captured_subjects)
    }

    pub(in crate::names::types) fn folded_equation_parent(
        &self,
        projection: TypeId,
    ) -> Application {
        let (_, outer) = self.projection_goal(projection);
        self.projection_goal(outer.subject).1
    }

    fn retain_bound_equation_scopes(
        &mut self,
        owner: DefId,
        env: &regions::substitute::Substitution<'_>,
        substitute: &mut regions::substitute::Substituter,
    ) {
        let count = self.bound_signature_equations(owner).len();
        if count == 0 {
            return;
        }
        substitute.reset();
        for index in 0..count {
            let (projection, result) = self.bound_signature_equations(owner)[index];
            let (member, goal) = self.projection_goal(projection);
            let (parent_member, parent) = self.projection_goal(goal.subject);
            let typed = &mut self.typed;
            let parent = Application {
                subject: typed.traits.identities[&parent.definition].subject,
                ..parent
            };
            let parent = parent.substitute_regions(&mut typed.types, substitute, env);
            let subject = typed.types.intern(parent.projection(parent_member));
            let goal = Application {
                definition: goal.definition,
                subject,
                ..parent
            };
            typed.types.intern(goal.projection(member));
            substitute.apply(&mut typed.types, result, 0, env);
            self.retain_formal_result_scope(member, goal);
        }
    }

    pub(in crate::names::types) fn signature_outlives_projection(
        &self,
        ty: TypeId,
    ) -> Option<(DefId, Application)> {
        let types = &self.typed.types;
        let Shape::Projection(member, ..) = types.get(ty) else {
            return None;
        };
        let results = self.typed.traits.results.as_ref()?;
        if results.header_outlives(member).is_empty()
            && !results
                .written_contract(member)
                .iter()
                .any(|&(_, predicate)| matches!(predicate, Predicate::Type(..)))
        {
            return None;
        }
        Some(self.projection_goal(ty))
    }

    pub(in crate::names::types) fn inherited_member_outlives(&self, member: DefId) -> bool {
        let Some(results) = &self.typed.traits.results else {
            return false;
        };
        let Some(formal) = self.typed.definitions[member.index()] else {
            return false;
        };
        results
            .written_contract(member)
            .iter()
            .any(|&(_, predicate)| matches!(predicate, Predicate::Trait(..)))
            && self.typed.traits.elaborated.get(&member).is_some_and(|bounds| {
                bounds.iter().any(|&(_, predicate)| {
                    matches!(predicate, Predicate::Type(ty, Region::Bound { depth: 0, .. }) if ty == formal)
                })
            })
    }

    pub(in crate::names::types) fn retain_member_reference_template(
        &mut self,
        member: DefId,
        application: Application,
        substitute: &mut regions::substitute::Substituter,
    ) -> FactResult<()> {
        let crate_data = &mut self.typed;
        let results = crate_data.traits.results()?;
        // The checked implementation template supplies the reference shape
        // for inspection. The caller's projection keeps its symbolic Self.
        let &[index] = results.projection_impls(application.definition) else {
            return Ok(());
        };
        let implementation = crate_data.traits.implementations[index as usize];
        let Some(result) = results
            .find_definition(implementation.owner, member)
            .and_then(|result| crate_data.definitions[result.index()])
        else {
            return Ok(());
        };
        let types = &mut crate_data.types;
        let Shape::Reference(_, Region::Bound { depth: 0, index }, _) = types.get(result) else {
            return Ok(());
        };
        let slot = Region::Bound { depth: 0, index };
        let parameters = types.region_lists.get(implementation.application.lifetimes);
        let Some(position) = parameters.iter().position(|&region| region == slot) else {
            return Ok(());
        };
        let region = types.region_lists.get(application.lifetimes)[position];
        substitute.reset();
        substitute.rewrite(types, result, 0, &|found, depth| {
            if depth == 0 && found == slot {
                region
            } else {
                found
            }
        });
        Ok(())
    }

    pub(in crate::names::types) fn retain_formal_result_scope(
        &mut self,
        member: DefId,
        goal: Application,
    ) {
        let formal = self.typed.traits.identities[&goal.definition];
        self.typed.types.intern(Shape::Projection(
            member,
            formal.subject,
            goal.lifetimes,
            goal.arguments,
        ));
    }

    pub(in crate::names::types) fn retain_signature_header_result(
        &mut self,
        member: DefId,
        application: Application,
    ) -> FactResult<()> {
        let typed = &mut self.typed;
        let results = typed.traits.results()?;
        if results.header_outlives(member).is_empty() {
            return Ok(());
        }
        typed.types.intern(application.projection(member));
        self.retain_unique_projection_header(member, application.definition)
    }

    pub(in crate::names::types) fn retain_unique_projection_header(
        &mut self,
        member: DefId,
        definition: DefId,
    ) -> FactResult<()> {
        let typed = &mut self.typed;
        let results = typed.traits.results()?;
        // A single registered header supplies the checked template for the
        // contract, independently of the body's symbolic Self.
        if let &[index] = results.projection_impls(definition) {
            let goal = typed.traits.implementations[index as usize].application;
            typed.types.intern(goal.projection(member));
        }
        Ok(())
    }

    pub(in crate::names::types) fn retain_nested_signature_result(
        &mut self,
        (member, goal): (DefId, Application),
        env: &regions::substitute::Substitution<'_>,
        substitute: &mut regions::substitute::Substituter,
        written: impl Fn(&Self, Application) -> bool,
        parents: &mut Vec<(DefId, Application, bool)>,
    ) -> FactResult<Option<Application>> {
        parents.clear();
        parents.push((member, goal, false));
        let mut parent = goal;
        while !written(self, parent) {
            let Some(dependency) = self.forwarded_result_parent(parent) else {
                return Ok(None);
            };
            parents.push(dependency);
            parent = dependency.1;
        }
        if parents.len() == 1 {
            return Ok(None);
        }
        let typed = &mut self.typed;
        let mut header_subject = None;
        for &(member, parent, from_header) in parents.iter().rev() {
            // Preserve the independent formal result types before applying
            // the symbolic caller's nested Self graph.
            let formal = Application {
                subject: typed.traits.identities[&parent.definition].subject,
                ..parent
            };
            let scope = formal.substitute_regions(&mut typed.types, substitute, env);
            if let Some(subject) = header_subject {
                typed.types.intern(Shape::Projection(
                    member,
                    subject,
                    scope.lifetimes,
                    scope.arguments,
                ));
            }
            let projection = typed.types.intern(scope.projection(member));
            header_subject = from_header.then_some(projection);
        }
        let applied = goal.substitute_regions(&mut typed.types, substitute, env);
        typed.types.intern(applied.projection(member));
        let Some(results) = typed.traits.results.as_ref() else {
            return Ok(None);
        };
        if !results.header_outlives(member).is_empty()
            && parents.iter().any(|&(_, _, header)| header)
        {
            for &(member, parent, _) in parents.iter().rev() {
                self.retain_unique_projection_header(member, parent.definition)?;
            }
        }
        Ok(Some(applied))
    }

    fn retain_nested_alias_parents(
        &mut self,
        source: Site,
        original: TypeId,
        regions: &mut RegionUnit,
    ) -> Result<()> {
        if let Some(count) = self.alias_parents(original).map(<[_]>::len) {
            for index in 0..count {
                let goal = self
                    .alias_parents(original)
                    .ok_or(Missing("supertrait aliases"))?[index];
                self.retain_alias_parent(source, goal, regions)?;
            }
            return Ok(());
        }
        let mut projections = NominalApplications::default();
        let mut goals = Vec::new();
        let mut seen = CallableParents::default();
        projections.start([original]);
        while let Some((projection, _)) = projections.next_projection(&self.typed.types) {
            if let Some(goal) = self.closed_alias_parent(source, projection)?
                && seen.insert(goal)
            {
                self.retain_alias_parent(source, goal, regions)?;
                goals.push(goal);
            }
        }
        if self.typed.traits.coherent {
            let memo = self
                .typed
                .traits
                .results_mut()?
                .projections
                .alias_parents
                .get_or_insert_with(Box::default);
            if memo.len() < 4096 {
                memo.insert(original, goals.into_boxed_slice());
            }
        }
        Ok(())
    }

    fn alias_parents(&self, original: TypeId) -> Option<&[Application]> {
        self.typed
            .traits
            .results
            .as_ref()?
            .projections
            .alias_parents
            .as_ref()?
            .get(&original)
            .map(Box::as_ref)
    }

    fn closed_alias_parent(
        &mut self,
        source: Site,
        projection: TypeId,
    ) -> Result<Option<Application>> {
        let (_, goal) = self.projection_goal(projection);
        if !goal.has_regions(&self.typed.types) || !self.closed_trait(goal) {
            return Ok(None);
        }
        let goal = if goal.contains_projection(&self.typed.types) {
            self.normalize_dispatch_parent(source, goal)?
        } else {
            goal
        };
        Ok(Some(goal))
    }

    pub(in crate::names::types::declarations) fn inspect_conditional_signature(
        &mut self,
        owner: DefId,
        source: Site,
        signature: Shape<TypeId>,
        facts: &mut [(Site, Term)],
    ) -> Result<Shape<TypeId>> {
        let Shape::Function {
            result,
            parameters,
            binders,
            unsafe_,
            abi,
            variadic,
        } = signature
        else {
            unreachable!();
        };
        let types = &self.typed.types;
        let Shape::Projection(member, subject, ..) = types.get(result) else {
            return Ok(signature);
        };
        if !self.inspect_traits
            || self.header_readiness.is_some()
            || self.typed.traits.method_traits.contains_key(&owner)
            || self.inherent.methods.contains_key(&owner)
            || !matches!(
                types.get(subject),
                Shape::Tuple(..)
                    | Shape::Aggregate(..)
                    | Shape::Reference(..)
                    | Shape::Array(..)
                    | Shape::Pointer(..)
            )
            || !types.has_parameters(result)
            || !types.has_regions(result)
            || !self.typed.traits.results()?.has_result_contract(member)
            || !self.owner_predicates(owner).iter().any(|&(_, predicate)| {
                matches!(predicate, Predicate::Type(..) | Predicate::Region(..))
            })
        {
            return Ok(signature);
        }

        let checkpoint = types.checkpoint();
        let revision = self.type_publication_revision();
        let goal = self.projection_goal(result).1;
        let mut work = self
            .typed
            .traits
            .results_mut()?
            .projections
            .scratch
            .take()
            .unwrap_or_default();
        let chosen = work.conditional_signature_result(
            self,
            (owner, source),
            (parameters, binders),
            (member, goal, result),
        );
        // Closed projections also use this workspace with an empty environment.
        work.assumptions.clear();
        work.solver.start_body();
        if matches!(chosen, Ok(None)) && self.type_publication_revision() == revision {
            if checkpoint.has_new_shapes(&self.typed.types) {
                work.regions.forget_type_summaries();
            }
            self.typed.types.rewind(checkpoint);
        }
        self.typed.traits.results_mut()?.projections.scratch = Some(work);
        let Some((selected, implementation)) = chosen? else {
            return Ok(signature);
        };
        self.record_conditional_result(owner, result, implementation)?;
        let crate::syntax::items::ItemKind::Function {
            result: Some(output),
            ..
        } = self.item(source).kind
        else {
            unreachable!();
        };
        let output = source.child(output);
        if let Some((site, term)) = facts
            .iter_mut()
            .find(|(site, term)| *site == output && *term == result.into())
        {
            self.typed.retain_normalized_node(*site, result, selected);
            *term = selected.into();
        }
        Ok(Shape::Function {
            result: selected,
            parameters,
            binders,
            unsafe_,
            abi,
            variadic,
        })
    }

    pub(in crate::names::types::declarations::traits) fn retain_folded_inputs(
        &mut self,
        owner: DefId,
        equations: Vec<(TypeId, EquationOrigin)>,
        recursive: Vec<TypeId>,
    ) -> FactResult<()> {
        let types = &self.typed.types;
        let mut retained = HashSet::default();
        let mut roots = [Vec::new(), Vec::new()];
        let mut inputs = HashMap::default();
        for (receiver, origin) in equations {
            let Shape::Projection(_, subject, _, arguments) = types.get(receiver) else {
                continue;
            };
            match origin {
                EquationOrigin::Caller => unreachable!("caller equations use bound scopes"),
                EquationOrigin::InheritedMember => roots[0].push(receiver),
                EquationOrigin::Header | EquationOrigin::Member => {
                    retained.insert(receiver);
                    let roots = &mut roots[usize::from(origin == EquationOrigin::Header)];
                    roots.push(subject);
                    roots.extend(
                        types.arguments.get(arguments).iter().filter_map(
                            |argument| match *argument {
                                Argument::Type(ty) => ty.concrete(),
                                Argument::Const(_) => None,
                            },
                        ),
                    );
                }
            }
        }
        let mut walk = NominalApplications::default();
        for (roots, policy) in roots
            .into_iter()
            .rev()
            .zip([FoldedInput::RetainAndNormalize, FoldedInput::Normalize])
        {
            walk.start(
                roots
                    .into_iter()
                    .filter(|&ty| types.contains_projection(ty)),
            );
            while let Some((ty, _)) = walk.next_projection(types) {
                if !retained.contains(&ty) {
                    inputs.entry(ty).or_insert(policy);
                }
            }
        }
        inputs.extend(
            recursive
                .into_iter()
                .map(|ty| (ty, FoldedInput::RecursiveEquation)),
        );
        if !inputs.is_empty() {
            self.typed
                .traits
                .results_mut()?
                .projections
                .folded_signatures
                .get_or_insert_with(Box::default)
                .inputs
                .get_or_insert_with(Box::default)
                .insert(owner, inputs);
        }
        Ok(())
    }

    pub(in crate::names::types) fn folded_inputs(
        &self,
        owner: DefId,
    ) -> Option<&HashMap<TypeId, FoldedInput>> {
        self.typed
            .traits
            .results
            .as_ref()?
            .projections
            .folded_signatures
            .as_ref()?
            .inputs
            .as_ref()?
            .get(&owner)
    }

    pub(in crate::names::types) fn complete_folded_inputs(
        &mut self,
        site: Site,
        owner: DefId,
        terms: &mut Terms,
        (root, pending): (Term, Vec<DeferredProjection>),
        (mut memo, dispatch, selections): (
            Option<&mut TraitProof>,
            Option<DefId>,
            &mut Vec<Selection>,
        ),
    ) -> Result<Shape<TypeId>> {
        for request in pending {
            let goal = Goal {
                definition: self.typed.types.declaring_trait(request.member),
                assumption_only: false,
                origin: None,
                subject: request.subject,
                lifetimes: request.regions,
                arguments: request.arguments,
            };
            let application = goal
                .resolve(&mut self.typed.types, terms)
                .map_err(|failure| self.error(site, failure.message()))?
                .ok_or(Missing("resolved projection"))?;
            let policy = self
                .folded_inputs(owner)
                .ok_or(Missing("folded inputs"))?
                .get(&request.original)
                .copied();
            let normalize = matches!(
                policy,
                Some(FoldedInput::Normalize | FoldedInput::RetainAndNormalize)
            ) && self.closed_trait(application);
            let original = (!normalize || policy != Some(FoldedInput::Normalize)).then(|| {
                self.typed
                    .types
                    .intern(application.projection(request.member))
            });
            let ty = if policy == Some(FoldedInput::RecursiveEquation) {
                self.retain_applied_recursive_equation(
                    site,
                    request.member,
                    application,
                    memo.as_deref_mut(),
                )?;
                original.ok_or(Missing("original projection"))?
            } else if normalize {
                // Keep the premise that supplied the equation. Its independent
                // inputs use the same completed selection as a closed projection.
                let (selected, result) = self.select_closed_member(
                    site,
                    (request.member, application),
                    MISSING_IMPLEMENTATION,
                    memo.as_deref_mut(),
                )?;
                if dispatch.is_some_and(|definition| definition != application.definition) {
                    selections.push(selected);
                }
                let mut roots = [result];
                self.normalize_closed_result_graph(site, &mut roots, None, MISSING_IMPLEMENTATION)?;
                roots[0]
            } else {
                original.ok_or(Missing("original projection"))?
            };
            terms
                .relate(
                    &self.typed.types,
                    request.result,
                    ty.into(),
                    Relation::Equal,
                    false,
                )
                .map_err(|failure| self.error(site, failure.message()))?;
        }
        let shape = terms
            .shape(&self.typed.types, root)
            .ok_or(Missing("type shape"))?;
        let Shape::Function {
            binders,
            parameters,
            result,
            unsafe_,
            abi,
            variadic,
        } = shape
        else {
            unreachable!();
        };
        let count = terms.list_len(&self.typed.types, root, parameters);
        let mut inputs = Vec::with_capacity(count);
        let finish = |checker: &mut Checker<'_>, terms: &mut Terms, term| {
            terms
                .finish_known(&mut checker.typed.types, term)
                .map(Option::unwrap)
                .map_err(|failure| checker.error(site, failure.message()))
        };
        for index in 0..count {
            let input = terms.list_child(&self.typed.types, root, parameters, index);
            inputs.push(finish(self, terms, input)?);
        }
        let result = finish(self, terms, result)?;
        let parameters = self.typed.types.lists.intern(&inputs);
        Ok(Shape::Function {
            binders,
            parameters,
            result,
            unsafe_,
            abi,
            variadic,
        })
    }

    fn retain_applied_recursive_equation(
        &mut self,
        site: Site,
        member: DefId,
        mut goal: Application,
        memo: Option<&mut TraitProof>,
    ) -> Result<()> {
        if goal.has_regions(&self.typed.types) {
            return Ok(());
        }
        if let Some(result) = self.closed_projection_result(goal.subject) {
            goal.subject = result;
        } else {
            if !self.typed.types.generic_inputs(goal.subject).is_empty() {
                return Ok(());
            }
            let mut roots = [goal.subject];
            self.normalize_closed_result_graph(site, &mut roots, None, MISSING_IMPLEMENTATION)?;
            goal.subject = roots[0];
        }
        if !self.closed_trait(goal) {
            return Ok(());
        }
        self.select_closed_member(site, (member, goal), MISSING_IMPLEMENTATION, memo)?;
        let Some(equation) = self.recursive_member_equation(member) else {
            return Ok(());
        };
        let schema = self.typed.traits.schemas[&goal.definition];
        let arguments = self.typed.types.arguments.get(goal.arguments).to_vec();
        // Retain the result contract under the same completed parent used by
        // the proof. Keep the original projection with its symbolic input too.
        let mut env = TypeEnvironment::new(
            self,
            site,
            (schema.self_def, goal.subject),
            goal.definition,
            &[],
            &arguments,
        );
        env.predicate(equation)?;
        Ok(())
    }

    pub(in crate::names::types::declarations::traits) fn retain_default_projection(
        &mut self,
        owner: DefId,
        source: Site,
        projection: TypeId,
        nesting: u32,
    ) -> FactResult<()> {
        self.typed
            .traits
            .results_mut()?
            .projections
            .declarations
            .push(DeclarationProjection {
                owner,
                source,
                projection,
                nesting,
                requirement: ProjectionRequirement::Bound(source.node),
            });
        Ok(())
    }

    pub(in crate::names::types) fn record_projected_signature(
        &mut self,
        owner: DefId,
        signature: TypeId,
    ) -> FactResult<()> {
        let late_inputs = (self.inspect_traits || self.for_lowir && self.has_associated_families())
            && self.projection_uses_late_input(owner, signature);
        if let Some(results) = &mut self.typed.traits.results {
            results
                .projections
                .callable_templates
                .insert(owner, late_inputs);
        }
        if self.inspect_traits {
            self.record_result_parent_inputs(owner, signature)?;
        }
        Ok(())
    }

    fn record_result_parent_inputs(&mut self, owner: DefId, signature: TypeId) -> FactResult<()> {
        let types = &self.typed.types;
        let Shape::Function { result, .. } = types.get(signature) else {
            unreachable!()
        };
        if !types.has_regions(result) || !types.contains_projection(result) {
            return Ok(());
        }
        let mut dependencies = Vec::new();
        let mut walk = NominalApplications::default();
        walk.start([result]);
        while let Some((projection, depth)) = walk.next_projection(types) {
            let (_, outer) = self.projection_goal(projection);
            if depth == 0
                && let Some((member, inner, _)) = self.forwarded_result_parent(outer)
            {
                dependencies.push((projection, outer.subject, member, inner));
            }
        }
        if dependencies.is_empty() {
            return Ok(());
        }
        // Interned prerequisites precede their users. Only a chain grounded
        // in a caller premise can expose its associated contract as evidence.
        dependencies.sort_unstable_by_key(|&(projection, ..)| projection.index());
        let written: HashSet<_> = self
            .owner_predicates(owner)
            .iter()
            .filter_map(|&(site, row)| match row {
                Predicate::Trait(goal) if !self.has_erased_binder(site) => Some(goal),
                _ => None,
            })
            .collect();
        let mut derived = HashSet::default();
        let mut parents = Vec::new();
        for (projection, subject, member, inner) in dependencies {
            if written.contains(&inner) || derived.contains(&subject) {
                derived.insert(projection);
                let subject = self.typed.traits.identities[&inner.definition].subject;
                parents.push((member, Application { subject, ..inner }));
            }
        }
        if !parents.is_empty() {
            let mut seen = HashSet::default();
            parents.retain(|&parent| seen.insert(parent));
            self.typed
                .traits
                .results_mut()?
                .projections
                .folded_signatures
                .get_or_insert_with(Box::default)
                .result_parents
                .insert(owner, parents.into_boxed_slice());
        }
        Ok(())
    }

    pub(super) fn forwarded_result_parent(
        &self,
        outer: Application,
    ) -> Option<(DefId, Application, bool)> {
        let types = &self.typed.types;
        if !matches!(types.get(outer.subject), Shape::Projection(..)) {
            return None;
        }
        let (member, inner) = self.projection_goal(outer.subject);
        if !inner.has_regions(types)
            || (outer.lifetimes, outer.arguments) != (inner.lifetimes, inner.arguments)
        {
            return None;
        }
        let formal = self.typed.traits.identities[&inner.definition];
        let results = self.typed.traits.results.as_ref()?;
        // A bound supplies the outer application in this scope when its
        // complete arguments are forwarded unchanged from the inner parent.
        let supplies = |(source, predicate)| {
            matches!(predicate, Predicate::Trait(goal) if goal.definition == outer.definition
                && types.is_formal_projection(member, goal.subject)
                && goal.lifetimes == formal.lifetimes && goal.arguments == formal.arguments)
                && !self.has_erased_binder(source)
        };
        if results
            .written_contract(member)
            .iter()
            .copied()
            .any(supplies)
        {
            Some((member, inner, false))
        } else {
            results
                .proof_where_contract(member)
                .any(supplies)
                .then_some((member, inner, true))
        }
    }

    fn projection_uses_late_input(&self, owner: DefId, signature: TypeId) -> bool {
        let types = &self.typed.types;
        let Shape::Function { binders, .. } = types.get(signature) else {
            unreachable!()
        };
        if binders == 0 || !types.has_regions(signature) {
            return false;
        }
        let early = self
            .typed
            .contracts
            .signatures
            .get(&owner)
            .map_or(&[][..], |contract| contract.early.as_slice());
        if early.len() == binders as usize {
            return false;
        }
        // Use declaration slots. The partially applied signature renumbers
        // early and late lifetimes and may have different IDs at every call.
        let mut early_slots = vec![false; binders as usize];
        for parameter in early {
            if let Some(slot) = early_slots.get_mut(parameter.index as usize) {
                *slot = true;
            }
        }
        let mut applications = NominalApplications::default();
        let mut regions = regions::types::Walk::default();
        applications.start([signature]);
        while let Some((ty, depth)) = applications.next_projection(types) {
            if types.has_regions(ty)
                && regions.summary(&self.typed, ty).free.iter().any(|&region| {
                    matches!(region, Region::Bound { depth: outer, index }
                        if outer + 1 == depth && early_slots.get(index as usize) == Some(&false))
                })
            {
                return true;
            }
        }
        regions.exhausted
    }

    pub(in crate::names::types) fn has_projected_signature(&self, owner: DefId) -> bool {
        self.typed
            .traits
            .results
            .as_ref()
            .is_some_and(|results| results.projections.callable_templates.contains_key(&owner))
    }

    pub(in crate::names::types) fn has_region_free_projected_method(&self, site: Site) -> bool {
        let Some(&method) = self.references.get(&site) else {
            return false;
        };
        if !self.typed.traits.method_traits.contains_key(&method)
            || !self.has_projected_signature(method)
        {
            return false;
        }
        let types = &self.typed.types;
        let Some(Shape::Item(_, signature, ..)) =
            self.typed.definitions[method.index()].map(|item| types.get(item))
        else {
            return false;
        };
        !types.has_regions(signature)
            && matches!(types.get(signature), Shape::Function { result, .. }
                if types.contains_projection(result))
    }

    pub(in crate::names::types) fn borrowed_associated_output(&self, method: DefId) -> Option<u32> {
        self.borrowed_projected_output(method, false)
            .map(|(_, binders)| binders)
    }

    pub(in crate::names::types) fn borrowed_projected_output(
        &self,
        method: DefId,
        captures: bool,
    ) -> Option<(DefId, u32)> {
        let member = self.typed.traits.results.as_ref()?.method(method)?;
        let &(owner, _) = self.typed.traits.method_traits.get(&method)?;
        let schema = self.typed.traits.schemas[&owner];
        if (schema.lifetimes != 0) != captures {
            return None;
        }
        let types = &self.typed.types;
        let Shape::Item(_, signature, ..) = types.get(self.typed.definitions[method.index()]?)
        else {
            return None;
        };
        let Shape::Function {
            binders,
            parameters,
            result,
            ..
        } = types.get(signature)
        else {
            return None;
        };
        let receiver = *types.lists.get(parameters).first()?;
        let Shape::Reference(_, Region::Bound { depth: 0, index }, referent) = types.get(receiver)
        else {
            return None;
        };
        let early = self
            .typed
            .contracts
            .signatures
            .get(&method)
            .map_or(&[][..], |signature| &signature.early);
        (Some(result) == self.typed.definitions[member.index()]
            && matches!(types.get(referent), Shape::Parameter(def, _) if def == schema.self_def)
            && !early.iter().any(|slot| slot.index == index))
        .then_some(())?;
        Some((
            member,
            binders.checked_sub(u32::try_from(early.len()).ok()?)?,
        ))
    }

    pub(in crate::names::types) fn early_projected_signature(&self, owner: DefId) -> bool {
        self.typed
            .traits
            .results
            .as_ref()
            .and_then(|results| results.projections.callable_templates.get(&owner))
            == Some(&false)
    }

    pub(in crate::names::types) fn has_projected_signatures(&self) -> bool {
        self.typed
            .traits
            .results
            .as_ref()
            .is_some_and(|results| !results.projections.callable_templates.is_empty())
    }

    pub(in crate::names::types::declarations) fn record_folded_signature(
        &mut self,
        owner: DefId,
        written: TypeId,
    ) -> FactResult<()> {
        self.typed
            .traits
            .results_mut()?
            .projections
            .folded_signatures
            .get_or_insert_with(Box::default)
            .written
            .insert(owner, written);
        Ok(())
    }

    pub(in crate::names::types) fn folded_signature(&self, owner: DefId) -> Option<TypeId> {
        self.typed
            .traits
            .results
            .as_ref()?
            .projections
            .folded_signatures
            .as_ref()?
            .written
            .get(&owner)
            .copied()
    }

    fn record_conditional_result(
        &mut self,
        owner: DefId,
        written: TypeId,
        implementation: DefId,
    ) -> FactResult<()> {
        self.typed
            .traits
            .results_mut()?
            .projections
            .folded_signatures
            .get_or_insert_with(Box::default)
            .conditional
            .get_or_insert_with(Box::default)
            .insert(
                owner,
                ConditionalResult {
                    written,
                    implementation,
                },
            );
        Ok(())
    }

    pub(in crate::names::types) fn has_conditional_result(&self, owner: DefId) -> bool {
        self.conditional_result(owner).is_some()
    }

    pub(in crate::names::types) fn has_conditional_receiver(&self, owner: DefId) -> bool {
        self.typed.traits.results.as_ref().is_some_and(|results| {
            results
                .projections
                .folded_signatures
                .as_ref()
                .is_some_and(|folded| {
                    folded
                        .receiver_scopes
                        .as_ref()
                        .is_some_and(|scopes| scopes.contains_key(&owner))
                })
        })
    }

    pub(in crate::names::types::declarations) fn record_conditional_receiver_inputs(
        &mut self,
        owner: DefId,
        projections: Vec<TypeId>,
    ) -> FactResult<()> {
        if projections.is_empty() {
            return Ok(());
        }
        let mut receivers: Vec<_> = projections
            .into_iter()
            .map(|projection| {
                let (member, goal) = self.projection_goal(projection);
                let subject = self.typed.traits.identities[&goal.definition].subject;
                (member, Application { subject, ..goal })
            })
            .collect();
        let folded = self
            .typed
            .traits
            .results_mut()?
            .projections
            .folded_signatures
            .get_or_insert_with(Box::default);
        folded
            .receiver_scopes
            .get_or_insert_with(Box::default)
            .insert(owner, false);
        if let Some(parents) = folded.result_parents.remove(&owner) {
            let mut inputs = parents.into_vec();
            inputs.append(&mut receivers);
            receivers = inputs;
        }
        let mut seen = HashSet::default();
        receivers.retain(|&input| seen.insert(input));
        folded
            .result_parents
            .insert(owner, receivers.into_boxed_slice());
        Ok(())
    }

    fn conditional_result(&self, owner: DefId) -> Option<&ConditionalResult> {
        self.typed
            .traits
            .results
            .as_ref()?
            .projections
            .folded_signatures
            .as_ref()?
            .conditional
            .as_ref()?
            .get(&owner)
    }

    pub(in crate::names::types) fn retain_callable_result_inputs(
        &mut self,
        owner: DefId,
        signature: TypeId,
        env: &regions::substitute::Substitution<'_>,
        substitute: &mut regions::substitute::Substituter,
    ) -> FactResult<()> {
        self.retain_bound_equation_scopes(owner, env, substitute);
        let count = self
            .caller_equations(owner)
            .filter(|record| record.nested_subjects)
            .map_or(0, |record| record.pairs.len());
        if count != 0 {
            substitute.reset();
            for index in 0..count {
                let (projection, _) = self.caller_signature_equations(owner)[index];
                let subject = self.projection_goal(projection).1.subject;
                if !matches!(self.typed.types.get(subject), Shape::Projection(..)) {
                    continue;
                }
                let (member, parent) = self.projection_goal(subject);
                let parent = Application {
                    subject: self.typed.traits.identities[&parent.definition].subject,
                    ..parent
                };
                let parent = parent.substitute_regions(&mut self.typed.types, substitute, env);
                self.retain_formal_result_scope(member, parent);
            }
        }
        let typed = &mut self.typed;
        if let Some(parents) = typed.traits.results.as_ref().and_then(|results| {
            results
                .projections
                .folded_signatures
                .as_ref()?
                .result_parents
                .get(&owner)
        }) {
            substitute.reset();
            for &(member, goal) in parents {
                let opened = goal.substitute_regions(&mut typed.types, substitute, env);
                typed.types.intern(opened.projection(member));
            }
        }
        self.retain_conditional_receiver_scope(owner, signature, substitute);
        let (written, implementation) = if let Some(conditional) = self.conditional_result(owner) {
            (conditional.written, Some(conditional.implementation))
        } else {
            let Shape::Function { result, .. } = self.typed.types.get(signature) else {
                unreachable!();
            };
            let Shape::Projection(member, ..) = self.typed.types.get(result) else {
                return Ok(());
            };
            let results = self.typed.traits.results()?;
            if !results
                .written_contract(member)
                .iter()
                .any(|&(_, predicate)| matches!(predicate, Predicate::Type(_, _)))
            {
                return Ok(());
            }
            (result, None)
        };
        let (member, written) = self.projection_goal(written);
        if !written.has_regions(&self.typed.types) {
            return Ok(());
        }
        // The formal result contract keeps this callable's lifetime inputs
        // even when its selected result erases them.
        let typed = &mut self.typed;
        let identity = typed.traits.identities[&written.definition];
        let goal = Application {
            subject: identity.subject,
            ..written
        };
        substitute.reset();
        let goal = goal.substitute_regions(&mut typed.types, substitute, env);
        self.retain_formal_result_scope(member, goal);
        let typed = &mut self.typed;
        let results = typed.traits.results()?;
        if let Some(implementation) = implementation
            && !results.header_outlives(member).is_empty()
        {
            let implementation = results
                .impl_application(implementation)
                .ok_or(Missing("associated type implementation"))?;
            typed.types.intern(implementation.projection(member));
        }
        Ok(())
    }

    pub(in crate::names::types) fn inherited_callable_result(
        &self,
        owner: DefId,
        signature: TypeId,
    ) -> Option<(DefId, Application)> {
        let inherited = self.typed.traits.elaborated.get(&owner)?;
        let Shape::Function { result, .. } = self.typed.types.get(signature) else {
            return None;
        };
        if !matches!(self.typed.types.get(result), Shape::Projection(..)) {
            return None;
        }
        let (member, parent) = self.projection_goal(result);
        let predicate = Predicate::Trait(parent);
        (parent.lifetimes != List::EMPTY
            && inherited.iter().any(|&(_, row)| row == predicate)
            && !self
                .owner_predicates(owner)
                .iter()
                .any(|&(_, row)| row == predicate))
        .then_some((member, parent))
    }

    fn retain_conditional_receiver_scope(
        &mut self,
        owner: DefId,
        signature: TypeId,
        substitute: &mut regions::substitute::Substituter,
    ) {
        let crate_data = &mut self.typed;
        let Some(retained) = crate_data.traits.results.as_mut().and_then(|results| {
            results
                .projections
                .folded_signatures
                .as_mut()?
                .receiver_scopes
                .as_mut()?
                .get_mut(&owner)
        }) else {
            return;
        };
        if std::mem::replace(retained, true) {
            return;
        }
        // Keep the normalized inputs in the declaration's binder order
        // before applying the call's independent lifetime substitutions.
        let types = &mut crate_data.types;
        let Shape::Function {
            binders,
            parameters,
            result,
            ..
        } = types.get(signature)
        else {
            unreachable!()
        };
        substitute.reset();
        let alias = |region: Region, depth| region.signature_alias(depth, binders);
        for index in 0..types.lists.get(parameters).len() {
            let parameter = types.lists.get(parameters)[index];
            if types.contains_projection(parameter) {
                substitute.rewrite(types, parameter, 0, &alias);
            }
        }
        if types.contains_projection(result) {
            substitute.rewrite(types, result, 0, &alias);
        }
    }

    pub(in crate::names::types) fn reuse_folded_application(
        &mut self,
        key: (DefId, List),
        publish: Option<Site>,
    ) -> bool {
        let Some(results) = &mut self.typed.traits.results else {
            return false;
        };
        let Some(selections) = results
            .projections
            .folded_signatures
            .as_ref()
            .and_then(|signatures| signatures.applied.get(&key))
        else {
            return false;
        };
        if let Some(site) = publish {
            results.projection_uses.extend(
                selections
                    .iter()
                    .map(|s| (site, s.owner, s.lifetimes, s.arguments)),
            );
        }
        true
    }

    pub(in crate::names::types) fn retain_folded_application(
        &mut self,
        site: Site,
        key: (DefId, List),
        signature: Shape<TypeId>,
        (dispatch_trait, publish): (Option<DefId>, bool),
        mut selections: Vec<Selection>,
    ) -> Result<()> {
        if let Some(dispatch_trait) = dispatch_trait {
            let Shape::Function {
                parameters, result, ..
            } = signature
            else {
                unreachable!();
            };
            let types = &self.typed.types;
            let mut walk = NominalApplications::default();
            let mut seen = HashSet::default();
            selections.retain(|&selection| seen.insert(selection));
            walk.start(types.lists.get(parameters).iter().copied().chain([result]));
            while let Some((projection, _)) = walk.next_projection(&self.typed.types) {
                let (_, goal) = self.projection_goal(projection);
                // The nested applications can use the checked result's
                // equations. Record the independently selected parents.
                if goal.definition != dispatch_trait
                    && !goal.contains_projection(&self.typed.types)
                    && self.closed_trait(goal)
                {
                    let selected =
                        self.select_projection_parent(site, goal, MISSING_IMPLEMENTATION)?;
                    if seen.insert(selected) {
                        selections.push(selected);
                    }
                }
            }
        }
        let results = self.typed.traits.results_mut()?;
        if publish {
            results.projection_uses.extend(
                selections
                    .iter()
                    .map(|s| (site, s.owner, s.lifetimes, s.arguments)),
            );
        }
        let applications = &mut results
            .projections
            .folded_signatures
            .as_mut()
            .ok_or(Missing("folded signatures"))?
            .applied;
        if applications.len() < 65_536 {
            applications.insert(key, selections.into_boxed_slice());
        }
        Ok(())
    }

    pub(in crate::names::types::declarations::traits) fn proof_predicates(
        &self,
        owner: DefId,
    ) -> &[(Site, Predicate)] {
        self.typed
            .traits
            .results
            .as_ref()
            .and_then(|results| results.projections.formed_bounds.as_ref())
            .and_then(|bounds| bounds.get(&owner))
            .map_or_else(|| self.owner_predicates(owner), Vec::as_slice)
    }

    pub(in crate::names::types) fn has_projected_bound_argument(&self, goal: Application) -> bool {
        // Callable input tuples key their Output equations. The callable
        // solver normalizes both together after opening the binder.
        let types = &self.typed.types;
        types.arguments.get(goal.arguments).iter().any(|argument| {
            matches!(*argument, Argument::Type(term) if term.concrete().is_some_and(|ty| types.contains_projection(ty)))
        }) && self.graph.call_trait(goal.definition).is_none()
            && self.graph.source_call_kind(goal.definition).is_none()
    }

    // Resolve only argument types, leaving each bound's subject and
    // identity available for the independent projection check below.
    fn form_bound_arguments(&mut self, owner: DefId, work: &mut ScopedProof) -> Result<bool> {
        let mut revised = None;
        let mut graph = super::proof::PredicateTypeGraph::default();
        for index in 0..self.owner_predicates(owner).len() {
            let (site, predicate) = self.owner_predicates(owner)[index];
            let Predicate::Trait(goal) = predicate else {
                continue;
            };
            if !self.has_projected_bound_argument(goal) {
                continue;
            }
            let formed = goal.normalize_type_inputs(self, |checker, roots| {
                work.solver.normalize_formed_predicate_types(
                    checker,
                    site,
                    &work.assumptions,
                    &mut roots[1..],
                    &mut graph,
                )
            })?;
            if formed != goal {
                let bounds = revised.get_or_insert_with(|| self.owner_predicates(owner).to_vec());
                bounds[index].1 = Predicate::Trait(formed);
            }
        }
        let Some(bounds) = revised else {
            return Ok(false);
        };
        self.typed
            .traits
            .results_mut()?
            .projections
            .formed_bounds
            .get_or_insert_with(Box::default)
            .insert(owner, bounds);
        Ok(true)
    }

    pub(in crate::names::types) fn validate_scoped_projections(&mut self) -> Result<()> {
        let Some(results) = &mut self.typed.traits.results else {
            return Ok(());
        };
        let mut requests = std::mem::take(&mut results.projections.declarations);
        if requests.is_empty() {
            return Ok(());
        }
        let method_sources = self.method_family_sources(&requests);
        requests.sort_by_key(|request| request.owner);
        let mut work = ScopedProof::default();
        for group in requests.chunk_by(|left, right| left.owner == right.owner) {
            let owner = group[0].owner;
            let source = self.graph.def(owner).source_site()?;
            let captured_receiver = self.captured_result_proof(owner).and_then(|projection| {
                let receiver = self.projection_goal(projection).1.subject;
                group
                    .iter()
                    .all(|request| {
                        request.nesting == 0
                            && (request.projection == projection || request.projection == receiver)
                    })
                    .then_some(receiver)
            });
            let impl_header = (self.for_lowir || self.inspect_generics)
                && self.graph.def(owner).kind == Kind::SelfType
                && matches!(self.item(source).kind, ItemKind::Impl { .. });
            let method = method_sources
                .get(&owner)
                .copied()
                .flatten()
                .map(|def| {
                    self.graph
                        .def(def)
                        .site
                        .ok_or(Missing("projection method site"))
                })
                .transpose()?;
            let forwarded = if self.inspect_traits {
                work.open_forwarded_family_definition(self, owner, group)
            } else {
                None
            };
            let mut scratch = self.typed.types.checkpoint();
            let revision = self.type_publication_revision();
            work.assumptions.clear();
            let assumptions = self
                .typed
                .traits
                .constant_environment(owner)
                .unwrap_or(owner);
            let environment = self
                .family(assumptions)
                .map_or(assumptions, |family| family.parent);
            work.assumptions.extend(self, environment, source)?;
            if environment == owner
                && self.typed.contracts.signatures.contains_key(&owner)
                && group
                    .iter()
                    .any(|request| matches!(request.requirement, ProjectionRequirement::Bound(_)))
                && self.form_bound_arguments(owner, &mut work)?
            {
                scratch = self.typed.types.checkpoint();
                work.assumptions.clear();
                work.assumptions.extend(self, environment, source)?;
            }
            if let Some(family) = self.family(assumptions) {
                work.family_facts.clear();
                work.family_facts.extend_from_slice(&family.predicates);
                work.assumptions
                    .extend_predicates(self, source, &work.family_facts)?;
            }
            work.checked.clear();
            if let Some(redirected) = &mut work.redirected {
                redirected.clear();
            }
            work.start(self, owner, source);
            if let Some((_, _, binders)) = forwarded {
                for index in 0..binders {
                    let bound = Region::Bound { depth: 0, index };
                    work.regions
                        .alias_declaration_region(&self.typed, source, bound);
                }
            }
            work.method_family_edges.clear();
            work.retained_callables.clear();
            work.implied_family_inputs.clear();
            if group
                .iter()
                .any(|request| matches!(request.requirement, ProjectionRequirement::Callable(_)))
            {
                work.retain_callable_projections(self, owner);
            }
            if group.iter().any(|request| {
                self.family(self.projection_goal(request.projection).0)
                    .is_some()
            }) {
                work.assume_family_inputs(self, owner, source)?;
                if work.implied_family_inputs.iter().any(|&(_, predicate)| {
                    matches!(predicate, Predicate::Type(ty, _) if !scratch.retains_type(ty))
                }) {
                    scratch = self.typed.types.checkpoint();
                }
            }
            for request in group {
                let (member, goal) = self.projection_goal(request.projection);
                let family = self.family(member).is_some();
                let written = (goal, request.nesting);
                let first_local =
                    (request.nesting != 0).then(|| work.regions.declaration_witness_base());
                let goal = if family {
                    let callable = match request.requirement {
                        ProjectionRequirement::Callable(depth)
                            if work
                                .retained_callables
                                .contains(&(request.projection, request.nesting)) =>
                        {
                            depth
                        }
                        _ => 0,
                    };
                    let projection = if let Some((written, opened, _)) = forwarded
                        && request.nesting == 0
                        && request.projection == written
                    {
                        work.callable_lifetimes.clear();
                        opened
                    } else {
                        work.open_projection(self, request.projection, (request.nesting, callable))
                    };
                    let first = work.regions.requirement_count();
                    work.check_family_requirements(self, request.source, projection)?;
                    if let Some(method) = method {
                        let end = work.regions.requirement_count();
                        if end != first {
                            work.regions.relabel_requirements(first, method);
                            work.method_family_edges.push(first..end);
                        }
                    }
                    self.projection_goal(projection).1
                } else {
                    work.open(self, goal, request.nesting)
                };
                let proven = if work.checked.insert(goal) {
                    let proven = work.check(
                        self,
                        request.source,
                        (goal, written),
                        first_local,
                        (request.requirement, impl_header),
                    )?;
                    if let Some(premise) = proven.filter(|&premise| premise != goal) {
                        work.redirected
                            .get_or_insert_with(Box::default)
                            .insert(goal, premise);
                    }
                    proven
                } else {
                    work.redirected
                        .as_ref()
                        .and_then(|redirected| redirected.get(&goal).copied())
                        .or_else(|| work.assumptions.contains(goal).then_some(goal))
                };
                let Some(premise) = proven.filter(|_| !family) else {
                    continue;
                };
                let start = work.assumptions.implied.len();
                let applied = if captured_receiver == Some(request.projection) {
                    work.assumptions.extend_checked_result_contract(
                        self,
                        request.source,
                        member,
                        premise,
                    )?
                } else {
                    work.assumptions.extend_result_contract(
                        self,
                        request.source,
                        member,
                        premise,
                    )?
                };
                if applied {
                    work.solver.start_body();
                    for &(site, predicate) in &work.assumptions.implied[start..] {
                        work.regions.predicate(&self.typed, predicate, true, site);
                    }
                }
            }
            work.regions
                .prove_capabilities(&self.typed, self.graph, source, [])?;
            work.regions.check_formation_outlives_with(
                &self.typed,
                self.graph,
                source,
                |_, edge| {
                    let index = work
                        .method_family_edges
                        .partition_point(|range| range.end <= edge);
                    if work
                        .method_family_edges
                        .get(index)
                        .is_some_and(|range| range.contains(&edge))
                    {
                        super::super::conformance::LIFETIME
                    } else {
                        ASSOCIATED_LIFETIME
                    }
                },
            )?;
            work.publish_family_inputs(self, owner, source);
            if revision == self.type_publication_revision() {
                // The declaration already owns its retained types. Instantiated
                // bounds and opened binders are local to this formation proof.
                if scratch.has_new_shapes(&self.typed.types) {
                    work.regions.forget_type_summaries();
                    if let Some(walk) = &mut work.callable_regions {
                        walk.clear();
                    }
                }
                self.typed.types.rewind(scratch);
            }
        }
        Ok(())
    }

    fn method_family_sources(
        &self,
        requests: &[DeclarationProjection],
    ) -> HashMap<DefId, Option<DefId>> {
        let mut methods = HashMap::<DefId, Option<DefId>>::default();
        if !self.has_associated_families() {
            return methods;
        }
        for request in requests {
            if self
                .family(self.projection_goal(request.projection).0)
                .is_some()
            {
                methods.entry(request.owner).or_default();
            }
        }
        // The written application belongs to its declaration's environment,
        // even when comparison erased it. An override owns the comparison
        // diagnostic on either side; its premises never validate the trait.
        for method in &self.typed.traits.methods {
            if method.declaration != method.selected {
                if let Some(selected) = methods.get_mut(&method.declaration) {
                    selected.get_or_insert(method.selected);
                }
                if let Some(selected) = methods.get_mut(&method.selected) {
                    *selected = Some(method.selected);
                }
            }
        }
        methods
    }
}

impl ProofWork {
    fn conditional_signature_result(
        &mut self,
        checker: &mut Checker<'_>,
        (owner, source): (DefId, Site),
        (parameters, binders): (List, u32),
        (member, goal, original): (DefId, Application, TypeId),
    ) -> Result<Option<(TypeId, DefId)>> {
        self.assumptions.clear();
        self.assumptions.extend(checker, owner, source)?;
        self.solver.start_body();
        self.regions.start(binders, 0, &[]);
        for &(site, predicate) in &self.assumptions.implied {
            self.regions
                .predicate(&checker.typed, predicate, true, site);
        }
        for &input in checker.typed.types.lists.get(parameters) {
            self.regions
                .well_formed(&checker.typed, input, true, source);
        }
        let witness = self.regions.declaration_witness_base();
        let selection = self.solver.check_application(
            checker,
            source,
            &mut self.terms,
            &self.assumptions,
            goal,
            &mut self.regions,
        )?;
        let Some(Evidence::Implemented {
            implementation,
            arguments,
            lifetimes,
        }) = selection
        else {
            return Ok(None);
        };
        if self.solver.opened_witnesses(witness) {
            return Ok(None);
        }
        let ty = checker.selected_associated_result(
            source,
            member,
            implementation.owner,
            arguments,
            lifetimes,
        )?;
        let ty = self.solver.normalize_declaration_type(
            checker,
            source,
            &self.assumptions,
            ty,
            &mut self.regions,
        )?;
        // This type is in the declaration's binder. Leave any selection
        // needing fresh witnesses or unpaid debts in the original signature.
        let proven = ty != original
            && !self.solver.opened_witnesses(witness)
            && self.regions.check(checker.graph, source).is_ok();
        Ok(proven.then_some((ty, implementation.owner)))
    }
}

#[derive(Default)]
struct ScopedProof {
    solver: TraitProof,
    terms: Terms,
    regions: regions::Proof,
    assumptions: Assumptions,
    rebase: regions::substitute::Substituter,
    checked: HashSet<Application>,
    redirected: Option<Box<HashMap<Application, Application>>>,
    applications: NominalApplications,
    inputs: Vec<TypeId>,
    family_facts: Vec<(Site, Predicate)>,
    family_requirements: Vec<Predicate>,
    implied_family_inputs: Vec<(Site, Predicate)>,
    family_input_sites: Vec<Site>,
    method_family_edges: Vec<std::ops::Range<usize>>,
    retained_callables: HashSet<(TypeId, u32)>,
    callable_lifetimes: HashSet<Region>,
    callable_regions: Option<regions::types::Walk>,
}

impl ScopedProof {
    fn open_forwarded_family_definition(
        &mut self,
        checker: &mut Checker<'_>,
        owner: DefId,
        requests: &[DeclarationProjection],
    ) -> Option<(TypeId, TypeId, u32)> {
        let family = checker.family(owner)?;
        let (captures, binders) = (family.captures, family.regions);
        if binders == captures {
            return None;
        }
        let written = checker.typed.definitions[owner.index()]?;
        let types = &checker.typed.types;
        let Shape::Projection(member, _, _, arguments) = types.get(written) else {
            return None;
        };
        let (regions, _) = types.arguments.family_arguments(arguments);
        if owner == member || checker.family(member).is_none()
            || !requests.iter().any(|request| request.nesting == 0 && request.projection == written)
            || !types.region_lists.get(regions).iter().any(|region| {
                matches!(region, Region::Bound { depth: 0, index } if (captures..binders).contains(index))
            })
        {
            return None;
        }
        // Keep the result at the application proved by this declaration.
        // Each opened slot is equated with the corresponding owner slot.
        self.rebase.reset();
        let opened =
            self.rebase
                .rewrite(&mut checker.typed.types, written, 0, &|region, nesting| {
                    region.signature_alias(nesting, binders)
                });
        Some((written, opened, binders))
    }

    fn start(&mut self, checker: &Checker<'_>, owner: DefId, source: Site) {
        let typed = &checker.typed;
        let signature = typed.definitions[owner.index()].and_then(|ty| match typed.types.get(ty) {
            Shape::Item(_, signature, ..) => Some(signature),
            _ => None,
        });
        let binders = signature.map_or_else(
            || {
                typed
                    .contracts
                    .arities
                    .get(&owner)
                    .copied()
                    .unwrap_or_default()
            },
            |ty| match typed.types.get(ty) {
                Shape::Function { binders, .. } => binders,
                _ => unreachable!(),
            },
        );
        let binders = typed
            .contracts
            .body_universals
            .get(&owner)
            .copied()
            .unwrap_or(binders);
        let binders = checker
            .family(owner)
            .map_or(binders, |family| family.regions);
        self.regions.start(binders, 0, &[]);
        if let Some(signature) = signature {
            self.regions.signature(typed, signature, owner, source);
        } else if typed.contracts.nominals.contains_key(&owner)
            && let Some(nominal) = typed.definitions[owner.index()]
        {
            // Field projections use the outlives bounds already inferred
            // for their enclosing aggregate.
            self.regions.well_formed(typed, nominal, true, source);
        }
        let input_owner = checker.family(owner).map_or(owner, |family| family.parent);
        if let Some(&inputs) = typed.associated.header_inputs.get(&input_owner) {
            self.regions.assume_input_formation(typed, inputs, source);
        }
        for &(site, predicate) in &self.assumptions.implied {
            self.regions.predicate(typed, predicate, true, site);
        }
    }

    fn open(&mut self, checker: &mut Checker<'_>, goal: Application, nesting: u32) -> Application {
        if nesting == 0 {
            return goal;
        }
        let opened = RefCell::new((HashMap::default(), &mut self.regions));
        let rewrite = |region, inner| match region {
            Region::Bound { depth, index } if depth >= inner + nesting => Region::Bound {
                depth: depth - nesting,
                index,
            },
            Region::Bound { depth, index } if depth >= inner => {
                let (slots, proof) = &mut *opened.borrow_mut();
                *slots
                    .entry((depth - inner, index))
                    .or_insert_with(|| proof.open_projection_binder())
            }
            _ => region,
        };
        rewrite_goal_regions(&mut checker.typed.types, &mut self.rebase, goal, &rewrite)
    }

    fn retain_callable_projections(&mut self, checker: &Checker<'_>, owner: DefId) {
        let Some(item) = checker.typed.definitions[owner.index()] else {
            return;
        };
        let types = &checker.typed.types;
        let Shape::Item(_, signature, ..) = types.get(item) else {
            return;
        };
        let Shape::Function {
            parameters, result, ..
        } = types.get(signature)
        else {
            unreachable!()
        };
        self.applications
            .start(types.lists.get(parameters).iter().copied().chain([result]));
        while let Some((projection, depth)) = self.applications.next_projection(types) {
            if depth != 0
                && checker
                    .family(checker.projection_goal(projection).0)
                    .is_some()
            {
                self.retained_callables.insert((projection, depth));
            }
        }
    }

    fn open_projection(
        &mut self,
        checker: &mut Checker<'_>,
        projection: TypeId,
        (nesting, callable): (u32, u32),
    ) -> TypeId {
        self.callable_lifetimes.clear();
        if nesting == 0 {
            return projection;
        }
        let opened = RefCell::new((HashMap::default(), &mut self.regions));
        let rewrite = |region, inner| match region {
            Region::Bound { depth, index } if depth >= inner + nesting => Region::Bound {
                depth: depth - nesting,
                index,
            },
            Region::Bound { depth, index } if depth >= inner => {
                let (slots, proof) = &mut *opened.borrow_mut();
                *slots
                    .entry((depth - inner, index))
                    .or_insert_with(|| proof.open_projection_binder())
            }
            _ => region,
        };
        self.rebase.reset();
        let projection = self
            .rebase
            .rewrite(&mut checker.typed.types, projection, 0, &rewrite);
        if callable != 0 {
            self.callable_lifetimes.extend(
                opened
                    .into_inner()
                    .0
                    .into_iter()
                    .filter_map(|((depth, _), region)| (depth < callable).then_some(region)),
            );
        }
        projection
    }

    fn assume_family_inputs(
        &mut self,
        checker: &mut Checker<'_>,
        owner: DefId,
        source: Site,
    ) -> Result<()> {
        let Some(ty) = checker.typed.definitions[owner.index()] else {
            return Ok(());
        };
        let Shape::Item(_, signature, ..) = checker.typed.types.get(ty) else {
            return Ok(());
        };
        let Shape::Function {
            parameters, result, ..
        } = checker.typed.types.get(signature)
        else {
            unreachable!()
        };
        self.family_input_sites.clear();
        let mut result_source = source;
        if checker.inspect_traits
            && let ItemKind::Function {
                parameters, result, ..
            } = checker.item(source).kind
        {
            self.family_input_sites.extend(
                checker
                    .children(source, parameters)
                    .filter_map(|site| checker.graph.unwrapped(site)),
            );
            if let Some(result) = result {
                result_source = source.child(result);
            }
        }
        self.applications.start([]);
        let inputs = checker.typed.types.lists.get(parameters).len();
        for index in 0..inputs {
            let input = checker.typed.types.lists.get(parameters)[index];
            if !checker.typed.types.contains_projection(input) {
                continue;
            }
            let source = self
                .family_input_sites
                .get(index)
                .copied()
                .unwrap_or(source);
            self.applications.push_root(input);
            self.assume_family_input(checker, source)?;
        }
        if checker.typed.types.contains_projection(result) {
            self.applications.push_root(result);
            self.assume_family_input(checker, result_source)?;
        }
        Ok(())
    }

    fn assume_family_input(&mut self, checker: &mut Checker<'_>, source: Site) -> Result<()> {
        while let Some((projection, depth)) =
            self.applications.next_projection(&checker.typed.types)
        {
            if checker
                .family(checker.projection_goal(projection).0)
                .is_none()
            {
                continue;
            }
            self.family_requirements.clear();
            checker.family_application_requirements(
                source,
                projection,
                &mut self.family_requirements,
            )?;
            for &written in &self.family_requirements {
                let predicate = match written {
                    Predicate::ForAll(id) => {
                        let clause = checker.typed.quantified(id);
                        if !matches!(
                            clause.predicate,
                            Predicate::Type(..) | Predicate::Region(..)
                        ) {
                            continue;
                        }
                        let Some(predicate) =
                            clause.independent(&mut checker.typed.types, &mut self.rebase)
                        else {
                            continue;
                        };
                        predicate
                    }
                    _ => written,
                };
                if let Some(predicate) =
                    Self::rebase_signature_outlives(&mut self.rebase, checker, predicate, depth)
                {
                    self.regions
                        .predicate(&checker.typed, predicate, true, source);
                    self.implied_family_inputs.push((source, predicate));
                }
            }
        }
        Ok(())
    }

    fn rebase_signature_outlives(
        substitute: &mut regions::substitute::Substituter,
        checker: &mut Checker<'_>,
        predicate: Predicate,
        depth: u32,
    ) -> Option<Predicate> {
        if !matches!(predicate, Predicate::Type(..) | Predicate::Region(..)) {
            return None;
        }
        if depth == 0 {
            return Some(predicate);
        }
        // A well-formed nested type can constrain the enclosing signature.
        // A requirement using a nested slot does not bind the caller.
        let types = &mut checker.typed.types;
        let checkpoint = types.checkpoint();
        let local = std::cell::Cell::new(false);
        let predicate = regions::quantified::rewrite(
            types,
            substitute,
            predicate,
            &|region, inner| match region {
                Region::Bound {
                    depth: binder,
                    index,
                } if binder >= inner + depth => Region::Bound {
                    depth: binder - depth,
                    index,
                },
                Region::Bound { depth: binder, .. } if binder >= inner => {
                    local.set(true);
                    region
                }
                _ => region,
            },
        );
        if local.get() {
            types.rewind(checkpoint);
            None
        } else {
            Some(predicate)
        }
    }

    fn publish_family_inputs(&mut self, checker: &mut Checker<'_>, owner: DefId, source: Site) {
        if self.implied_family_inputs.is_empty() {
            return;
        }
        if checker.for_lowir {
            checker
                .typed
                .contracts
                .nominal_implied_types
                .entry(owner)
                .or_default()
                .extend(
                    self.implied_family_inputs
                        .iter()
                        .map(|&(_, predicate)| predicate),
                );
        } else if checker.inspect_traits
            && let ItemKind::Function {
                body: Some(body), ..
            } = checker.item(source).kind
        {
            let body = source.child(body);
            let previous = checker.body_regions.signatures.entry(body).or_default();
            let mut requirements = std::mem::take(&mut previous.requirements).into_vec();
            requirements.extend_from_slice(&self.implied_family_inputs);
            previous.requirements = requirements.into_boxed_slice();
        }
    }

    fn check_family_requirements(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        projection: TypeId,
    ) -> Result<()> {
        self.family_requirements.clear();
        checker.family_application_requirements(
            source,
            projection,
            &mut self.family_requirements,
        )?;
        for &requirement in &self.family_requirements {
            if !self.callable_lifetimes.is_empty()
                && super::super::families::callable_trait_condition(
                    &checker.typed,
                    &mut self.callable_regions,
                    requirement,
                    |region, _| self.callable_lifetimes.contains(&region),
                )
            {
                continue;
            }
            let predicate = match requirement {
                Predicate::Capability(ty, capability, _) => Predicate::Capability(
                    ty,
                    capability,
                    regions::CapabilityCause::FamilyApplication,
                ),
                other => other,
            };
            if matches!(
                predicate,
                Predicate::Trait(_) | Predicate::ProjectionEq(..) | Predicate::ForAll(_)
            ) {
                if !self.solver.prove_type_requirement(
                    checker,
                    source,
                    &mut self.terms,
                    &self.assumptions,
                    predicate,
                    &mut self.regions,
                )? {
                    return Err(checker.error(
                        source,
                        "associated family argument does not satisfy its declared contract",
                    ));
                }
            } else {
                self.regions
                    .predicate(&checker.typed, predicate, false, source);
            }
        }
        Ok(())
    }

    fn application_inputs(types: &Types, goal: Application, inputs: &mut Vec<TypeId>) {
        inputs.clear();
        inputs.push(goal.subject);
        inputs.extend(
            types
                .arguments
                .get(goal.arguments)
                .iter()
                .filter_map(|arg| match arg {
                    Argument::Type(ty) => ty.concrete(),
                    Argument::Const(_) => None,
                }),
        );
    }

    fn check(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        (goal, (written, binders)): (Application, (Application, u32)),
        first_local: Option<std::num::NonZeroU32>,
        (requirement, impl_header): (ProjectionRequirement<NodeId>, bool),
    ) -> Result<Option<Application>> {
        // The trait is proved for fresh lifetimes in place of the clause's
        // own binders. Formation owes nothing to those lifetimes: each
        // application that instantiates the clause forms its own inputs.
        let formed = if binders == 0 { goal } else { written };
        Self::application_inputs(&checker.typed.types, formed, &mut self.inputs);
        for &input in &self.inputs {
            self.regions
                .well_formed_under_binders(&checker.typed, input, binders, source);
        }
        if let Some(first) = first_local {
            Self::application_inputs(&checker.typed.types, goal, &mut self.inputs);
            // Selection can recheck the receiver through a generic impl.
            // The borrow of each freshly opened input is valid within this
            // application. Keep the outer debts checked above independent.
            for &input in &self.inputs {
                self.regions
                    .assume_bound_borrows(&checker.typed, input, source, first);
            }
        }
        self.applications.start(self.inputs.iter().copied());
        while let Some((ty, nesting)) = self.applications.next(&checker.typed.types) {
            for predicate in checker.nominal_requirements(source, ty, false)? {
                if let Predicate::Trait(required) = predicate {
                    let required = self.open(checker, required, nesting);
                    if !self.solver.prove_application(
                        checker,
                        source,
                        &mut self.terms,
                        &self.assumptions,
                        required,
                        &mut self.regions,
                    )? {
                        return Err(checker.error(
                            source,
                            "nominal type argument must implement its declared trait",
                        ));
                    }
                } else if let Predicate::ProjectionEq(..) = predicate {
                    if let Some(requirement) = super::super::generics::rebase_callable_requirement(
                        &mut checker.typed.types,
                        &mut self.rebase,
                        predicate,
                        nesting,
                    ) && !self.solver.prove_type_requirement(
                        checker,
                        source,
                        &mut self.terms,
                        &self.assumptions,
                        requirement,
                        &mut self.regions,
                    )? {
                        return Err(checker.error(
                            source,
                            "nominal type argument must satisfy its associated type equality",
                        ));
                    }
                } else if nesting == 0 {
                    self.regions
                        .predicate(&checker.typed, predicate, false, source);
                }
            }
        }
        let start = self.regions.requirement_count();
        let mut query = Goal::from_application(&checker.typed.types, goal);
        if impl_header && checker.typed.types.contains_projection(goal.subject) {
            // A projection formed in the impl header needs an admitted
            // premise on its receiver or a separately selected impl.
            query.origin = Some(GoalOrigin::ImplHeaderProjection);
        }
        let Some(evidence) = self.solver.check_declaration_goal(
            (checker, source, &mut self.terms),
            &self.assumptions,
            &query,
            &mut self.regions,
            (false, 0),
        )?
        else {
            return Err(match requirement {
                ProjectionRequirement::Bound(bound) => {
                    // A written argument must be well formed in the
                    // signature. Omitted defaults still require validation
                    // against the declared trait.
                    let message = if self.assumptions.feature_owner.is_some_and(|owner| {
                        checker.typed.contracts.signatures.contains_key(&owner)
                    }) && !super::super::generics::split_arguments(
                        checker,
                        source.child(bound),
                    )?
                    .1
                    .is_empty()
                    {
                        MISSING_IMPLEMENTATION
                    } else {
                        MISSING_VALIDATED_IMPLEMENTATION
                    };
                    checker.error(source.child(bound), message)
                }
                ProjectionRequirement::ContainingType(ty) => {
                    checker.error(source.child(ty), MISSING_IMPLEMENTATION)
                }
                ProjectionRequirement::Written | ProjectionRequirement::Callable(_) => {
                    checker.error(source, MISSING_IMPLEMENTATION)
                }
            });
        };
        // A selected premise can have normalized inputs or different region
        // identities. Its result contract is true in the caller's environment.
        // The requested application still owes every equation and parent
        // obligation recorded by selection.
        Ok(match evidence {
            Evidence::Assumed(premise) => {
                // A projection used as Self supplies the premise and its
                // lifetime arguments. Point at that input when the outer
                // trait is requested with different lifetimes.
                if matches!(checker.typed.types.get(goal.subject), Shape::Projection(..))
                    && premise.subject == goal.subject
                    && premise.lifetimes != goal.lifetimes
                    && let Syntax::Qualified(subject, ..) = checker.syntax(source)
                {
                    self.regions
                        .relabel_requirements(start, source.child(subject));
                }
                Some(premise)
            }
            _ => None,
        })
    }
}
