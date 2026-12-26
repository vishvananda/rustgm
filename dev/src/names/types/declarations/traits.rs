use crate::names::types::FactResult;
mod aliases;
mod budget;
mod call_traits;
pub(in crate::names::types) use call_traits::ContextualCallable;
mod coherence;
pub(in crate::names::types) mod comparison;
mod conformance;
mod const_traits;
pub(in crate::names::types) mod operators;
mod trait_calls;
pub(in crate::names::types) use self::const_traits::{ConstQualifications, source_const_bound};
pub(in crate::names::types) mod constants;
mod constraints;
mod dispatch;
pub(in crate::names::types) mod families;
mod formation;
mod iteration;
pub(in crate::names::types) mod object;
mod overlap;
pub(in crate::names::types) mod projections;
mod proof;
pub(super) use conformance::SourceMethodViews;
pub(in crate::names::types) use proof::resolve_projection_arguments;
pub(super) use proof::{closed_type, compatible_arguments};
mod copy_obligations;
pub(in crate::names::types) mod results;
pub(super) mod selection;
mod shared_statics;
mod specialization;
pub(in crate::names::types) use specialization::Specializations;

pub(in crate::names::types) use aliases::Aliases;
pub(in crate::names::types) use formation::DeclarationAliases;
pub(in crate::names::types::declarations) use formation::{
    HeaderPredicateShapes, ReceiverCandidateViews,
};
pub(in crate::names::types::declarations) use projections::HeaderResultInputs;
pub(in crate::names::types::declarations) use proof::SignatureEquations;
pub(in crate::names::types) use proof::SignatureProjection;
pub(in crate::names::types) use proof::{
    Assumptions, ConstantReceiverScope, DispatchEquation, EquationMatchWork, Evidence, Goal,
    GoalOrigin, InherentMatch, InherentProbe, Outcome, ProjectionEqualityScope, TraitProof,
    UNSATISFIED, quantified_bound_inputs, retain_condition_shape,
};

use super::generics::{Argument, ConstArgument, substitute::Substitute};
use super::receivers::{Inventory, Member, OwnerKind};
use super::{
    Abi, AggregateDeclarations, Annotation, BinaryOp, Binder, CONST_CAPTURE, Checker, Children,
    Class, ClosureId, DefId, Error, ExpansionError, FileId, GenericKind, Graph, HashMap,
    Initializer, InitializerKind, InputType, IntType, Item, ItemKind, LifetimeMode, List, Missing,
    Namespace, NodeId, NonZeroU32, Predicate, Primitive, ProjectionRequirement, Region, RegionFact,
    RegionOrigin, RegionUnit, Result, Shape, Signature, Site, Syntax, Term, Terms, TypeFlavor,
    TypeId, TypedCrate, Types, UNIT, UnaryOp, equality, generics, instances, is_lifetime,
    receivers, regions, site_key, store, table_slot, terms, traits,
};
mod opaque_returns;
use crate::fasthash::HashSet;
use crate::names::NameId;
use crate::syntax::items::Visibility;
pub(in crate::names::types) use opaque_returns::OpaqueOverrideMode;

/// The active inference state and diagnostic site for a trait proof.
pub(in crate::names::types) type ProofContext<'a, 'g> = (&'a mut Checker<'g>, Site, &'a mut Terms);

const OVERLAP: &str = "overlapping trait implementation headers require coherence proof";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(in crate::names::types) struct Application {
    pub(in crate::names::types) definition: DefId,
    pub(in crate::names::types) subject: TypeId,
    pub(in crate::names::types) lifetimes: List,
    pub(in crate::names::types) arguments: List,
}

impl Application {
    fn projection(self, member: DefId) -> Shape<TypeId> {
        Shape::Projection(member, self.subject, self.lifetimes, self.arguments)
    }

    fn has_concrete_inputs(self, types: &Types) -> bool {
        !types.has_parameters(self.subject)
            && types
                .arguments
                .get(self.arguments)
                .iter()
                .all(|argument| match *argument {
                    Argument::Type(ty) => !ty.may_have_parameters(types),
                    Argument::Const(value) => value.is_closed(),
                })
    }

    pub(in crate::names::types) fn has_runtime_inputs(self, typed: &TypedCrate) -> bool {
        if !self.has_concrete_inputs(&typed.types) {
            return false;
        }
        let mut walk = regions::types::Walk::runtime();
        let unresolved = self.uses_region(typed, &mut walk, |region| {
            !matches!(region, Region::Static | Region::Erased)
        });
        !unresolved && !walk.exhausted
    }

    pub(in crate::names::types) fn has_proof_inputs(
        self,
        typed: &TypedCrate,
        proof: &regions::Proof,
    ) -> bool {
        if !self.has_concrete_inputs(&typed.types) {
            return false;
        }
        let mut walk = regions::types::Walk::runtime();
        let unresolved =
            self.uses_region(typed, &mut walk, |region| proof.resolve(region).is_none());
        !unresolved && !walk.exhausted
    }

    pub(in crate::names::types) fn contains_projection(self, types: &Types) -> bool {
        types.contains_projection(self.subject)
            || types
                .arguments
                .get(self.arguments)
                .iter()
                .any(|&arg| matches!(arg, Argument::Type(ty) if ty.may_contain_projection(types)))
    }

    pub(in crate::names::types) fn has_regions(self, types: &Types) -> bool {
        self.lifetimes != List::EMPTY
            || types.has_regions(self.subject)
            || types
                .arguments
                .get(self.arguments)
                .iter()
                .any(|&arg| matches!(arg, Argument::Type(ty) if ty.may_have_regions(types)))
    }

    pub(in crate::names::types) fn has_closed_regions(self, types: &Types) -> bool {
        !types.has_regions(self.subject)
            && types
                .region_lists
                .get(self.lifetimes)
                .iter()
                .all(|&region| region == Region::Static)
            && !types
                .arguments
                .get(self.arguments)
                .iter()
                .any(|arg| matches!(arg, Argument::Type(ty) if ty.may_have_regions(types)))
    }

    pub(in crate::names::types) fn uses_outer_lifetimes(
        self,
        typed: &TypedCrate,
        walk: &mut regions::types::Walk,
    ) -> bool {
        self.uses_lifetime_frame(typed, walk, 0)
    }

    pub(in crate::names::types) fn uses_lifetime_frame(
        self,
        typed: &TypedCrate,
        walk: &mut regions::types::Walk,
        frame: u32,
    ) -> bool {
        self.uses_region(
            typed,
            walk,
            |region| matches!(region, Region::Bound { depth, .. } if depth == frame),
        )
    }

    fn uses_region(
        self,
        crate_data: &TypedCrate,
        walk: &mut regions::types::Walk,
        matches: impl Fn(Region) -> bool + Copy,
    ) -> bool {
        let types = &crate_data.types;
        types
            .region_lists
            .get(self.lifetimes)
            .iter()
            .copied()
            .any(matches)
            || std::iter::once(self.subject)
                .chain(
                    types
                        .arguments
                        .get(self.arguments)
                        .iter()
                        .filter_map(|&arg| match arg {
                            Argument::Type(ty) => ty.concrete(),
                            Argument::Const(_) => None,
                        }),
                )
                .any(|ty| {
                    types.has_regions(ty)
                        && walk
                            .summary(crate_data, ty)
                            .free
                            .iter()
                            .copied()
                            .any(matches)
                })
    }

    pub(in crate::names::types) fn substitute_regions(
        self,
        types: &mut Types,
        substitute: &mut regions::substitute::Substituter,
        env: &regions::substitute::Substitution<'_>,
    ) -> Self {
        substitute.application(types, self, &|region, depth| env.region(region, depth))
    }
}

#[derive(Clone, Copy)]
pub(in crate::names::types) struct Implementation {
    pub(in crate::names::types) owner: DefId,
    pub(in crate::names::types) application: Application,
    pub(in crate::names::types) methods: (u32, u32),
    pub(in crate::names::types) universals: u32,
}

#[derive(Clone, Copy)]
pub(in crate::names::types) struct Dispatch {
    pub(in crate::names::types) declaration: DefId,
    pub(in crate::names::types) selected: DefId,
}

impl TraitTable {
    pub(in crate::names::types) fn results(
        &self,
    ) -> std::result::Result<&results::AssociatedResults, Missing> {
        self.results
            .as_deref()
            .ok_or(Missing("associated type table"))
    }

    pub(in crate::names::types) fn results_mut(
        &mut self,
    ) -> std::result::Result<&mut results::AssociatedResults, Missing> {
        self.results
            .as_deref_mut()
            .ok_or(Missing("associated type table"))
    }

    fn families_mut(&mut self) -> FactResult<&mut families::Families> {
        self.results_mut()?
            .families
            .as_deref_mut()
            .ok_or(Missing("associated type families"))
    }

    pub(in crate::names::types) fn constants(
        &self,
    ) -> std::result::Result<&constants::AssociatedConstants, Missing> {
        self.constants
            .as_deref()
            .ok_or(Missing("associated constant table"))
    }

    pub(in crate::names::types) fn constants_mut(
        &mut self,
    ) -> std::result::Result<&mut constants::AssociatedConstants, Missing> {
        self.constants
            .as_deref_mut()
            .ok_or(Missing("associated constant table"))
    }

    pub(super) fn has_nominal_impl(&self, definition: DefId, head: DefId) -> bool {
        self.candidates
            .contains_key(&(definition, selection::Head::Nominal(head)))
            || self
                .candidates
                .contains_key(&(definition, selection::Head::Parameter))
    }

    pub(in crate::names::types) fn inherited_callable_quantifiers(
        &self,
        owner: DefId,
    ) -> &[regions::quantified::Id] {
        self.inherited_callable_quantifiers
            .as_deref()
            .and_then(|parents| parents.get(&owner))
            .map_or(&[], Box::as_ref)
    }

    pub(in crate::names::types) fn is_auto(&self, definition: DefId) -> bool {
        self.schemas
            .get(&definition)
            .is_some_and(|schema| schema.auto)
    }

    pub(super) fn has_exact_header(&self, application: Application) -> bool {
        self.by_application.contains_key(&application)
    }

    pub(in crate::names::types) fn dispatched_method(
        &self,
        implementation: Implementation,
        declaration: DefId,
    ) -> FactResult<DefId> {
        self.written_dispatch(implementation, declaration)
            .ok_or(Missing("selected method"))
    }

    fn written_dispatch(
        &self,
        implementation: Implementation,
        declaration: DefId,
    ) -> Option<DefId> {
        let choices =
            &self.methods[implementation.methods.0 as usize..implementation.methods.1 as usize];
        let index = choices
            .binary_search_by_key(&declaration, |method| method.declaration)
            .ok()?;
        Some(choices[index].selected)
    }
}

#[derive(Default)]
pub(in crate::names::types) struct TraitTable {
    pub(in crate::names::types) diagnostics:
        Option<Box<HashMap<DefId, crate::names::types::attributes::TraitDiagnostic>>>,
    pub(in crate::names::types) specialization: Option<Box<Specializations>>,
    pub(in crate::names::types) const_qualifications: Option<Box<ConstQualifications>>,
    pub(in crate::names::types) results: Option<Box<results::AssociatedResults>>,
    pub(in crate::names::types) constants: Option<Box<constants::AssociatedConstants>>,
    pub(in crate::names::types) inferred_impl_parameters: Option<Box<HashMap<DefId, Box<[u32]>>>>,
    pub(in crate::names::types) schemas: HashMap<DefId, Schema>,
    auto_trait_cache: Option<Box<proof::auto_traits::StructuralProofs>>,
    pub(in crate::names::types) object_interfaces: Option<Box<HashMap<DefId, object::Interface>>>,
    pub(super) headers: Vec<(DefId, Application, u32)>,
    pub(in crate::names::types) supertraits: HashMap<DefId, Vec<(Site, Application)>>,
    supertrait_result_arguments: Option<Box<HashSet<DefId>>>,
    pub(in crate::names::types) trait_parameter_bounds:
        Option<Box<HashMap<DefId, std::ops::Range<usize>>>>,
    pub(in crate::names::types) elaborated: HashMap<DefId, Vec<(Site, Predicate)>>,
    pub(in crate::names::types) inherited_callable_quantifiers:
        Option<Box<HashMap<DefId, Box<[regions::quantified::Id]>>>>,
    pub(in crate::names::types) conformed_lifetimes: Option<Box<HashMap<(DefId, usize), List>>>,
    pub(in crate::names::types) normalized_predicates:
        Option<Box<HashMap<(DefId, usize), Predicate>>>,
    pub(in crate::names::types) identities: HashMap<DefId, Application>,
    pub(in crate::names::types) method_traits: HashMap<DefId, (DefId, DefId)>,
    library_methods: HashMap<DefId, Vec<(DefId, u32)>>,
    pub(in crate::names::types) method_names: HashMap<(DefId, NameId), DefId>,
    pub(in crate::names::types) uses: Vec<(Site, DefId, List, List)>,
    pub(in crate::names::types) dispatch_uses: Vec<(Site, DefId, List, List)>,
    pub(in crate::names::types) paths: Vec<(Site, DefId, DefId, Option<Site>, bool, bool)>,
    pub(in crate::names::types) dot_methods: HashMap<Site, (DefId, bool)>,
    pub(in crate::names::types) implementations: Vec<Implementation>,
    pub(in crate::names::types) methods: Vec<Dispatch>,
    candidates: HashMap<(DefId, selection::Head), Vec<u32>>,
    open_candidates: HashMap<(DefId, selection::Head), Vec<u32>>,
    argument_candidates: Option<Box<selection::ArgumentCandidates>>,
    callable_headers: HashMap<TypeId, selection::Head>,
    indirect_self_bounds: Option<Box<HashSet<Site>>>,
    supertrait_predicates: Option<Box<HashSet<(DefId, usize)>>>,
    // Trait work charged to the open item, or to the crate between items.
    work: usize,
    // Whether an item's budget is open. Checks it demands share that budget.
    item_work: bool,
    projection_preview_depth: u8,
    pub(super) active_premise_normalizations: Vec<DefId>,
    // A present key without an index is an exact header collision.
    by_application: HashMap<Application, Option<NonZeroU32>>,
    reservations: Option<Box<HashMap<(DefId, selection::Head), selection::Indices>>>,
    exact_overlap: Option<DefId>,
    coherent: bool,
    pub(in crate::names::types) by_subject: HashMap<(DefId, TypeId), Vec<u32>>,
}

#[derive(Clone, Copy)]
pub(in crate::names::types) struct Schema {
    pub(in crate::names::types) self_def: DefId,
    pub(in crate::names::types) lifetimes: u32,
    pub(in crate::names::types) unsafe_: bool,
    pub(in crate::names::types) auto: bool,
    pub(in crate::names::types) sized_self: bool,
}

#[cfg(test)]
const _: () = assert!(size_of::<Schema>() == 12);

impl Checker<'_> {
    pub(in crate::names::types) fn is_auto_trait(&self, definition: DefId) -> bool {
        self.typed.traits.is_auto(definition) || self.graph.auto_marker(definition).is_some()
    }

    pub(super) fn bound_implies_sized_self(&self, path: Site) -> bool {
        self.resolved_type(path).is_some_and(|def| {
            self.typed
                .traits
                .schemas
                .get(&def)
                .is_some_and(|schema| schema.sized_self)
        })
    }

    pub(super) fn complete_supertrait_default(
        &mut self,
        definition: DefId,
        position: usize,
        member: DefId,
    ) -> Result<()> {
        if self.typed.definitions[member.index()].is_some() {
            return Ok(());
        }
        let declaring = self.typed.types.declaring_trait(member);
        let source = self.graph.def(declaring).source_site()?;
        let ItemKind::Trait { bounds, .. } = self.item(source).kind else {
            unreachable!()
        };
        let required = self.children(source, bounds).any(|bound| {
            let Syntax::Bound(false, None, path, _) = self.syntax(bound) else {
                return false;
            };
            let path = bound.child(path);
            self.resolved_type(path) == Some(definition)
                && self.trait_path_omits_argument(path, position)
        });
        if required {
            // The declaring trait inherits an application that uses this
            // default. Complete the formal result before substituting Self.
            self.require_formal_projection(declaring, member)?;
        }
        Ok(())
    }

    fn trait_path_omits_argument(&self, path: Site, position: usize) -> bool {
        super::generics::split_arguments(self, path).is_ok_and(|(_, supplied)| {
            supplied
                .into_iter()
                .filter(|&site| !matches!(self.syntax(site), Syntax::Constraint(..)))
                .nth(position)
                .is_none()
        })
    }

    pub(super) fn record_indirect_self_bound(&mut self, site: Site) {
        self.typed
            .traits
            .indirect_self_bounds
            .get_or_insert_with(Box::default)
            .insert(site);
    }

    pub(super) fn record_supertrait_origin(&mut self, owner: DefId, count: usize) {
        if count != 0 && self.typed.traits.schemas.contains_key(&owner) {
            self.record_supertrait_predicates(owner, 0..count);
        }
    }

    pub(super) fn record_trait_where_origin(
        &mut self,
        owner: Option<DefId>,
        subject: Site,
        predicate: Predicate,
        added: &[(Site, Predicate)],
        start: usize,
    ) {
        let Some(owner) = owner else {
            return;
        };
        let Some(self_def) = self
            .typed
            .traits
            .schemas
            .get(&owner)
            .map(|schema| schema.self_def)
        else {
            return;
        };
        if !matches!(predicate, Predicate::Type(ty, _)
            if matches!(self.typed.types.get(ty), Shape::Parameter(def, ..) if def == self_def))
        {
            return;
        }
        if self.resolved_type(subject) == Some(self_def) {
            self.record_supertrait_predicates(owner, start..start + added.len());
        } else {
            for &(source, _) in added {
                self.record_indirect_self_bound(source);
            }
        }
    }

    pub(super) fn record_supertrait_predicates(
        &mut self,
        owner: DefId,
        indices: std::ops::Range<usize>,
    ) {
        if !indices.is_empty() {
            let set = self
                .typed
                .traits
                .supertrait_predicates
                .get_or_insert_with(Box::default);
            for index in indices {
                set.insert((owner, index));
            }
        }
    }

    fn indirect_self_bound(&self, site: Site) -> bool {
        self.typed
            .traits
            .indirect_self_bounds
            .as_ref()
            .is_some_and(|bounds| bounds.contains(&site))
    }

    pub(in crate::names::types) fn reserve_trait_subject_shape(
        &mut self,
        implementation: DefId,
        subject: TypeId,
    ) {
        if matches!(self.typed.types.get(subject), Shape::Function { .. }) {
            if !self.typed.traits.callable_headers.contains_key(&subject) {
                let head = self
                    .callable_heads(subject)
                    .map_or(selection::Head::OpenCallable, |heads| heads[0]);
                if head == selection::Head::OpenCallable
                    && self.inspect_generics
                    && self.typed.types.has_regions(subject)
                    && !self.typed.types.has_parameters(subject)
                {
                    regions::substitute::Substituter::default().retain_static_callable_shape(
                        &mut self.typed.types,
                        subject,
                        0,
                    );
                }
                self.typed.traits.callable_headers.insert(subject, head);
            }
            return;
        }
        if !self.listing.semantics {
            return;
        }
        let types = &mut self.typed.types;
        match types.get(subject) {
            Shape::Tuple(fields)
                if self.inspect_generics
                    && types.has_regions(subject)
                    && !types.has_parameters(subject)
                    && types
                        .lists
                        .get(fields)
                        .iter()
                        .any(|&field| matches!(types.get(field), Shape::Function { .. })) =>
            {
                regions::substitute::Substituter::default()
                    .retain_static_callable_shape(types, subject, 0);
            }
            Shape::Reference(mutable, _, referent)
                if selection::Head::rigid_referent(types, referent) =>
            {
                types.intern(Shape::Reference(mutable, Region::Static, referent));
            }
            Shape::Aggregate(def, index, lifetimes, List::EMPTY)
                if lifetimes != List::EMPTY
                    && (!self.inspect_traits || self.generics.range(implementation).is_empty()) =>
            {
                // A header with open type or const inputs has no closed
                // application to publish before a demand supplies them.
                let regions = vec![Region::Static; types.region_lists.get(lifetimes).len()];
                types.aggregate(def, index, &regions);
            }
            Shape::Aggregate(_, _, _, arguments)
                if self.inspect_traits
                    && arguments != List::EMPTY
                    && types.has_regions(subject)
                    && !types.has_parameters(subject)
                    && !types.contains_projection(subject) =>
            {
                let mut substitute = regions::substitute::Substituter::default();
                if self.inspect_generics && Self::has_callable_arguments(types, arguments) {
                    substitute.retain_static_callable_shape(types, subject, 0);
                } else {
                    proof::retain_condition_shape(types, &mut substitute, subject);
                }
            }
            _ => {}
        }
    }

    fn has_callable_arguments(types: &Types, arguments: List) -> bool {
        types.arguments.get(arguments).iter().any(|&argument| {
            matches!(argument, Argument::Type(ty) if ty.concrete().is_some_and(|ty| {
                matches!(types.get(ty), Shape::Function { binders: 1.., .. })
            }))
        })
    }

    fn trait_self_bounds(&self, def: DefId, source: Site, item: &Item) -> Vec<Site> {
        let (ItemKind::Trait { bounds, .. } | ItemKind::TraitAlias(bounds)) = item.kind else {
            unreachable!()
        };
        let mut selected: Vec<_> = self.children(source, bounds).collect();
        for clause in self.children(source, item.where_clause) {
            if let Syntax::Where(None, subject, bounds) = self.syntax(clause)
                && self.references.get(&clause.child(subject)) == Some(&def)
            {
                selected.extend(self.children(clause, bounds));
            }
        }
        selected
    }

    pub(super) fn propagate_sized_self(
        &mut self,
        owners: &[receivers::Owner],
        aliases: &[(DefId, DefId)],
    ) -> FactResult<()> {
        use crate::names::source_bindings::Role;
        let Some(sized) = self.graph.role(Role::Sized) else {
            return Ok(());
        };
        let traits = owners.iter().filter_map(|owner| match owner.kind {
            receivers::OwnerKind::Trait(def) => Some((def, owner.self_def)),
            _ => None,
        });
        // Reverse only the written Self edges. Propagate the property once,
        // before signatures can form storage types such as slices of Self.
        let mut dependents = HashMap::<DefId, Vec<DefId>>::default();
        let mut proven = HashSet::from_iter([sized]);
        let mut work = Vec::from([sized]);
        for (def, self_def) in traits.chain(aliases.iter().copied()) {
            let source = self
                .graph
                .def(def)
                .site
                .ok_or(Missing("trait declaration site"))?;
            for bound in self.trait_self_bounds(self_def, source, self.item(source)) {
                let Syntax::Bound(false, _, path, _) = self.syntax(bound) else {
                    continue;
                };
                let Some(parent) = self.resolved_type(bound.child(path)) else {
                    continue;
                };
                dependents.entry(parent).or_default().push(def);
                if self
                    .typed
                    .traits
                    .schemas
                    .get(&parent)
                    .is_some_and(|schema| schema.sized_self)
                    && proven.insert(parent)
                {
                    work.push(parent);
                }
            }
        }
        while let Some(def) = work.pop() {
            if let Some(schema) = self.typed.traits.schemas.get_mut(&def) {
                schema.sized_self = true;
            }
            if let Some(children) = dependents.remove(&def) {
                work.extend(children.into_iter().filter(|&child| proven.insert(child)));
            }
        }
        Ok(())
    }

    pub(super) fn trait_self_type(
        &mut self,
        definition: DefId,
        def: DefId,
        source: Site,
        item: &Item,
    ) -> Result<TypeId> {
        use super::generics::{CLONE, COPY, SIZED, SOURCE_COPY};

        let selected = self.trait_self_bounds(def, source, item);
        let (relaxed, flags) = self.parameter_capabilities(selected.iter().copied(), false)?;
        if relaxed {
            let bound = selected
                .into_iter()
                .find(|&bound| matches!(self.syntax(bound), Syntax::Bound(true, ..)))
                .ok_or(Missing("syntax node"))?;
            return Err(self.error(
                bound,
                "relaxed Sized bounds require a declared type parameter",
            ));
        }

        let types = &mut self.typed.types;
        types.parameter_origins.insert(def, (def, 0));
        Ok(types.parameter(
            def,
            flags & (SIZED | COPY | SOURCE_COPY) != 0
                || self
                    .typed
                    .traits
                    .schemas
                    .get(&definition)
                    .is_some_and(|schema| schema.sized_self),
            flags & (COPY | SOURCE_COPY) != 0,
            flags & CLONE != 0,
        ))
    }

    pub(in crate::names::types) fn record_trait_identity(
        &mut self,
        definition: DefId,
        subject: TypeId,
        binders: u32,
    ) -> FactResult<()> {
        let args = self.rigid_arguments(definition)?;
        let lifetimes: Vec<_> = (0..binders)
            .map(|index| Region::Bound { depth: 0, index })
            .collect();
        let types = &mut self.typed.types;
        self.typed.traits.identities.insert(
            definition,
            Application {
                definition,
                subject,
                lifetimes: types.region_lists.intern(&lifetimes),
                arguments: types.arguments.intern(&args),
            },
        );
        Ok(())
    }

    pub(super) fn trait_supertraits(
        &mut self,
        owner: DefId,
        self_type: TypeId,
        source: Site,
        item: &Item,
    ) -> Result<Vec<(Site, Predicate)>> {
        let ItemKind::Trait { bounds, .. } = item.kind else {
            unreachable!()
        };
        let mut builtins = Vec::new();
        let mut traits = Vec::new();
        let mut binder = self.nominal_binder(source, item.generics)?;
        binder.mode = LifetimeMode::Output;
        let mut terms = Terms::default();
        let mut facts = Vec::new();
        let mut lower = Annotation::new(self, &mut terms, &mut facts, None, None);
        lower.frames.push(binder);
        lower.projection_owner = Some(owner);
        let bounds: Vec<_> = lower.checker.children(source, bounds).collect();
        for bound in bounds {
            if let Syntax::Bound(false, Some(binders), path, _) = lower.checker.syntax(bound)
                && lower.advanced_bounds()
            {
                lower.lower_quantified_bound(
                    source,
                    (bound, path),
                    binders,
                    Predicate::Type(self_type, Region::Static),
                    (false, false),
                    None,
                )?;
                builtins.append(&mut lower.predicates);
                continue;
            }
            let Syntax::Bound(false, None, path, constant) = lower.checker.syntax(bound) else {
                return Err(lower
                    .checker
                    .error(bound, "unsupported trait supertrait bound"));
            };
            let path = bound.child(path);
            if lower.checker.resolved_type(path).is_some_and(|def| {
                lower.checker.graph.def(def).kind == super::super::super::Kind::TraitAlias
            }) {
                return Err(lower
                    .checker
                    .error(path, "trait alias clauses require a closed canonical graph"));
            }
            if let Some(def) = lower.checker.resolved_type(path)
                && lower.checker.trait_bound_identity(def)
            {
                // A source Fn bound has a single tuple parameter and an
                // Output equation, including when it is a supertrait.
                if lower.advanced_bounds()
                    && let Some(output) = lower.source_call_bound_output(path, def)
                {
                    lower.lower_call_trait_bound(
                        (bound, path),
                        self_type,
                        (def, Some(output)),
                        None,
                        false,
                    )?;
                    for (site, predicate) in lower.predicates.drain(..) {
                        if let Predicate::Trait(goal) = predicate {
                            lower.checker.record_const_bound(
                                Some(owner),
                                site,
                                constant,
                                goal,
                                true,
                            )?;
                            traits.push((site, goal));
                        } else {
                            builtins.push((site, predicate));
                        }
                    }
                    continue;
                }
                let (goal, constraints) =
                    lower.trait_application_and_constraints(path, self_type, def)?;
                traits.push((bound, goal));
                lower
                    .checker
                    .record_const_bound(Some(owner), bound, constant, goal, true)?;
                lower.lower_trait_constraints(constraints, goal)?;
                builtins.append(&mut lower.predicates);
            } else if is_lifetime(lower.checker, path) {
                let region = lower.lifetime(path, Some(path))?;
                builtins.push((bound, Predicate::Type(self_type, region)));
            } else {
                lower.check_capability_bound(
                    bound,
                    path,
                    Predicate::Type(self_type, Region::Static),
                )?;
                builtins.append(&mut lower.predicates);
            }
        }
        if self.inspect_source_types() {
            self.publish_type_facts(&mut facts)?;
        }
        self.record_supertraits(owner, self_type, traits)?;
        Ok(builtins)
    }

    pub(in crate::names::types) fn record_supertraits(
        &mut self,
        owner: DefId,
        self_type: TypeId,
        traits: Vec<(Site, Application)>,
    ) -> FactResult<()> {
        if traits.is_empty() {
            return Ok(());
        }
        if self.inspect_generics {
            let types = &self.typed.types;
            for &(_, parent) in &traits {
                for &argument in types.arguments.get(parent.arguments) {
                    if let Argument::Type(ty) = argument
                        && let Shape::Projection(member, subject, List::EMPTY, List::EMPTY) =
                            types.get(ty.concrete().ok_or(Missing("concrete trait argument"))?)
                        && subject == self_type
                        && types.declaring_trait(member) == owner
                    {
                        self.typed
                            .traits
                            .supertrait_result_arguments
                            .get_or_insert_with(Box::default)
                            .insert(member);
                    }
                }
            }
        }
        self.typed.traits.supertraits.insert(owner, traits);
        Ok(())
    }

    pub(super) fn check_trait_member(
        &self,
        source: Site,
        item: &Item,
        receiver: Option<(Site, Site, InputType)>,
    ) -> Result<()> {
        let ItemKind::Function {
            ref qualifiers,
            parameters,
            body,
            ..
        } = item.kind
        else {
            unreachable!()
        };
        if !matches!(item.visibility, Visibility::Private) || qualifiers.is_safe() {
            return Err(self.error(
                source,
                "trait methods require inherited visibility and cannot be explicitly safe",
            ));
        }
        if qualifiers.constant {
            return Err(self.error(source, "trait methods cannot be const"));
        }
        if body.is_some() {
            return Ok(());
        }
        for parameter in self
            .children(source, parameters)
            .filter_map(|site| self.graph.unwrapped(site))
        {
            let Syntax::Parameter(pattern, _) = self.syntax(parameter) else {
                continue;
            };
            if let Some((_, binding, _)) = receiver.filter(|&(site, ..)| site == parameter) {
                if matches!(self.syntax(binding), Syntax::Binding { mutable: true, .. }) {
                    return Err(self.error(
                        parameter,
                        "required trait receivers cannot have mutable bindings",
                    ));
                }
                continue;
            }
            if !matches!(
                self.syntax(parameter.child(pattern)),
                Syntax::Binding {
                    mutable: false,
                    by_ref: false,
                    subpattern: None,
                    ..
                } | Syntax::Wildcard
            ) {
                return Err(self.error(
                    parameter,
                    "required trait parameters must be identifiers or wildcards",
                ));
            }
        }
        Ok(())
    }

    pub(super) fn check_implementation_member(&self, source: Site, item: &Item) -> Result<()> {
        let ItemKind::Function {
            ref qualifiers,
            body,
            ..
        } = item.kind
        else {
            unreachable!();
        };
        if !matches!(item.visibility, Visibility::Private)
            || body.is_none()
            || qualifiers.is_safe()
            || qualifiers.constant
            || !self.rust_abi(source, qualifiers)
                && !matches!(
                    super::super::linkage::callable_convention(
                        self.graph,
                        source,
                        qualifiers.abi()
                    ),
                    Some(Abi::RustCall | Abi::Unadjusted)
                )
        {
            return Err(self.error(
                source,
                "trait implementation methods require inherited visibility, a body, and supported function qualifiers",
            ));
        }
        Ok(())
    }

    pub(super) fn prepare_trait_impl(
        &mut self,
        (trait_def, owner): (DefId, DefId),
        site: Site,
        item: &Item,
        target: TypeId,
        binder: &mut Binder,
        inputs: &mut Vec<TypeId>,
    ) -> Result<Application> {
        let ItemKind::Impl {
            trait_path: Some(path),
            unsafe_,
            negative,
            items,
            ..
        } = item.kind
        else {
            unreachable!()
        };
        if self
            .graph
            .policy_flag(trait_def, crate::names::api_policy::DENY_IMPL)
        {
            return Err(self.error(
                site,
                "explicit implementation is prohibited by its source trait declaration",
            ));
        }
        if !self.graph.allows_trait_implementation(trait_def, owner) {
            return Err(self.error(
                site,
                "trait cannot be implemented outside its declared implementation scope",
            ));
        }
        self.check_specialization_trait_request(site, trait_def)?;
        if self
            .graph
            .policy_flag(owner, crate::names::api_policy::CONST_IMPL)
        {
            if !self
                .graph
                .policy_flag(trait_def, crate::names::api_policy::CONST_TRAIT)
            {
                return Err(self.error(site, "const implementation requires a const trait"));
            }
            self.graph
                .check_const_trait_stability(owner, trait_def, site)?;
        }
        if let Some(marker) = self
            .graph
            .auto_marker(trait_def)
            .filter(|_| self.graph.def(trait_def).kind == crate::names::Kind::BuiltinTrait)
        {
            if negative {
                return Err(self.error(
                    site,
                    "negative trait implementations require trait coherence",
                ));
            }
            if marker.unsafe_() != unsafe_ {
                return Err(self.error(
                    site,
                    "trait and implementation safety declarations disagree",
                ));
            }
            if !matches!(self.typed.types.get(target), Shape::Aggregate(def, ..)
                if self.graph.def(def).site.is_some())
            {
                return Err(self.error(
                    site,
                    "auto trait implementations require a local nominal type",
                ));
            }
            if self.children(site, items).any(|member| self.active(member)) {
                return Err(self.error(
                    site,
                    "auto or negative trait implementations cannot declare members",
                ));
            }
            let mut terms = Terms::default();
            let mut facts = Vec::new();
            let mut lower = Annotation::new(self, &mut terms, &mut facts, None, None);
            return lower.trait_application(site.child(path), target, trait_def);
        }
        let Some(schema) = self.typed.traits.schemas.get(&trait_def).copied() else {
            let message = if self.for_lowir || self.inspect_traits {
                "implementation requires a trait declaration"
            } else {
                "implementation requires a user trait"
            };
            return Err(self.error(site.child(path), message));
        };
        if negative {
            if !self.graph.requests_feature("negative_impls") {
                return Err(self.error(
                    site,
                    "negative trait implementations require trait coherence",
                ));
            }
            if unsafe_ || self.children(site, items).any(|member| self.active(member)) {
                return Err(self.error(
                    site,
                    "negative trait implementations cannot be unsafe or declare members",
                ));
            }
        } else if schema.unsafe_ != unsafe_ {
            return Err(self.error(
                site,
                "trait and implementation safety declarations disagree",
            ));
        }
        if schema.auto
            && matches!(self.typed.types.get(target), Shape::Parameter(..))
            && !self.typed.types.sized(target)
        {
            return Err(self.error(
                site,
                "an auto trait cannot be implemented for an unsized type parameter",
            ));
        }
        let mut terms = Terms::default();
        let mut facts = Vec::new();
        let mut lower = Annotation::new(self, &mut terms, &mut facts, None, None);
        binder.mode = LifetimeMode::ImplHeader;
        lower.frames.push(std::mem::take(binder));
        lower.projection_owner = Some(owner);
        lower.projections.impl_header = true;
        let (goal, constraints) =
            lower.trait_application_and_constraints(site.child(path), target, trait_def)?;
        if let Some(&constraint) = constraints.first() {
            return Err(lower
                .checker
                .error(constraint, "associated constraints require a trait bound"));
        }
        *binder = lower.frames.pop().ok_or(Missing("active frame"))?;
        self.publish_type_facts(&mut facts)?;
        let types = &mut self.typed.types;
        let mut substitute = regions::substitute::Substituter::default();
        for index in 0..types.arguments.get(goal.arguments).len() {
            if let Argument::Type(ty) = types.arguments.get(goal.arguments)[index] {
                let ty = ty.resolved_type()?;
                if types.has_regions(ty) {
                    inputs.push(ty);
                    if self.inspect_generics
                        && !types.has_parameters(ty)
                        && !types.contains_projection(ty)
                    {
                        substitute.retain_static_callable_shape(types, ty, binder.next);
                    }
                }
            }
        }
        Ok(goal)
    }

    pub(super) fn complete_trait_members(&mut self, inventory: &Inventory) -> Result<()> {
        if self.typed.traits.implementations.is_empty() {
            return self.check_supertrait_cycles(inventory);
        }
        let mut members = HashMap::<DefId, Members>::default();
        for &member in &inventory.members {
            if self.graph.def(member.def).kind != crate::names::Kind::Function {
                continue;
            }
            let owner = inventory.owners[member.owner as usize];
            let key = match owner.kind {
                OwnerKind::Trait(def) => def,
                OwnerKind::TraitImpl(def) if Some(def) != self.graph.language_drop => {
                    owner.self_def
                }
                _ => continue,
            };
            let entry = members.entry(key).or_default();
            entry.ordered.push(member);
            entry
                .by_name
                .insert(self.graph.def(member.def).name, member);
        }
        self.check_supertrait_cycles(inventory)?;
        let empty = Members::default();
        for index in 0..self.typed.traits.implementations.len() {
            let Implementation {
                owner,
                application: goal,
                ..
            } = self.typed.traits.implementations[index];
            let Some(site) = self.graph.def(owner).site else {
                continue;
            };
            if self
                .graph
                .policy_flag(owner, crate::names::api_policy::NEGATIVE)
            {
                continue;
            }
            let implementation = members.get(&owner).unwrap_or(&empty);
            let declarations = members.get(&goal.definition).unwrap_or(&empty);
            let library = self
                .typed
                .traits
                .library_methods
                .get(&goal.definition)
                .map_or(&[][..], Vec::as_slice);
            for member in &implementation.ordered {
                let name = self.graph.def(member.def).name;
                self.check_default_specialization(member.def)?;
                let declared = if library.is_empty() {
                    declarations.by_name.contains_key(&name)
                } else {
                    self.typed
                        .traits
                        .method_names
                        .contains_key(&(goal.definition, name))
                };
                if !declared {
                    return Err(self.error(
                        self.graph.def(member.def).source_site()?,
                        "implementation method is not a member of the trait",
                    ));
                }
            }
            let start = u32::try_from(self.typed.traits.methods.len())?;
            let methods = declarations
                .ordered
                .iter()
                .map(|member| (member.def, member.receiver.map(|(_, depth)| depth)))
                .chain(library.iter().map(|&(method, depth)| (method, Some(depth))));
            for (declaration, depth) in methods {
                let name = self.graph.def(declaration).name;
                let inherited = self.inherited_method(goal, owner, declaration, &members);
                let selected = if let Some(method) = implementation.by_name.get(&name) {
                    if self
                        .graph
                        .policy_flag(declaration, crate::names::api_policy::FINAL)
                    {
                        return Err(self.error(
                            self.graph.def(method.def).source_site()?,
                            "cannot override final trait method",
                        ));
                    }
                    if inherited.is_some_and(|(_, overridable)| !overridable) {
                        return Err(self.error(
                            self.graph.def(method.def).source_site()?,
                            "cannot specialize a final implementation method",
                        ));
                    }
                    let actual = method.receiver.map(|(_, depth)| depth);
                    if depth != actual {
                        let message = if depth.is_some() == actual.is_some() {
                            "implementation method receiver does not match its declaration"
                        } else {
                            "implementation method receiver presence disagrees with trait"
                        };
                        return Err(self.error(self.graph.def(method.def).source_site()?, message));
                    }
                    method.def
                } else if let Some((inherited, _)) = inherited {
                    inherited
                } else {
                    let generated_default = self
                        .graph
                        .comparison
                        .as_ref()
                        .and_then(|header| header.method_kind(declaration))
                        .is_some_and(|method| !method.required());
                    if !generated_default
                        && !self.graph.has_metadata_body(declaration)
                        && !self.graph.def(declaration).site.is_some_and(|source| {
                            matches!(
                                self.item(source).kind,
                                ItemKind::Function { body: Some(_), .. }
                            )
                        })
                    {
                        return Err(
                            self.error(site, "implementation is missing a required trait method")
                        );
                    }
                    declaration
                };
                self.typed.traits.methods.push(Dispatch {
                    declaration,
                    selected,
                });
            }
            let end = u32::try_from(self.typed.traits.methods.len())?;
            self.typed.traits.implementations[index].methods = (start, end);
        }
        Ok(())
    }

    pub(super) fn register_trait_headers(&mut self) -> Result<()> {
        for (owner, goal, universals) in std::mem::take(&mut self.typed.traits.headers) {
            self.register_trait_header(owner, goal, universals)?;
        }
        Ok(())
    }

    pub(super) fn register_trait_header(
        &mut self,
        owner: DefId,
        goal: Application,
        universals: u32,
    ) -> Result<()> {
        let site = self.graph.def(owner).source_site()?;
        if let Some(at) = self.graph.unstable_api_annotation(owner) {
            self.lint_unstable_impl_header(site, goal, at)?;
        }
        if self.metadata_work.is_some() {
            self.demand_imported_impl_peers(site, goal.definition, goal.subject)?;
        }
        self.index_trait_header(owner, goal, universals, site)
    }

    pub(in crate::names::types) fn index_trait_header(
        &mut self,
        owner: DefId,
        goal: Application,
        universals: u32,
        site: Site,
    ) -> Result<()> {
        let index = u32::try_from(self.typed.traits.implementations.len())?;
        let head = selection::Head::implementation(&self.typed.types, goal.subject);
        let reserved = self
            .graph
            .policy_flag(owner, crate::names::api_policy::RESERVATION_IMPL);
        if reserved {
            use std::collections::hash_map::Entry;
            let buckets = self
                .typed
                .traits
                .reservations
                .get_or_insert_with(Box::default);
            match buckets.entry((goal.definition, head)) {
                Entry::Vacant(entry) => {
                    entry.insert(selection::Indices::One(index));
                }
                Entry::Occupied(mut entry) => entry.get_mut().push(index),
            }
        } else {
            self.index_selectable_trait_header(owner, goal, (universals, index, head), site)?;
        }
        self.typed.traits.implementations.push(Implementation {
            owner,
            application: goal,
            methods: (0, 0),
            universals,
        });
        if let Some(results) = &mut self.typed.traits.results {
            results.register_impl(owner, goal, (!reserved).then_some(index));
            if !reserved && let Shape::Projection(member, ..) = self.typed.types.get(goal.subject) {
                results.projected_headers.insert((member, goal.definition));
            }
        }
        if let Some(constants) = &mut self.typed.traits.constants {
            constants.register_header(owner, index);
        }
        Ok(())
    }

    fn index_selectable_trait_header(
        &mut self,
        owner: DefId,
        goal: Application,
        (universals, index, head): (u32, u32, selection::Head),
        site: Site,
    ) -> Result<()> {
        use std::collections::hash_map::Entry;

        if self.is_auto_trait(goal.definition) {
            self.index_auto_trait_header(goal.definition, goal.subject);
        }

        let traits = &mut self.typed.traits;
        match traits.by_application.entry(goal) {
            Entry::Vacant(entry) => {
                entry.insert(NonZeroU32::new(index + 1));
            }
            Entry::Occupied(mut entry) => {
                if self.header_readiness.is_none() {
                    return Err(self.error(site, OVERLAP));
                }
                if let Some(first) = entry.insert(None) {
                    let first_owner = traits.implementations[first.get() as usize - 1].owner;
                    let later = owner.max(first_owner);
                    traits.exact_overlap =
                        Some(traits.exact_overlap.map_or(later, |old| old.min(later)));
                }
            }
        }
        let alternate = match self.typed.types.get(goal.subject) {
            Shape::Reference(mutable, _, referent) => Some(selection::Head::reference_header(
                &self.typed.types,
                mutable,
                referent,
            )),
            Shape::Function { .. } => self
                .typed
                .traits
                .callable_headers
                .get(&goal.subject)
                .copied(),
            _ => None,
        };
        let open = universals != 0 || self.parameterized(owner) || !self.closed_trait(goal);
        for head in std::iter::once(head).chain(alternate) {
            self.typed
                .traits
                .candidates
                .entry((goal.definition, head))
                .or_default()
                .push(index);
            if let Some(candidates) = &mut self.typed.traits.argument_candidates {
                candidates.insert(
                    &self.typed.types,
                    ((goal.definition, head), open),
                    goal,
                    index,
                );
            }
            if open {
                self.typed
                    .traits
                    .open_candidates
                    .entry((goal.definition, head))
                    .or_default()
                    .push(index);
            }
        }
        self.typed
            .traits
            .by_subject
            .entry((goal.definition, goal.subject))
            .or_default()
            .push(index);
        Ok(())
    }

    fn check_negative_auto_impl(
        &mut self,
        source: Site,
        implementation: Implementation,
        assumptions: &mut Assumptions,
        (trait_proof, terms, proof): (&mut TraitProof, &mut Terms, &mut regions::Proof),
    ) -> Result<()> {
        let goal = implementation.application;
        // Negative auto impls must cover the whole nominal type.
        if self
            .schema_slots(implementation.owner, goal.subject)
            .is_err()
        {
            return Err(self.error(source, "negative auto impl cannot specialize its target"));
        }
        // Establish the impl requirements using only the nominal
        // type's premises. A built-in or implied bound need not
        // appear verbatim in the nominal declaration.
        let declared: Vec<_> = self
            .nominal_requirements(source, goal.subject, true)?
            .into_iter()
            .map(|bound| (source, bound))
            .collect();
        assumptions.clear();
        assumptions.extend_predicates(self, source, &declared)?;
        proof.start(implementation.universals, 0, &[]);
        for &(site, predicate) in &assumptions.implied {
            proof.predicate(&self.typed, predicate, true, site);
        }
        for (site, bound) in self.owner_predicates(implementation.owner).to_vec() {
            if matches!(
                bound,
                Predicate::Trait(_) | Predicate::ProjectionEq(..) | Predicate::ForAll(_)
            ) && !trait_proof.prove_type_requirement(
                self,
                site,
                terms,
                assumptions,
                bound,
                proof,
            )? {
                return Err(self.error(site, "negative auto impl adds a trait requirement"));
            }
        }
        Ok(())
    }

    fn check_impl_subject(
        &mut self,
        (source, target): (Site, Site),
        implementation: Implementation,
        nested: &mut super::generics::NominalApplications,
        assumptions: &Assumptions,
        (proof, trait_proof, terms): (&mut regions::Proof, &mut TraitProof, &mut Terms),
    ) -> Result<()> {
        let goal = implementation.application;
        let mut nominal_input = false;
        if let Some(&inputs) = self
            .typed
            .associated
            .header_inputs
            .get(&implementation.owner)
        {
            proof.assume_input_formation(&self.typed, inputs, source);
            nominal_input = (self.graph.has_source_sysroot()
                || self.typed.nominal_parameter_outlives(goal.subject))
                && self.typed.types.lists.get(inputs).contains(&goal.subject);
        }
        if self.generics.has_nominal_requirements() {
            nested.start([goal.subject]);
            if matches!(self.typed.types.get(goal.subject), Shape::Aggregate(..)) {
                // The owner itself has special implied outlives rules below.
                nested.next(&self.typed.types);
            }
            self.require_header_nominals(target, nested, assumptions, (proof, trait_proof, terms))?;
        }
        let required = self.nominal_requirements(target, goal.subject, false)?;
        proof.well_formed(&self.typed, goal.subject, false, target);
        for predicate in required {
            if matches!(
                predicate,
                Predicate::Trait(_) | Predicate::ProjectionEq(..) | Predicate::ForAll(_)
            ) {
                if !trait_proof.prove_type_requirement(
                    self,
                    source,
                    terms,
                    assumptions,
                    predicate,
                    proof,
                )? {
                    return Err(self.error(
                        source,
                        "nominal type argument must implement its declared trait",
                    ));
                }
            } else {
                // A nominal receiver carries its declared outlives
                // bounds. Use the written input rather than inferring
                // premises from a projection selected during formation.
                let implied = nominal_input
                    && matches!(predicate, Predicate::Type(..) | Predicate::Region(..));
                proof.predicate(&self.typed, predicate, implied, source);
            }
        }
        Ok(())
    }

    pub(in crate::names::types) fn validate_trait_headers(
        &mut self,
        quantified_supertraits: &mut Vec<regions::quantified::Clause>,
    ) -> Result<Vec<(usize, u32)>> {
        if let Some(owner) = self.typed.traits.exact_overlap {
            return Err(self.error(self.graph.def(owner).source_site()?, OVERLAP));
        }
        if self.inspect_traits {
            self.complete_family_definition_contracts()?;
            self.retain_declared_family_premises()?;
        }
        self.validate_required_family_bounds()?;
        self.prepare_quantified_result_contracts()?;
        self.check_supertrait_equalities()?;
        if self.typed.traits.implementations.is_empty() {
            return Ok(Vec::new());
        }
        if self.inspect_traits {
            self.prepare_header_result_outlives()?;
            self.retain_formal_header_receivers()?;
        }
        let mut proof = regions::Proof::default();
        let mut checker = HeaderChecks::default();
        let mut coherence = CoherenceCandidates::new(&self.typed.traits, self.graph)?;
        let specialization_checked =
            self.graph.has_source_sysroot() && self.specialization_enabled();
        let mut trait_proof = TraitProof::default();
        let mut terms = Terms::default();
        let mut assumptions = Assumptions::default();
        self.retain_opaque_supertrait_contracts(&mut assumptions)?;
        let mut aliases = DeclarationAliases::default();
        let mut conformance = conformance::Conformance::default();
        let mut projected_outlives = results::ProjectionOutlives::default();
        let mut callable_methods = Vec::new();
        let mut nested = super::generics::NominalApplications::default();
        let mut result_formation = self
            .typed
            .traits
            .results
            .as_ref()
            .map(|_| Box::<results::ResultFormation>::default());
        // Each implementation's header and members are one item for trait work.
        let budgets = self.start_item_trait_budgets();
        for index in 0..self.typed.traits.implementations.len() {
            self.next_item_trait_budget(budgets);
            let implementation = self.typed.traits.implementations[index];
            let Some(source) = self.graph.def(implementation.owner).site else {
                continue;
            };
            self.check_library_orphan(source, implementation.application)?;
            if !specialization_checked {
                checker.overlap(self, index, source, &mut coherence, None)?;
            }
            checker.check_comparison_overlap(self, implementation, source, &mut coherence)?;
            checker.check_iterator_overlap(self, implementation, source, &mut coherence)?;
            if self
                .graph
                .policy_flag(implementation.owner, crate::names::api_policy::NEGATIVE)
            {
                let goal = implementation.application;
                if self.is_auto_trait(goal.definition)
                    && matches!(self.typed.types.get(goal.subject), Shape::Aggregate(..))
                {
                    self.check_negative_auto_impl(
                        source,
                        implementation,
                        &mut assumptions,
                        (&mut trait_proof, &mut terms, &mut proof),
                    )?;
                }
                continue;
            }
            let item = self.item(source);
            let ItemKind::Impl { target, .. } = item.kind else {
                unreachable!()
            };
            proof.start(implementation.universals, 0, &[]);
            assumptions.clear();
            assumptions.extend_impl_header(self, implementation.owner, source)?;
            // A projected self type has the promises of its associated
            // declaration under the impl's own bounds. Elaborate these
            // before proving the supertraits of the new implementation.
            let goal = implementation.application;
            if matches!(self.typed.types.get(goal.subject), Shape::Projection(..)) {
                assumptions.extend_projection_contracts(self, source, goal.subject)?;
            }
            for &(site, predicate) in &assumptions.implied {
                proof.predicate(&self.typed, predicate, true, site);
            }
            if self
                .graph
                .role(crate::names::source_bindings::Role::AsyncDrop)
                == Some(goal.definition)
                && !matches!(self.typed.types.get(goal.subject), Shape::Aggregate(_, nominal, ..)
                    if self.typed.aggregates.destructors.contains_key(&nominal))
            {
                return Err(self.error(source, "AsyncDrop implementation requires Drop"));
            }
            self.validate_source_copy_fields(
                source,
                implementation,
                &assumptions,
                (&mut trait_proof, &mut terms, &mut proof),
            )?;
            self.check_impl_subject(
                (source, source.child(target)),
                implementation,
                &mut nested,
                &assumptions,
                (&mut proof, &mut trait_proof, &mut terms),
            )?;
            let result_start = proof.requirement_count();
            if let Some(formation) = &mut result_formation {
                formation.check(
                    self,
                    implementation,
                    &assumptions,
                    (&mut trait_proof, &mut terms, &mut proof),
                )?;
            }
            proof.prove_capabilities(&self.typed, self.graph, source, [])?;
            let nominal_end = proof.requirement_count();
            let supertrait_start = self.prove_trait_application(
                source,
                implementation,
                &mut proof,
                &mut trait_proof,
                (&mut terms, &mut assumptions),
                (
                    &mut aliases,
                    implementation.universals,
                    quantified_supertraits,
                ),
            )?;
            if self.typed.traits.const_qualifications.is_some() {
                self.check_const_supertraits(
                    source,
                    implementation,
                    (&mut trait_proof, &mut terms),
                )?;
            }
            // A method can consume the same parent selection in its projected
            // signature. Let conformance report its own failed obligations.
            // The header proof still has to succeed independently.
            let sized = self.typed.types.sized(goal.subject);
            let for_lowir = self.for_lowir;
            let outlives_diagnostic = |results: &Option<Box<results::ResultFormation>>, edge| {
                if results
                    .as_ref()
                    .is_some_and(|formation| formation.is_trait_edge(edge))
                {
                    formation::ARGUMENT_LIFETIME
                } else if (result_start..nominal_end).contains(&edge) {
                    projections::ASSOCIATED_LIFETIME
                } else if edge < nominal_end && for_lowir && !sized {
                    "required lifetime does not outlive its target"
                } else if edge < nominal_end || edge >= supertrait_start {
                    formation::ARGUMENT_LIFETIME
                } else {
                    "trait implementation lifetime requirement is not satisfied: required lifetime does not outlive its target"
                }
            };
            let mut header_outlives =
                proof.check_formation_outlives_with(&self.typed, self.graph, source, |_, edge| {
                    outlives_diagnostic(&result_formation, edge)
                });
            // Expanding a trait argument's storage can demand an associated
            // type bound after elaboration of the written header predicates.
            if header_outlives.is_err()
                && projected_outlives.add_premises(self, source, &assumptions, &mut proof)?
            {
                header_outlives = proof.check_formation_outlives_with(
                    &self.typed,
                    self.graph,
                    source,
                    |_, edge| outlives_diagnostic(&result_formation, edge),
                );
            }
            let types = &self.typed.types;
            let defer_methods = self.inspect_generics
                && matches!(types.get(goal.subject),
                Shape::Aggregate(_, _, _, inputs) if Self::has_callable_arguments(types, inputs));
            for method_index in implementation.methods.0..implementation.methods.1 {
                let method = self.typed.traits.methods[method_index as usize];
                if method.declaration != method.selected
                    && (self
                        .typed
                        .traits
                        .specialization_parent(implementation.owner)
                        .is_none()
                        || self.inherent.methods.get(&method.selected)
                            == Some(&implementation.owner))
                {
                    if defer_methods {
                        callable_methods.push((index, method_index));
                    } else {
                        conformance.check_method(
                            self,
                            implementation,
                            method,
                            &mut trait_proof,
                            &mut terms,
                            &mut proof,
                        )?;
                    }
                }
            }
            header_outlives?;
        }
        self.finish_item_trait_budgets(budgets);
        self.typed.traits.coherent = true;
        Ok(callable_methods)
    }

    pub(in crate::names::types) fn validate_callable_receiver_methods(
        &mut self,
        methods: Vec<(usize, u32)>,
    ) -> Result<()> {
        if methods.is_empty() {
            return Ok(());
        }
        let mut conformance = conformance::Conformance::default();
        let mut traits = TraitProof::default();
        let mut terms = Terms::default();
        let mut proof = regions::Proof::default();
        for (implementation, method) in methods {
            conformance.check_method(
                self,
                self.typed.traits.implementations[implementation],
                self.typed.traits.methods[method as usize],
                &mut traits,
                &mut terms,
                &mut proof,
            )?;
        }
        Ok(())
    }

    fn trait_argument_formed(
        types: &Types,
        assumptions: &Assumptions,
        ty: TypeId,
        require_sized: bool,
    ) -> bool {
        let sized =
            |element| proof::cap_holds(types, assumptions, element, regions::Capability::Sized);
        let formed = if types.well_formed(ty) {
            true
        } else {
            let mut elements = Vec::new();
            types.formation_sized_requirements(ty, &mut elements) && elements.into_iter().all(sized)
        };
        formed && (!require_sized || sized(ty))
    }

    fn prove_trait_application(
        &mut self,
        source: Site,
        implementation: Implementation,
        proof: &mut regions::Proof,
        trait_proof: &mut TraitProof,
        (terms, assumptions): (&mut Terms, &mut Assumptions),
        (aliases, binders, deferred_supers): (
            &mut DeclarationAliases,
            u32,
            &mut Vec<regions::quantified::Clause>,
        ),
    ) -> Result<usize> {
        let goal = implementation.application;
        let trait_def = goal.definition;
        if self.graph.auto_marker(trait_def).is_some() {
            return Ok(proof.requirement_count());
        }
        let requirements = self
            .typed
            .associated
            .predicates
            .get(&trait_def)
            .cloned()
            .unwrap_or_default();
        let supers = self
            .typed
            .traits
            .supertraits
            .get(&trait_def)
            .cloned()
            .unwrap_or_default();
        let identity = self.typed.traits.identities[&trait_def];
        let regions = self.typed.types.region_lists.get(goal.lifetimes).to_vec();
        let args = self.typed.types.arguments.get(goal.arguments).to_vec();
        let schema = self.typed.traits.schemas[&trait_def];
        let mut roots = Vec::new();
        if self.typed.traits.results.is_some() {
            for &(_, predicate) in &requirements {
                self.typed
                    .predicate_type_roots(predicate, |ty| roots.push((ty, 0)))?;
            }
        }
        let selected = self.selected_result_types(source, roots, implementation.owner, None)?;
        let mut work = TypeEnvironment::new(
            self,
            source,
            (schema.self_def, goal.subject),
            trait_def,
            &regions,
            &args,
        );
        work.extra = &selected;
        work.replace_associated = !selected.is_empty();

        let failure = "trait implementation does not satisfy the trait's requirements";
        for (parameter, argument) in work.checker.generics.parameters
            [work.checker.generics.range(trait_def)]
        .iter()
        .zip(&args)
        {
            if let Argument::Type(ty) = *argument {
                let ty = ty.resolved_type()?;
                if !Self::trait_argument_formed(
                    &work.checker.typed.types,
                    assumptions,
                    ty,
                    parameter.sized,
                ) {
                    return Err(work.checker.error(source, failure));
                }
                proof.well_formed(&work.checker.typed, ty, false, source);
            }
        }
        let mut quantified_supers = Vec::new();
        let quantified_eq = |typed: &TypedCrate, predicate| {
            matches!(predicate, Predicate::ForAll(id) if matches!(typed.quantified(id),
                regions::quantified::Clause { regions: 1.., predicate: Predicate::ProjectionEq(left, _) }
                    if matches!(typed.types.get(left), Shape::Projection(_, subject, ..) if subject == identity.subject)))
        };
        let retain_quantified_equations = work.checker.inspect_generics
            && work.checker.typed.contracts.quantifiers.get().is_some()
            && requirements
                .iter()
                .any(|&(_, predicate)| quantified_eq(&work.checker.typed, predicate));
        let mut equation_lifetimes = Vec::new();
        for (_, predicate) in requirements {
            if results::result_contract_member(
                &work.checker.typed.types,
                work.checker.typed.contracts.quantifiers.get(),
                identity,
                predicate,
            )
            .is_some()
            {
                continue;
            }
            if let Predicate::ForAll(id) = predicate
                && matches!(work.checker.typed.quantified(id).predicate,
                    Predicate::Trait(required) if required.subject == identity.subject)
            {
                let clause = work.quantified_clause(id)?;
                if retain_quantified_equations {
                    work.checker.typed.intern_quantified(clause);
                }
                quantified_supers.push(clause);
                continue;
            }
            let instantiated = work.predicate(predicate)?;
            if retain_quantified_equations
                && quantified_eq(&work.checker.typed, predicate)
                && let Predicate::ForAll(id) = instantiated
            {
                let typed = &mut work.checker.typed;
                let clause = typed.quantified(id);
                clause.retain_declaration_instances(
                    &mut typed.types,
                    &mut work.substitute,
                    &mut equation_lifetimes,
                );
            }
            let instantiated = trait_proof.normalize_declaration_predicate(
                work.checker,
                source,
                assumptions,
                instantiated,
                proof,
            )?;
            if let Predicate::Capability(ty, capability, _) = instantiated
                && capability.holds(&work.checker.typed.types, ty)
            {
                continue;
            }
            if matches!(instantiated, Predicate::Trait(_) | Predicate::ForAll(_)) {
                if !trait_proof.prove_type_requirement(
                    work.checker,
                    source,
                    terms,
                    assumptions,
                    instantiated,
                    proof,
                )? {
                    return Err(work.checker.error(source, failure));
                }
            } else if let Predicate::ProjectionEq(left, right) = instantiated {
                // The declaration's written application is already retained.
                // Types created solely to compare its results stay in scratch.
                let scratch = (
                    work.checker.typed.types.checkpoint(),
                    work.checker.type_publication_revision(),
                    0,
                );
                if !trait_proof.prove_declaration_equality(
                    work.checker,
                    source,
                    assumptions,
                    (left, right),
                    proof,
                    scratch,
                )? {
                    return Err(work.checker.error(source, failure));
                }
            } else {
                if let Predicate::Type(ty, _) = instantiated
                    && work.checker.typed.types.has_parameters(ty)
                {
                    let first = assumptions.implied.len();
                    assumptions.extend_storage_projection_contracts(work.checker, source, [ty])?;
                    for &(site, premise) in &assumptions.implied[first..] {
                        proof.predicate(&work.checker.typed, premise, true, site);
                    }
                }
                proof.predicate(&work.checker.typed, instantiated, false, source);
            }
        }
        let supertrait_start = proof.requirement_count();
        for clause in quantified_supers {
            if !trait_proof.prove_quantified_requirement(
                work.checker,
                source,
                terms,
                assumptions,
                clause,
                proof,
            )? {
                return Err(work.checker.error(source, failure));
            }
            if work.checker.inspect_generics && !retain_quantified_equations {
                // The impl checks the parent here. Its applied clause is
                // published after the declaration environments it implements.
                deferred_supers.push(clause);
            }
        }
        let inspect_opened = work.checker.inspect_source_types() && binders != 0;
        if inspect_opened || !supers.is_empty() {
            aliases.open(work.checker, proof, binders, source)?;
            if inspect_opened {
                aliases.retain_source_impl_inputs(work.checker, goal)?;
            }
            if !supers.is_empty() && !aliases.regions.is_empty() {
                assumptions.alias_capabilities(
                    &mut work.checker.typed.types,
                    &mut aliases.substitute,
                    &regions::substitute::Substitution {
                        arguments: &aliases.regions,
                        captures: &[],
                        remove_binder: false,
                    },
                );
            }
        }
        let mut dispatch = (work.checker.inspect_traits
            && binders == 0
            && !supers.is_empty()
            && !goal.has_regions(&work.checker.typed.types))
        .then(|| dispatch::CheckedParents::new(work.checker, implementation.owner))
        .transpose()?;
        for (_, supertrait) in supers {
            let required = work.application(supertrait)?;
            let required = aliases.application(&mut work.checker.typed.types, required);
            let open = inspect_opened && required.has_regions(&work.checker.typed.types);
            let Some(evidence) = trait_proof.check_declaration_application(
                (work.checker, source, terms),
                assumptions,
                required,
                proof,
                open,
            )?
            else {
                return Err(work.checker.error(source, failure));
            };
            if let Some(checked) = &mut dispatch
                && !checked.retain(&work.checker.typed.types, required, evidence)
            {
                dispatch = None;
            }
        }
        proof
            .prove_capabilities(&work.checker.typed, work.checker.graph, source, [])
            .map_err(|_| work.checker.error(source, failure))?;
        if let Some(checked) = dispatch {
            checked.publish(work.checker, implementation.owner);
        }
        Ok(supertrait_start)
    }

    fn check_supertrait_cycles(&self, inventory: &Inventory) -> Result<()> {
        let roots = inventory.owners.iter().filter_map(|owner| {
            if let OwnerKind::Trait(def) = owner.kind {
                Some(def)
            } else {
                None
            }
        });
        if let Some(def) = self.supertrait_cycle(roots, |_| true) {
            let site = self.graph.def(def).source_site()?;
            return Err(self.error(site, "cycle in supertrait requirements"));
        }
        Ok(())
    }

    pub(in crate::names::types) fn supertrait_cycle(
        &self,
        roots: impl Iterator<Item = DefId>,
        contains: impl Fn(DefId) -> bool,
    ) -> Option<DefId> {
        let edges = &self.typed.traits.supertraits;
        let mut done = HashSet::default();
        let mut active = HashSet::default();
        let mut pending = Vec::new();
        for root in roots {
            pending.push((root, false));
            while let Some((def, finish)) = pending.pop() {
                if finish {
                    active.remove(&def);
                    done.insert(def);
                } else if contains(def) && !done.contains(&def) {
                    if !active.insert(def) {
                        return Some(def);
                    }
                    pending.push((def, true));
                    pending.extend(
                        edges
                            .get(&def)
                            .into_iter()
                            .flatten()
                            .rev()
                            .map(|&(_, goal)| (goal.definition, false)),
                    );
                    if self.typed.contracts.quantifiers.get().is_some() {
                        for &(_, predicate) in self.owner_predicates(def).iter().rev() {
                            if let Predicate::ForAll(id) = predicate
                                && let Predicate::Trait(goal) = self.typed.quantified(id).predicate
                                && goal.subject == self.typed.traits.identities[&def].subject
                            {
                                pending.push((goal.definition, false));
                            }
                        }
                    }
                }
            }
        }
        None
    }
}

impl TypedCrate {
    fn predicate_type_roots(
        &self,
        predicate: Predicate,
        mut push: impl FnMut(TypeId),
    ) -> FactResult<()> {
        match predicate {
            Predicate::Capability(ty, ..) | Predicate::Type(ty, _) | Predicate::WellFormed(ty) => {
                push(ty);
            }
            Predicate::Trait(goal) => {
                push(goal.subject);
                for &argument in self.types.arguments.get(goal.arguments) {
                    if let Argument::Type(ty) = argument {
                        push(ty.concrete().ok_or(Missing("concrete trait argument"))?);
                    }
                }
            }
            Predicate::ProjectionEq(left, right) => {
                push(left);
                push(right);
            }
            Predicate::Region(..) | Predicate::ForAll(_) => {}
        }
        Ok(())
    }
}

struct TypeEnvironment<'a, 'c, 'g> {
    checker: &'c mut Checker<'g>,
    source: Site,
    self_type: (DefId, TypeId),
    definition: DefId,
    lifetimes: &'a [Region],
    arguments: &'a [Argument],
    inherited: Option<(DefId, &'a [Argument])>,
    extra: &'a [(DefId, Argument)],
    replace_associated: bool,
    substitute: regions::substitute::Substituter,
    terms: Terms,
}

impl<'a, 'c, 'g> TypeEnvironment<'a, 'c, 'g> {
    fn new(
        checker: &'c mut Checker<'g>,
        source: Site,
        self_type: (DefId, TypeId),
        definition: DefId,
        lifetimes: &'a [Region],
        arguments: &'a [Argument],
    ) -> Self {
        Self {
            checker,
            source,
            self_type,
            definition,
            lifetimes,
            arguments,
            inherited: None,
            extra: &[],
            replace_associated: false,
            substitute: regions::substitute::Substituter::default(),
            terms: Terms::default(),
        }
    }

    fn region(&self, region: Region) -> Region {
        proof::replace_region(region, self.lifetimes)
    }

    fn ty(&mut self, ty: TypeId) -> Result<TypeId> {
        if self.replace_associated {
            let lifetimes = self.lifetimes;
            let mut substitute = self.type_substitution();
            if !lifetimes.is_empty() {
                substitute = substitute.with_region_arguments(lifetimes);
            }
            return Ok(substitute.apply_once(ty)?.resolved_type()?);
        }
        let types = &mut self.checker.typed.types;
        let lifetimes = self.lifetimes;
        let ty = self.substitute.rewrite(types, ty, 0, &|region, depth| {
            if let Region::Bound {
                depth: binder,
                index,
            } = region
                && binder == depth
                && let Some(&actual) = lifetimes.get(index as usize)
            {
                return regions::substitute::shift(actual, depth);
            }
            region
        });
        Ok(self.type_substitution().apply_once(ty)?.resolved_type()?)
    }

    fn type_substitution(&mut self) -> Substitute<'_, impl Fn(DefId) -> Option<Argument>> {
        let types = &mut self.checker.typed.types;
        let generics = &self.checker.generics;
        let (self_type, definition, arguments, inherited, extra) = (
            self.self_type,
            self.definition,
            self.arguments,
            self.inherited,
            self.extra,
        );
        Substitute::new(
            types,
            &mut self.terms,
            self.checker.graph,
            self.source,
            move |def| {
                if def == self_type.0 {
                    Some(self_type.1.into())
                } else {
                    generics
                        .argument(definition, arguments, def)
                        .or_else(|| {
                            inherited.and_then(|(owner, arguments)| {
                                generics.argument(owner, arguments, def)
                            })
                        })
                        .or_else(|| {
                            extra
                                .iter()
                                .find_map(|&(param, value)| (param == def).then_some(value))
                        })
                }
            },
        )
    }

    fn argument(&mut self, argument: Argument) -> Result<Argument> {
        Ok(match argument {
            Argument::Type(ty) => self.ty(ty.resolved_type()?)?.into(),
            Argument::Const(ConstArgument::Parameter(def)) => self
                .checker
                .generics
                .argument(self.definition, self.arguments, def)
                .or_else(|| {
                    self.inherited.and_then(|(owner, arguments)| {
                        self.checker.generics.argument(owner, arguments, def)
                    })
                })
                .or_else(|| {
                    self.extra
                        .iter()
                        .find_map(|&(param, value)| (param == def).then_some(value))
                })
                .unwrap_or(argument),
            Argument::Const(_) => argument,
        })
    }

    fn predicate(&mut self, predicate: Predicate) -> Result<Predicate> {
        Ok(match predicate {
            Predicate::Type(ty, region) => Predicate::Type(self.ty(ty)?, self.region(region)),
            Predicate::Region(a, b) => Predicate::Region(self.region(a), self.region(b)),
            Predicate::WellFormed(ty) => Predicate::WellFormed(self.ty(ty)?),
            Predicate::Capability(ty, cap, cause) => {
                Predicate::Capability(self.ty(ty)?, cap, cause)
            }
            Predicate::Trait(goal) => Predicate::Trait(self.application(goal)?),
            Predicate::ProjectionEq(left, right) => {
                Predicate::ProjectionEq(self.ty(left)?, self.ty(right)?)
            }
            Predicate::ForAll(id) => {
                let clause = self.quantified_clause(id)?;
                self.checker.typed.intern_quantified(clause)
            }
        })
    }

    fn quantified_clause(
        &mut self,
        id: regions::quantified::Id,
    ) -> Result<regions::quantified::Clause> {
        let mut clause = self.checker.typed.quantified(id);
        let generics = &self.checker.generics;
        clause.substitute_outer(
            &mut self.checker.typed.types,
            &mut self.substitute,
            self.lifetimes,
        );
        clause.substitute_arguments(
            &mut self.checker.typed.types,
            &mut self.terms,
            self.checker.graph,
            self.source,
            |def| {
                if def == self.self_type.0 {
                    Some(self.self_type.1.into())
                } else {
                    generics
                        .argument(self.definition, self.arguments, def)
                        .or_else(|| {
                            self.inherited
                                .and_then(|(owner, args)| generics.argument(owner, args, def))
                        })
                        .or_else(|| {
                            self.extra
                                .iter()
                                .find_map(|&(key, arg)| (def == key).then_some(arg))
                        })
                }
            },
        )?;
        Ok(clause)
    }

    fn application(&mut self, goal: Application) -> Result<Application> {
        self.application_with_arguments(goal, Self::argument)
    }

    fn application_with_arguments(
        &mut self,
        goal: Application,
        mut apply: impl FnMut(&mut Self, Argument) -> Result<Argument>,
    ) -> Result<Application> {
        let subject = self.ty(goal.subject)?;
        let types = &self.checker.typed.types;
        let lifetimes: Vec<_> = types
            .region_lists
            .get(goal.lifetimes)
            .iter()
            .map(|&r| self.region(r))
            .collect();
        let args = types.arguments.get(goal.arguments).to_vec();
        let arguments = args
            .into_iter()
            .map(|argument| apply(self, argument))
            .collect::<Result<Vec<_>>>()?;
        let types = &mut self.checker.typed.types;
        Ok(Application {
            subject,
            definition: goal.definition,
            lifetimes: types.region_lists.intern(&lifetimes),
            arguments: types.arguments.intern(&arguments),
        })
    }
}

#[derive(Default)]
struct HeaderChecks {
    work: usize,
    terms: Terms,
    substitution_scratch: super::generics::substitute::Scratch,
    overlap_proof: Option<Box<overlap::OverlapProof>>,
    specialization: Option<Box<specialization::HeaderProof>>,
}

struct CoherenceCandidates {
    wildcard_peers: HashMap<DefId, Vec<u32>>,
    arguments: selection::ArgumentCandidates,
    rigid_arguments: selection::RigidArguments,
}

impl CoherenceCandidates {
    fn new(traits: &TraitTable, graph: &crate::names::Graph) -> Result<Self> {
        let mut wildcard_peers = HashMap::<DefId, Vec<u32>>::default();
        for (index, implementation) in traits.implementations.iter().enumerate() {
            let definition = implementation.application.definition;
            if traits
                .candidates
                .contains_key(&(definition, selection::Head::Parameter))
                && (traits.reservations.is_none()
                    || !graph.policy_flag(
                        implementation.owner,
                        crate::names::api_policy::RESERVATION_IMPL,
                    ))
            {
                wildcard_peers
                    .entry(definition)
                    .or_default()
                    .push(crate::source::output_index(index)?);
            }
        }
        Ok(Self {
            wildcard_peers,
            arguments: selection::ArgumentCandidates::default(),
            rigid_arguments: selection::RigidArguments::default(),
        })
    }

    fn matching(
        &mut self,
        typed: &TypedCrate,
        bucket: (DefId, Option<selection::Head>),
        closed: bool,
        trait_arguments: List,
        key: selection::ArgumentKey,
    ) -> Option<selection::CandidateGroups<'_>> {
        let candidates = match bucket {
            (definition, Some(head)) => typed.traits.candidates_for((definition, head), closed),
            (definition, None) => &self.wildcard_peers[&definition],
        };
        self.arguments
            .prepare_group(typed, bucket, closed, key, candidates);
        let matching = self.arguments.matching(bucket, closed, key);
        let count = matching.map_or(candidates.len(), |groups| {
            groups.iter().map(|group| group.len()).sum()
        });
        // A mixed argument list can still exclude peers at a rigid position.
        if count > 4
            && let Some(narrowed) = self.rigid_arguments.narrow(
                typed,
                bucket,
                closed,
                trait_arguments,
                candidates,
                count,
            )
        {
            return Some(narrowed);
        }
        matching.or_else(|| {
            bucket
                .1
                .is_none()
                .then(|| [&self.wildcard_peers[&bucket.0][..], &[], &[], &[]])
        })
    }
}

impl HeaderChecks {
    fn overlap(
        &mut self,
        checker: &mut Checker<'_>,
        index: usize,
        source: Site,
        candidates: &mut CoherenceCandidates,
        specializing: Option<specialization::Mode>,
    ) -> Result<()> {
        use selection::Head;

        let implementations = &checker.typed.traits.implementations;
        let implementation = implementations[index];
        if checker.typed.traits.reservations.is_some()
            && checker.graph.policy_flag(
                implementation.owner,
                crate::names::api_policy::RESERVATION_IMPL,
            )
        {
            return Ok(());
        }
        let goal = implementation.application;
        let types = &checker.typed.types;

        let head = Head::implementation(types, goal.subject);
        let exact = selection::ArgumentKey::new(
            (goal.arguments != List::EMPTY && selection::exact_arguments(types, goal.arguments))
                .then_some(goal.arguments),
            selection::nominal_arguments(types, goal.subject),
        );
        if head == Head::Parameter {
            // Blanket Self can overlap any Self head, but rigid trait
            // arguments still exclude peers with different inputs.
            return self.check_preceding(
                checker,
                (index, source),
                candidates,
                (goal.definition, None),
                (false, exact),
                specializing,
            );
        }
        let closed = !types.has_parameters(goal.subject)
            && !types.has_regions(goal.subject)
            && goal.lifetimes == List::EMPTY
            && selection::closed_arguments(types, goal.arguments);
        // Only compatible heads and blanket Self can overlap this implementation.
        let heads = Head::proof_heads(types, &mut self.terms, goal.subject.into());
        let heads = checker.refine_callable_heads(goal.definition, heads, Some(goal.subject));
        for head in heads.into_iter().flatten().chain([Head::Parameter]) {
            self.check_preceding(
                checker,
                (index, source),
                candidates,
                (goal.definition, Some(head)),
                (closed, exact),
                specializing,
            )?;
        }
        Ok(())
    }

    fn check_preceding(
        &mut self,
        checker: &mut Checker<'_>,
        (index, source): (usize, Site),
        candidates: &mut CoherenceCandidates,
        bucket: (DefId, Option<selection::Head>),
        (closed, exact): (bool, selection::ArgumentKey),
        specializing: Option<specialization::Mode>,
    ) -> Result<()> {
        let implementation = checker.typed.traits.implementations[index];
        if let Some(groups) = candidates.matching(
            &checker.typed,
            bucket,
            closed,
            implementation.application.arguments,
            exact,
        ) {
            let mut preceding = groups
                .map(|group| &group[..group.partition_point(|&other| (other as usize) < index)]);
            while let Some(other) = selection::next_candidate(&mut preceding) {
                self.check_overlap(checker, implementation, other, source, specializing)?;
            }
            return Ok(());
        }
        let key = (bucket.0, bucket.1.ok_or(Missing("coherence bucket head"))?);
        let count = checker
            .typed
            .traits
            .candidates_for(key, closed)
            .partition_point(|&other| (other as usize) < index);
        for slot in 0..count {
            let other = checker.typed.traits.candidates_for(key, closed)[slot];
            self.check_overlap(checker, implementation, other, source, specializing)?;
        }
        Ok(())
    }

    fn check_overlap(
        &mut self,
        checker: &mut Checker<'_>,
        implementation: Implementation,
        other: u32,
        source: Site,
        specializing: Option<specialization::Mode>,
    ) -> Result<()> {
        self.work += 1;
        if self.work > 1_000_000 {
            return Err(checker.error(
                source,
                "trait implementation candidate work budget exhausted",
            ));
        }
        let other = checker.typed.traits.implementations[other as usize];
        if self.overlapping(checker, implementation, other, source)? {
            if let Some(mode) = specializing
                && self.record_specialization(checker, source, implementation, other, mode)?
            {
                return Ok(());
            }
            let later = implementation.owner.max(other.owner);
            return Err(checker.error(checker.graph.def(later).source_site()?, OVERLAP));
        }
        Ok(())
    }

    fn overlapping(
        &mut self,
        checker: &mut Checker<'_>,
        left: Implementation,
        right: Implementation,
        source: Site,
    ) -> Result<bool> {
        use super::super::terms::Failure;
        match selection::static_headers_compatible(
            &checker.typed.types,
            left.application,
            right.application,
            &mut self.work,
        ) {
            Ok(false) => return Ok(false),
            Ok(true) => {}
            Err(()) => {
                return Err(checker.error(
                    source,
                    "trait implementation candidate work budget exhausted",
                ));
            }
        }
        self.terms.reset();
        let mut projections = Vec::new();
        let (left_goal, left_args) = overlap::instantiate_header_reusing(
            checker,
            source,
            &mut self.terms,
            left,
            &mut projections,
            Some(&mut self.substitution_scratch),
        )?;
        let (right_goal, right_args) = overlap::instantiate_header_reusing(
            checker,
            source,
            &mut self.terms,
            right,
            &mut projections,
            Some(&mut self.substitution_scratch),
        )?;
        match overlap::relate_inputs(
            &checker.typed.types,
            &mut self.terms,
            &left_goal,
            &right_goal,
        ) {
            Ok(()) => {}
            Err(Failure::Budget) => {
                return Err(checker.error(
                    source,
                    "trait implementation candidate work budget exhausted",
                ));
            }
            Err(_) => return Ok(false),
        }
        if !self.possible_overlap_projections(checker, source, projections)? {
            return Ok(false);
        }
        let headers = [
            (left.owner, left_args.as_slice()),
            (right.owner, right_args.as_slice()),
        ];
        for (owner, arguments) in headers {
            if self.has_impossible_overlap_requirement(checker, source, owner, arguments)? {
                return Ok(false);
            }
        }
        if checker.graph.requests_feature("with_negative_coherence")
            && self.has_negative_overlap_premise(checker, source, headers)?
        {
            return Ok(false);
        }
        Ok(true)
    }
}

impl TraitTable {
    pub(in crate::names::types) fn record_supertrait_predicate(
        &mut self,
        owner: DefId,
        index: usize,
    ) {
        self.supertrait_predicates
            .get_or_insert_with(Box::default)
            .insert((owner, index));
    }

    pub(in crate::names::types) fn is_supertrait_predicate(
        &self,
        owner: DefId,
        index: usize,
    ) -> bool {
        self.supertrait_predicates
            .as_ref()
            .is_some_and(|set| set.contains(&(owner, index)))
    }

    fn candidates_for(&self, key: (DefId, selection::Head), closed: bool) -> &[u32] {
        let candidates = if closed {
            &self.open_candidates
        } else {
            &self.candidates
        };
        candidates.get(&key).map_or(&[], Vec::as_slice)
    }
}

#[derive(Default)]
struct Members {
    ordered: Vec<Member>,
    by_name: HashMap<NameId, Member>,
}

impl Annotation<'_, '_> {
    pub(in crate::names::types) fn with_scoped_self(
        mut self,
        scoped_self: Option<(DefId, TypeId)>,
    ) -> Self {
        self.scoped_self = scoped_self;
        self
    }

    pub(super) fn substitute_trait_application(
        &mut self,
        site: Site,
        goal: Application,
        owner: DefId,
        lifetimes: &[Region],
        arguments: &[Argument],
    ) -> Result<Application> {
        let goal = proof::instantiate(
            self.checker,
            site,
            self.terms,
            goal,
            Some(owner),
            (lifetimes, arguments),
            None,
        )?;
        let types = &mut self.checker.typed.types;
        Ok(Application {
            definition: goal.definition,
            subject: goal.subject.resolved_type()?,
            lifetimes: goal.lifetimes,
            arguments: types.arguments.intern(&goal.arguments),
        })
    }

    pub(in crate::names::types) fn trait_application(
        &mut self,
        site: Site,
        subject: TypeId,
        definition: DefId,
    ) -> Result<Application> {
        self.trait_application_and_constraints(site, subject, definition)
            .map(|(goal, _)| goal)
    }

    pub(super) fn check_erased_self_defaults(
        &mut self,
        site: Site,
        bounds: Children,
    ) -> Result<()> {
        let graph = self.checker.graph;
        for node in graph.modules.file(site.file).arena.children(bounds) {
            let bound = site.child(node);
            let Syntax::Bound(false, None, path, _) = self.checker.syntax(bound) else {
                continue;
            };
            let path = bound.child(path);
            let Some(definition) = self.checker.resolved_type(path) else {
                continue;
            };
            let Some(schema) = self.checker.typed.traits.schemas.get(&definition) else {
                continue;
            };
            let self_def = schema.self_def;
            let ((_, explicit), _) = self.trait_path_arguments(path)?;
            let range = self.checker.generics.range(definition);
            for slot in range.skip(explicit.len()) {
                let parameter = self.checker.generics.parameters[slot];
                if !matches!(parameter.kind, GenericKind::Type) || parameter.default.is_none() {
                    continue;
                }
                let Argument::Type(ty) = self.checker.generic_default(definition, parameter)?
                else {
                    unreachable!();
                };
                if self
                    .checker
                    .typed
                    .types
                    .generic_inputs(ty.resolved_type()?)
                    .contains(&self_def)
                {
                    return Err(self.checker.error(
                        site,
                        "object arguments cannot depend on an erased Self default",
                    ));
                }
            }
        }
        Ok(())
    }

    pub(in crate::names::types::declarations) fn trait_application_and_constraints(
        &mut self,
        site: Site,
        subject: TypeId,
        definition: DefId,
    ) -> Result<(Application, Vec<Site>)> {
        self.trait_path_application(site, subject, definition, false)
    }

    fn trait_path_application(
        &mut self,
        site: Site,
        subject: TypeId,
        definition: DefId,
        elide_lifetimes: bool,
    ) -> Result<(Application, Vec<Site>)> {
        if self.checker.graph.call_trait(definition).is_some() {
            return Ok((
                self.call_trait_application(site, subject, definition)?,
                Vec::new(),
            ));
        }
        let (goal, constraints) =
            self.trait_path_goal(site, subject, definition, elide_lifetimes)?;
        let types = &mut self.checker.typed.types;
        goal.resolve(types, self.terms)
            .map_err(|failure| self.checker.error(site, failure.message()))?
            .map(|goal| (goal, constraints))
            .ok_or_else(|| self.checker.error(site, UNSATISFIED))
    }

    fn trait_path_goal(
        &mut self,
        site: Site,
        subject: TypeId,
        definition: DefId,
        elide_lifetimes: bool,
    ) -> Result<(Goal, Vec<Site>)> {
        let (arguments, constraints) = self.trait_path_arguments(site)?;
        if !constraints.is_empty() && self.checker.graph.auto_marker(definition).is_some() {
            return Err(self
                .checker
                .error(site, "builtin traits do not accept generic arguments"));
        }
        let goal = self.trait_goal_with_arguments(
            site,
            subject.into(),
            definition,
            arguments,
            (&[], RegionOrigin::Annotation, elide_lifetimes),
        )?;
        Ok((goal, constraints))
    }

    fn projection_trait_goal(
        &mut self,
        source: Site,
        site: Site,
        subject: Term,
        definition: DefId,
    ) -> Result<(Goal, Option<List>)> {
        let arguments = super::generics::split_arguments(self.checker, site)?;
        if let Some(&constraint) = arguments
            .1
            .iter()
            .find(|&&arg| matches!(self.checker.syntax(arg), Syntax::Constraint(..)))
        {
            return Err(self
                .checker
                .error(constraint, "associated constraints require a trait bound"));
        }
        let elide_lifetimes = self.local
            || match self.frames.last().map(|frame| frame.mode) {
                Some(
                    LifetimeMode::Input
                    | LifetimeMode::Output
                    | LifetimeMode::ClosureContextInput
                    | LifetimeMode::ClosureOutput
                    | LifetimeMode::Local,
                ) => true,
                None => self.elision.static_lifetime,
                Some(
                    LifetimeMode::ImplHeader
                    | LifetimeMode::Static
                    | LifetimeMode::Alias
                    | LifetimeMode::Predicate,
                ) => false,
            };
        self.lower_trait_goal(
            site,
            subject,
            definition,
            arguments,
            (&[], RegionOrigin::Annotation, elide_lifetimes),
            Some(source),
        )
    }

    pub(in crate::names::types) fn trait_goal_with_arguments(
        &mut self,
        site: Site,
        subject: Term,
        definition: DefId,
        (lifetimes, explicit): (Vec<Site>, Vec<Site>),
        lifetimes_context: (&[Region], RegionOrigin, bool),
    ) -> Result<Goal> {
        self.lower_trait_goal(
            site,
            subject,
            definition,
            (lifetimes, explicit),
            lifetimes_context,
            None,
        )
        .map(|(goal, _)| goal)
    }

    fn lower_trait_goal(
        &mut self,
        site: Site,
        subject: Term,
        definition: DefId,
        (lifetimes, explicit): (Vec<Site>, Vec<Site>),
        (aliases, origin, infer_lifetimes): (&[Region], RegionOrigin, bool),
        projection_source: Option<Site>,
    ) -> Result<(Goal, Option<List>)> {
        if self.checker.graph.auto_marker(definition).is_some() {
            if !lifetimes.is_empty() || !explicit.is_empty() {
                return Err(self
                    .checker
                    .error(site, "builtin traits do not accept generic arguments"));
            }
            return Ok((
                Goal {
                    definition,
                    subject,
                    assumption_only: false,
                    origin: None,
                    lifetimes: List::EMPTY,
                    arguments: Vec::new(),
                },
                None,
            ));
        }
        let schema = self.checker.typed.traits.schemas[&definition];
        let infer = infer_lifetimes && lifetimes.is_empty();
        if !infer && lifetimes.len() != schema.lifetimes as usize {
            if lifetimes.is_empty()
                && self
                    .frames
                    .last()
                    .is_some_and(|frame| matches!(frame.mode, LifetimeMode::Output))
            {
                return Err(self.checker.error(
                    site,
                    "cannot infer an output lifetime from these parameters",
                ));
            }
            return Err(self
                .checker
                .error(site, "incorrect number of lifetime arguments"));
        }
        let mut regions = Vec::with_capacity(schema.lifetimes as usize);
        if infer {
            for _ in 0..schema.lifetimes {
                regions.push(self.lifetime_with_origin(site, None, origin)?);
            }
        }
        for lifetime in lifetimes {
            let region = self.lifetime_with_origin(lifetime, Some(lifetime), origin)?;
            regions.push(match region {
                Region::Bound { depth: 0, index } => {
                    aliases.get(index as usize).copied().unwrap_or(region)
                }
                _ => region,
            });
        }
        self.checker.complete_parameter_declarations(definition)?;
        let range = self.checker.generics.range(definition);
        if explicit.len() > range.len() {
            let message = if self.local {
                "incorrect number of type and const arguments"
            } else {
                "too many generic arguments"
            };
            return Err(self.checker.error(site, message));
        }
        let mut arguments = Vec::with_capacity(range.len());
        let mut originals = None;
        for (index, slot) in range.enumerate() {
            let parameter = self.checker.generics.parameters[slot];
            let mut original = None;
            let argument = match (parameter.kind, explicit.get(index).copied()) {
                (GenericKind::Type, Some(argument)) => {
                    let ty = self.lower_type_argument(argument, 0, parameter.def, &regions)?;
                    if projection_source.is_some() && self.retains_written_projections() {
                        original = self.checker.typed.source_type(argument, ty).map(Into::into);
                    }
                    Argument::Type(ty)
                }
                (GenericKind::Const, Some(argument)) => {
                    self.generic_const_argument(argument, parameter.def)?
                }
                (_, None)
                    if parameter.default.is_some()
                        || self.checker.generics.defaults.contains_key(&parameter.def) =>
                {
                    let default = self.checker.generic_default(definition, parameter)?;
                    self.inherit_type_lifetimes(parameter.default);
                    let source = projection_source.unwrap_or(site);
                    let argument = self.trait_default(
                        source,
                        definition,
                        schema.self_def,
                        subject,
                        default,
                        (&regions, &arguments),
                    )?;
                    if let Argument::Type(ty) = argument {
                        let result = self.demand_trait_default(source, ty)?;
                        if result != ty
                            && projection_source.is_some()
                            && self.checker.inspect_traits
                        {
                            original = Some(argument);
                        }
                        Argument::Type(result)
                    } else {
                        argument
                    }
                }
                (_, None) => {
                    let message = if self.local && !explicit.is_empty() {
                        "incorrect number of type and const arguments"
                    } else {
                        "missing required generic argument"
                    };
                    return Err(self.checker.error(site, message));
                }
                _ => unreachable!(),
            };
            if let Some(original) = original {
                originals
                    .get_or_insert_with(|| arguments.clone())
                    .push(original);
            } else if let Some(originals) = &mut originals {
                originals.push(argument);
            }
            arguments.push(argument);
        }
        let types = &mut self.checker.typed.types;
        let original = originals
            .as_deref()
            .filter(|args| {
                args.iter().all(|arg| match *arg {
                    Argument::Type(ty) => ty.concrete().is_some(),
                    Argument::Const(value) => !matches!(value, ConstArgument::Infer(_)),
                })
            })
            .map(|args| types.arguments.intern(args));
        Ok((
            Goal {
                definition,
                assumption_only: false,
                origin: None,
                subject,
                lifetimes: types.region_lists.intern(&regions),
                arguments,
            },
            original,
        ))
    }

    fn trait_default(
        &mut self,
        site: Site,
        definition: DefId,
        self_def: DefId,
        subject: Term,
        default: Argument,
        (regions, arguments): (&[Region], &[Argument]),
    ) -> Result<Argument> {
        let generics = &self.checker.generics;
        match default {
            Argument::Type(ty) => {
                let types = &mut self.checker.typed.types;
                if let Some(subject) = subject.concrete()
                    && let Shape::Projection(member, base, List::EMPTY, List::EMPTY) =
                        types.get(ty.resolved_type()?)
                    && matches!(types.get(base), Shape::Parameter(def, _) if def == self_def)
                {
                    // The common Self-only default needs no substitution
                    // worklist. The use still has to prove the projection.
                    return Ok(types
                        .intern(Shape::Projection(member, subject, List::EMPTY, List::EMPTY))
                        .into());
                }
                let ty =
                    self.substitute_nominal_lifetimes(definition, ty.resolved_type()?, regions);
                let generics = &self.checker.generics;
                let mut pending = Vec::new();
                let infer = self.local
                    && self.checker.typed.types.contains_projection(ty)
                    && (subject.concrete().is_none()
                        || arguments.iter().any(|arg| {
                            matches!(arg, Argument::Type(ty) if ty.concrete().is_none())
                                || matches!(arg, Argument::Const(ConstArgument::Infer(_)))
                        }));
                let mut substitute = Substitute::new(
                    &mut self.checker.typed.types,
                    self.terms,
                    self.checker.graph,
                    site,
                    |def| {
                        if def == self_def {
                            Some(Argument::Type(subject))
                        } else {
                            generics.argument(definition, arguments, def)
                        }
                    },
                );
                if infer {
                    substitute = substitute.collect_projections(&mut pending);
                }
                let value = substitute.apply(ty)?;
                let value = if infer {
                    let nesting = u32::try_from(self.frames.len().saturating_sub(1))?;
                    self.finish_projection_substitution(
                        site,
                        (value, projections::ProjectionSubstitution::Ordinary),
                        pending,
                        (nesting, false, projections::ProjectionInputs::Infer),
                    )?
                } else {
                    value
                };
                Ok(Argument::Type(value))
            }
            Argument::Const(ConstArgument::Parameter(def)) => Ok(generics
                .argument(definition, arguments, def)
                .unwrap_or(default)),
            Argument::Const(_) => Ok(default),
        }
    }
}
