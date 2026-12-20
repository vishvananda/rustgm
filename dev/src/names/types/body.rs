use crate::on_demand::OnDemand;
mod aggregate_expr;
mod annotations;
mod assignment;
mod call;
mod casts;
mod check;
pub(super) mod closure;
mod coercion;
mod comparison;
mod compiler_calls;
mod conditions;
mod constant;
mod copy;
mod defining_uses;
mod generics;
mod infix;
mod inline_assembly;
mod iteration;
mod layout_offset;
mod match_expression;
mod methods;
mod object;
mod opaque;
mod projections;
mod raw_pointer;
pub(super) mod readiness;
mod regions;
pub(super) mod resumable;
mod select;
mod streaming_moves;
mod target_features;
mod traits;
mod transmute;
mod unary;
mod unsize;

use crate::names::types::FactResult;
use crate::names::types::store::length_words;
use crate::source::output_index;
use std::num::NonZeroU32;

use crate::literal::{
    Literal, StringKind,
    number::{FloatType, IntType},
};
use crate::names::{Kind, ModuleId};
use crate::syntax::{ASSIGNMENT, BlockFlavor, COMPARISON};

use super::declarations::Binder;
use super::regions::{Capability, CapabilityCause, Predicate};
use super::store::{NEVER, Primitive, Shape, UNIT};
use super::terms::{Class, Relation, Term, Terms};
use super::{
    Adjustment, AggregateOp, AwaitPlan, BinaryOp, CallDerefChain, Cast, Checker, Children,
    ClosureId, DefId, DerefStep, Error, ExpansionError, FactOffsets, FileId, ForCalls, Function,
    Graph, HashMap, HashSet, MethodCall, Missing, Namespace, NodeId, NodeLink, Operation,
    Parameter, ReborrowKind, Region, RegionCoercion, RegionFact, RegionOrigin, RegionUnit, Result,
    Scalar, ScalarKind, Site, Span, Syntax, Target, TypeId, TypedCrate, Types, UnaryOp, constants,
    declarations, instances, ir, layout, patterns, site_key, store, table_slot, terms,
};

type PatternSelection = (Site, Option<TypeId>);

type DelayedArgumentBorrow = (u32, Option<NonZeroU32>);

const BOOL: TypeId = TypeId::new(2);

#[derive(Clone, Copy)]
struct Value {
    term: Term,
    diverges: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum UnsafeContext {
    Safe,
    Function,
    Block,
}

impl Value {
    fn new(ty: impl Into<Term>) -> Self {
        Self {
            term: ty.into(),
            diverges: false,
        }
    }

    fn never() -> Self {
        Self {
            term: NEVER.into(),
            diverges: true,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ControlKind {
    Block,
    Loop,
    WhileCondition,
    WhileBody,
    ForBody,
}

struct Control {
    site: Site,
    kind: ControlKind,
    expected: Option<Term>,
    ty: Option<(Term, Site)>,
    reference_breaks: Option<(NonZeroU32, NonZeroU32)>,
    contextual_reference: bool,
    reachable_break: bool,
}

struct ReferenceBreak {
    source: Site,
    term: Term,
    next: Option<NonZeroU32>,
}

#[derive(Clone, Copy)]
enum PendingOp {
    Known(Operation<Term>),
    BoundCall(Operation<Term>),
    Cast(Term, Term),
    AssemblyOutput(Term, crate::assembly::OperandKind),
    AssemblyRegister(Term),
    InlineOperand(crate::assembly::template::OperandClass, Term, Option<Term>),
}

#[derive(Clone, Copy)]
enum PendingAdjustment {
    Value(Adjustment<Term>),
    RegionReborrow(Term),
}

#[derive(Clone, Copy)]
struct Reference {
    mutable: bool,
    region: Region,
    referent: Term,
}

impl Reference {
    fn from_shape(shape: Option<Shape<Term>>) -> Option<Self> {
        let Shape::Reference(mutable, region, referent) = shape? else {
            return None;
        };
        Some(Self {
            mutable,
            region,
            referent,
        })
    }
}

#[derive(Clone, Copy)]
struct ReferenceRelation {
    nested_regions: bool,
    unsize: bool,
}

#[derive(Clone, Copy)]
struct AnnotationRoot {
    index: u32,
    capability: CapabilityCause,
    nominal_checked: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ReborrowTarget {
    Join,
    InferredJoin,
    OpaqueJoin,
    Result,
    ExplicitCast,
    ReturnedCast,
    DeferredArgument,
    OpaqueResultArgument,
    OpaqueTypeCapture,
    TraitArgument,
    ProjectedReceiver,
    InferredReceiverArgument,
}

impl ReborrowTarget {
    fn joins(self) -> bool {
        matches!(self, Self::Join | Self::InferredJoin | Self::OpaqueJoin)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CallOperand {
    DeferredBorrow(Site),
    ContextualInput(Site),
    CountedMemoryInput,
}

#[derive(Clone, Copy)]
struct LocalInitializer {
    source: Site,
    read: Option<Term>,
}

#[derive(Default)]
pub(super) struct BodyScratch {
    last_unsizing: Option<(TypeId, TypeId)>,
    completed_body_regions: u32,
    receiver_constructors: Option<Box<HashMap<DefId, Term>>>,
    trait_work: traits::TraitWork,
    deref_targets: Option<Box<declarations::receivers::DerefTargetLookup>>,
    local_projections: declarations::traits::projections::BodyProjections,
    borrowed_family_calls: Option<Box<HashMap<Site, (Term, Term)>>>,
    bound_equation_templates: Option<Box<generics::BoundEquationTemplates>>,
    folded_calls: Option<Box<generics::FoldedCalls>>,
    record_field_storage: Option<Box<projections::RecordFieldStorage>>,
    method_calls: Vec<methods::PendingMethodCall>,
    inherited_fields: OnDemand<Vec<(Site, u32)>>,
    copy_captures: OnDemand<HashSet<TypeId>>,
    opaque_lookups: OnDemand<Vec<methods::OpaqueLookup>>,
    local_storage_views: OnDemand<Vec<select::LocalStorageView>>,
    inherent_path_equalities: OnDemand<Vec<RegionFact>>,
    union_destructor_fields: Option<Box<crate::fasthash::HashSet<Site>>>,
    indexed_references: Option<Box<crate::fasthash::HashSet<Site>>>,
    terms: Terms,
    privacy: Vec<TypeId>,
    retain_template: bool,
    template_types: Vec<TypeId>,
    generic_items: Vec<(Site, Term)>,
    const_bound_work: Option<Box<generics::ConstBoundWork>>,
    transmute_calls: Vec<(Site, Term)>,
    null_argument_calls: OnDemand<Vec<(Site, Term)>>,
    constant_qualifiers: Option<Box<constant::Qualifiers>>,
    deferred_constants: OnDemand<Vec<constant::DeferredConstant>>,
    last_constant_array: Option<(declarations::traits::constants::ConstantUse, Term)>,
    last_dependent_array_field: Option<(TypeId, [u32; 2], Term)>,
    tuple_constant_results: Vec<(Site, TypeId)>,
    pattern_selections: OnDemand<Vec<PatternSelection>>,
    nominal_formation_sites: HashMap<Site, generics::NominalFormationSites>,
    nominal_break_values: Option<Box<HashMap<Site, Vec<Site>>>>,
    callable_uses: Vec<(usize, Term)>,
    deferred_callable_inference: OnDemand<Vec<(Site, Term, Term)>>,
    deferred_comparisons: OnDemand<Vec<(Site, DefId, Term, Term)>>,
    nonproducing: crate::fasthash::HashSet<Site>,
    // One expression can open an implicit deref and a different written callable.
    generic_predicates: HashMap<(Site, DefId), Vec<Predicate>>,
    nominal_quantifier_sources: Option<Box<generics::NominalBindingSources>>,
    inferred_well_formed: Vec<(Site, Term)>,
    template_signatures: HashMap<Term, TypeId>,
    unopened_projected_items: Option<Box<crate::fasthash::HashSet<Term>>>,
    repeat_operands: Vec<(Site, Site, Term)>,
    empty_repeats: Vec<(Site, Term, Term, Option<NonZeroU32>)>,
    privacy_patterns: Vec<(Site, Term)>,
    discards: Vec<(Site, Term)>,
    annotations: Vec<(Site, Term)>,
    annotation_roots: Vec<AnnotationRoot>,
    nodes: Vec<(Site, Term)>,
    local_types: Vec<(DefId, Term)>,
    operations: Vec<(Site, PendingOp)>,
    deref_steps: Vec<DerefStep<Term>>,
    raw_dereferences: Option<Box<crate::fasthash::HashSet<Site>>>,
    inferred_pointer_casts: OnDemand<Vec<u32>>,
    for_calls: Vec<ForCalls<Term>>,
    await_plans: Vec<AwaitPlan<Term>>,
    infix: Vec<Infix>,
    place_steps: Vec<(Site, call::PlaceDemand)>,
    place_calls: Vec<call::PlaceCall>,
    adjustments: Vec<(Site, PendingAdjustment, Term)>,
    outer_reborrows: Vec<(u32, Term)>,
    region_coercions: Vec<(Site, Term, Term, RegionCoercion)>,
    call_coercions: Vec<std::ops::Range<usize>>,
    pending_variadic_arguments: Vec<(Site, Term)>,
    object_arguments: Option<Box<call::ObjectArguments>>,
    unsizing_values: OnDemand<Vec<coercion::UnsizingValue>>,
    deferred_call_borrows: Vec<u32>,
    opaque_result_borrows: OnDemand<Vec<u32>>,
    opaque_capture_uses: Option<Box<opaque::CaptureUses>>,
    bound_calls: Option<Box<call::BoundCallWork>>,
    delayed_argument_borrows: OnDemand<Vec<DelayedArgumentBorrow>>,
    local_input_borrows: Vec<u32>,
    tuple_call_inputs: Option<Box<HashMap<Site, Term>>>,
    local_input_children: Vec<Term>,
    substitutions: super::regions::substitute::Substituter,
    region_types: super::regions::types::Walk,
    call_binders: Vec<Region>,
    call_substitution: declarations::generics::substitute::Scratch,
    opaque_results: Vec<(u32, Term)>,
    compound_opaques: Option<Box<opaque::CompoundOpaques>>,
    recursive_opaques: crate::fasthash::HashSet<u32>,
    call_captures: Vec<(u32, Region)>,
    callable_local: Option<Box<regions::CallableLocal>>,
    call_result_captures: crate::fasthash::HashSet<u32>,
    specialized_arguments: HashMap<TypeId, Vec<Option<regions::SelectedArgument>>>,
    branch_items: crate::fasthash::HashSet<TypeId>,
    mixed_item_results: crate::fasthash::HashSet<TypeId>,
    early_item_calls: HashMap<DefId, Vec<regions::ItemCall>>,
    early_item_arguments: Vec<(Site, Term)>,
    literals: Vec<PendingLiteral>,
    locals: HashMap<DefId, Term>,
    controls: Vec<Control>,
    reference_breaks: Vec<ReferenceBreak>,
    labels: HashMap<DefId, usize>,
    sized: Vec<(Site, Term, bool)>,
    selection: select::Selection,
    condition_search: Vec<Site>,
    condition_operands: Vec<(Site, Site)>,
    join_operands: Vec<(Site, Term)>,
    guard_bindings: crate::fasthash::HashSet<DefId>,
    guard_binding_stack: Vec<DefId>,
    // Values of `&mut` guard bindings, each with the adjustment count at the
    // read. A reference coercion reborrows through such a binding.
    guard_reads: Vec<(Site, usize)>,
    transfer_seen: bool,
    pending_closures: Vec<closure::Pending>,
    inline_closure_outputs: OnDemand<std::collections::BTreeMap<u32, closure::InlineOutput>>,
    late_closure_inputs: Option<Box<closure::LateInputs>>,
    pending_environments: Option<Box<closure::PendingEnvironments>>,
    wildcard_fields: Vec<AggregateOp>,
    closure_spare: Option<Box<BodyScratch>>,
    capture_uses: Option<Box<closure::CaptureUses>>,
    captured_calls: Option<Box<HashMap<Site, Term>>>,
    closure_body: bool,
    closure_parent: Option<DefId>,
    closure_contract_owner: Option<DefId>,
    // An impl lifetime records its lexical slot plus one. A receiver
    // type argument may instead supply a caller inference slot.
    callback_receiver_regions: Option<Box<HashMap<NonZeroU32, Option<NonZeroU32>>>>,
    target_feature_owner: Option<DefId>,
    closure_arguments: Option<store::List>,
    closure_names: Option<declarations::ClosureNames>,
}

struct Infix {
    site: Site,
    op: BinaryOp,
    left: Site,
    right: Site,
}

struct PendingLiteral {
    site: Site,
    id: u32,
    term: Term,
    negative: bool,
}

#[derive(Default)]
struct ConstArgumentContext {
    legacy: bool,
    needs_substitution: bool,
    in_discriminant: bool,
}

#[derive(Default)]
struct DeferredChecks {
    field_borrow: bool,
    const_dispatch: bool,
}

#[derive(Default)]
struct ExecutionContext {
    propagates_unwind: bool,
    const_function: bool,
}

struct Body<'a, 'g> {
    checker: &'a mut Checker<'g>,
    scratch: &'a mut BodyScratch,
    regions: RegionUnit,
    direct_callee: Option<Site>,
    direct_closure_inputs: Option<(Site, Box<[Option<TypeId>]>)>,
    consuming_callback: Option<Site>,
    deferred_closure_inputs: Option<Box<HashMap<DefId, (Site, TypeId)>>>,
    closure_lexical: Option<closure::Lexical<'a>>,
    wildcard_upvar: Option<(DefId, Term)>,
    constructor_hint: Option<(Site, Term)>,
    direct_receiver: Option<methods::ReceiverContext>,
    cast_operand: Option<Site>,
    item_context: Option<regions::ItemContext>,
    call_operand: Option<CallOperand>,
    local_initializer: Option<LocalInitializer>,
    negated_operand: Option<Site>,
    aggregate_callable_context: Option<(Site, call::CallTemplate)>,
    deferred: DeferredChecks,
    enclosing_record: Option<(Site, Term)>,
    deferred_pointer_result: Option<Site>,
    opened_capture: Option<(TypeId, TypeId)>,
    forwarded_family: Option<regions::forwarded::Family>,
    module: ModuleId,
    return_type: Option<Term>,
    suspension: resumable::Suspension,
    enclosing_resumables: OnDemand<Vec<DefId>>,
    opaque_return: Option<(DefId, TypeId)>,
    named_opaque_definition: Option<Box<defining_uses::Definition>>,
    scoped_self: Option<(DefId, TypeId)>,
    inherent_owner: Option<DefId>,
    trait_owner: Option<DefId>,
    binder: Option<Binder>,
    universal_slots: u32,
    depth: usize,
    local_writes: usize,
    unsafe_context: UnsafeContext,
    execution: ExecutionContext,
    raw_address_direct: Option<Site>,
    field_write: Option<Site>,
    union_write: Option<Site>,
    const_query: bool,
    const_argument: ConstArgumentContext,
    const_value_demand: Option<aggregate_expr::ValueDemand>,
    // A folded const argument can still contribute a checked body to LowIR numbering.
    initializer: Option<DefId>,
    inline_parent: Option<Site>,
    inferred_inline_output: Option<Site>,
    inline_control_start: usize,
    retain_dependencies: bool,
    last_direct_dependency: Option<DefId>,
}

impl<'a, 'g> Body<'a, 'g> {
    fn new(
        checker: &'a mut Checker<'g>,
        scratch: &'a mut BodyScratch,
        root: Site,
        module: ModuleId,
        return_type: Option<Term>,
        binder: Option<Binder>,
    ) -> Self {
        scratch.terms.reset();
        scratch.terms.never_fallback = if checker.graph.edition() >= crate::edition::Edition::E2024
        {
            NEVER
        } else {
            UNIT
        };
        if let Some(calls) = &mut scratch.captured_calls {
            calls.clear();
        }
        scratch.closure_parent = None;
        scratch.closure_contract_owner = None;
        if let Some(regions) = &mut scratch.callback_receiver_regions {
            regions.clear();
        }
        scratch.target_feature_owner = None;
        scratch.closure_arguments = None;
        scratch.closure_names = None;
        scratch.last_unsizing = None;
        scratch.last_constant_array = None;
        scratch.bound_equation_templates = None;
        scratch.folded_calls = None;
        scratch.last_dependent_array_field = None;
        scratch.trait_work.clear();
        scratch.template_signatures.clear();
        if let Some(items) = &mut scratch.unopened_projected_items {
            items.clear();
        }
        if let Some(calls) = &mut scratch.local_projections.captured_signature_calls {
            calls.sites.clear();
            calls.items.clear();
        }
        scratch.generic_predicates.clear();
        scratch.local_projections.clear_ready_equations();
        scratch.nominal_formation_sites.clear();
        if let Some(values) = &mut scratch.nominal_break_values {
            values.clear();
        }
        scratch.locals.clear();
        if let Some(calls) = scratch.null_argument_calls.get_mut() {
            calls.clear();
        }
        if let Some(constructors) = &mut scratch.receiver_constructors {
            constructors.clear();
        }
        scratch.specialized_arguments.clear();
        scratch.branch_items.clear();
        scratch.mixed_item_results.clear();
        scratch.early_item_calls.clear();
        scratch.early_item_arguments.clear();
        scratch.nonproducing.clear();
        scratch.call_coercions.clear();
        scratch.place_steps.clear();
        scratch.place_calls.clear();
        if let Some(indices) = &mut scratch.indexed_references {
            indices.clear();
        }
        scratch.deref_steps.clear();
        if let Some(raw) = &mut scratch.raw_dereferences {
            raw.clear();
        }
        scratch.deferred_call_borrows.clear();
        if let Some(borrows) = scratch.opaque_result_borrows.get_mut() {
            borrows.clear();
        }
        if let Some(uses) = &mut scratch.opaque_capture_uses {
            uses.clear();
        }
        if let Some(lookups) = scratch.opaque_lookups.get_mut() {
            lookups.clear();
        }
        if let Some(copies) = scratch.copy_captures.get_mut() {
            copies.clear();
        }
        if let Some(fields) = scratch.inherited_fields.get_mut() {
            fields.clear();
        }
        if let Some(locals) = scratch.local_storage_views.get_mut() {
            locals.clear();
        }
        if let Some(calls) = &mut scratch.bound_calls {
            calls.clear();
        }
        if let Some(borrows) = scratch.delayed_argument_borrows.get_mut() {
            borrows.clear();
        }
        scratch.local_input_borrows.clear();
        if let Some(inputs) = &mut scratch.tuple_call_inputs {
            inputs.clear();
        }
        scratch.transfer_seen = false;
        if let Some(targets) = &mut scratch.deref_targets {
            targets.clear();
        }
        let regions = if let Some(signature) = checker.body_regions.signatures.remove(&root) {
            scratch
                .trait_work
                .adopt_signature_aliases(signature.alias_count);
            if signature.facts.is_empty() && signature.alias_count != 0 {
                checker.typed.regions.extend(
                    declarations::generics::SignatureRegions::alias_facts(
                        root,
                        signature.alias_count,
                    ),
                );
            } else {
                checker.retain_callable_annotation_indices(&signature.facts);
                checker.typed.regions.extend_from_slice(&signature.facts);
            }
            checker.typed.contracts.uses.extend(
                signature
                    .requirements
                    .iter()
                    .map(|&(site, predicate)| (root, site, predicate)),
            );
            RegionUnit {
                root,
                next: signature.next,
            }
        } else {
            RegionUnit::new(root)
        };
        Self::with_regions(checker, scratch, regions, module, return_type, binder)
    }

    fn with_regions(
        checker: &'a mut Checker<'g>,
        scratch: &'a mut BodyScratch,
        regions: RegionUnit,
        module: ModuleId,
        return_type: Option<Term>,
        binder: Option<Binder>,
    ) -> Self {
        let retain_dependencies = checker.for_lowir
            && (checker.graph.source_options.bodies.portable
                || !checker.typed.templates.is_empty()
                // Evaluating an imported const body can discover a constructor
                // callback after the client's ordinary bodies have been checked.
                || checker.graph.metadata.is_some() && !checker.typed.initializers.is_empty()
                // A call in this body may load the first portable method.
                || checker.has_pending_methods()
                || checker.graph.has_comparison_methods()
                || checker.graph.slice_length.is_some()
                || checker.graph.pointer_add.is_some()
                || !checker.graph.assignments.is_empty()
                || checker.typed.body_features.direct_source_call
                || checker.typed.traits.constants.is_some()
                || checker.graph.imports_primitive_members()
                || checker.graph.syntax_features.trait_objects && checker.graph.call_traits.is_some()
                || checker.typed.types.has_object_types()
                    && !checker.typed.aggregates.destructors.is_empty());
        Self {
            checker,
            scratch,
            regions,
            direct_callee: None,
            direct_closure_inputs: None,
            consuming_callback: None,
            deferred_closure_inputs: None,
            closure_lexical: None,
            wildcard_upvar: None,
            constructor_hint: None,
            direct_receiver: None,
            cast_operand: None,
            item_context: None,
            call_operand: None,
            local_initializer: None,
            negated_operand: None,
            aggregate_callable_context: None,
            deferred: DeferredChecks::default(),
            enclosing_record: None,
            deferred_pointer_result: None,
            opened_capture: None,
            forwarded_family: None,
            module,
            return_type,
            suspension: resumable::Suspension::None,
            enclosing_resumables: OnDemand::default(),
            opaque_return: None,
            named_opaque_definition: None,
            scoped_self: None,
            inherent_owner: None,
            trait_owner: None,
            binder,
            universal_slots: 0,
            depth: 0,
            local_writes: 0,
            unsafe_context: UnsafeContext::Safe,
            execution: ExecutionContext::default(),
            raw_address_direct: None,
            field_write: None,
            union_write: None,
            const_query: false,
            const_argument: ConstArgumentContext::default(),
            const_value_demand: None,
            initializer: None,
            inline_parent: None,
            inferred_inline_output: None,
            inline_control_start: 0,
            retain_dependencies,
            last_direct_dependency: None,
        }
    }

    fn region_var(&mut self, source: Site, origin: RegionOrigin) -> Region {
        self.regions
            .fresh(&mut self.checker.typed.regions, source, origin)
    }

    fn resolve_term(&mut self, term: Term) -> Result<TypeId> {
        let ty = self
            .scratch
            .terms
            .finish(&mut self.checker.typed.types, term)
            .map_err(|failure| {
                if failure == terms::Failure::Unresolved
                    && let Some(error) = self.unresolved_closure_cast(term)
                {
                    return error;
                }
                self.checker.error(self.regions.root, failure.message())
            })?;
        if self.scratch.retain_template && self.checker.typed.types.has_parameters(ty) {
            self.scratch.template_types.push(ty);
        }
        Ok(ty)
    }

    fn finish_term(&mut self, term: Term) -> Result<TypeId> {
        let ty = self.resolve_term(term)?;
        if self.const_query {
            self.checker.require_const_type_properties(ty)?;
            if self.checker.for_lowir
                && self.initializer.is_none()
                && !self.const_argument.needs_substitution
            {
                self.const_argument.needs_substitution = self.checker.typed.types.has_regions(ty);
            }
        }
        Ok(ty)
    }

    fn finish(&mut self) -> Result<()> {
        self.finish_inline_closure_outputs()?;
        self.finish_inferred_pointer_casts()?;
        self.scratch.reference_breaks.clear();
        self.finish_parent_opaque_calls();
        self.finish_family_trait_invocations();
        self.publish_named_alias_scopes();
        self.infer_opaque_output_equalities()?;
        self.finish_outer_signature_premises()?;
        self.finish_deferred_callable_inference()?;
        self.infer_numeric_comparisons()?;
        self.finish_capture_formations()?;
        self.finish_projection_and_callable_types()?;
        self.finish_deferred_object_arguments()?;
        self.finish_unsizing_values()?;
        self.finish_inherent_path_equalities();
        if self.checker.listing.semantics {
            self.finish_local_input_borrows()?;
            self.retain_exclusive_receiver_lookups()?;
        }
        self.finish_repeats()?;
        self.collect_returned_record_formations()?;
        self.finish_local_storage_views()?;
        self.finish_opaque_lookups()?;
        self.finish_generic_items()?;
        self.finish_transmute_calls()?;
        self.finish_null_argument_calls()?;
        self.finish_quantified()?;
        self.finish_explicit_projection_aliases();
        // Callable predicates can instantiate additional projections. Their
        // requests still refer to the terms and assumptions of this body.
        self.finish_local_projections()?;
        self.finish_quantified()?;
        self.solve_queued_traits()?;
        self.finish_deferred_constants()?;
        self.finish_record_formation_aliases();
        self.finish_opaque_return()?;
        self.finish_named_opaque_definitions()?;
        self.prepare_assumed_call_comparisons()?;
        self.finish_assumed_call_comparisons()?;
        self.finish_projection_equalities()?;
        self.finish_method_calls()?;
        self.finish_capture_environments()?;
        for index in 0..self.scratch.privacy_patterns.len() {
            let (site, term) = self.scratch.privacy_patterns[index];
            let ty = self.finish_term(term)?;
            self.check_privacy(site, ty)?;
        }
        self.scratch.privacy_patterns.clear();
        let mut projected_discards = None;
        for index in 0..self.scratch.discards.len() {
            let (site, term) = self.scratch.discards[index];
            let ty = self.finish_term(term)?;
            let projected = self
                .checker
                .attributes
                .as_mut()
                .ok_or(Missing("checked attributes"))?
                .checks_projected_discard(self.checker.graph, &self.checker.typed, site, ty);
            let contracts = if projected {
                self.prepare_trait_assumptions()?;
                let caller = &self.scratch.trait_work.assumptions;
                let (seen, contracts) = projected_discards
                    .get_or_insert_with(|| {
                        Box::new((
                            crate::fasthash::HashSet::default(),
                            declarations::traits::Assumptions::default(),
                        ))
                    })
                    .as_mut();
                if seen.insert(ty) {
                    contracts.extend_discard_contracts(self.checker, site, ty, caller)?;
                }
                Some(&*contracts)
            } else {
                None
            };
            let attributes = self
                .checker
                .attributes
                .as_mut()
                .ok_or(Missing("checked attributes"))?;
            attributes.discard_type(
                self.checker.graph,
                &self.checker.typed,
                self.module,
                site,
                (ty, contracts),
            )?;
            attributes.discard(self.checker.graph, &self.checker.references, site)?;
        }
        self.scratch.discards.clear();
        for index in 0..self.scratch.sized.len() {
            let (site, term, requires_sized) = self.scratch.sized[index];
            let ty = self.finish_term(term)?;
            self.checker.prepare_storage_use(ty)?;
            if !self.body_storage_formed(ty) {
                let annotation = match self.checker.syntax(site) {
                    Syntax::Let {
                        ty: Some(annotation),
                        ..
                    } if self.checker.for_lowir => site.child(annotation),
                    _ => site,
                };
                return Err(self
                    .checker
                    .error(annotation, "body uses an ill-formed type"));
            }
            if requires_sized
                && !self.checker.typed.types.sized(ty)
                && !(self.checker.graph.has_source_sysroot()
                    && self.checker.typed.types.has_parameters(ty)
                    && self.scoped_storage_formation([(ty, true)]))
            {
                if self.checker.typed.types.contains_projection(ty) {
                    self.require_capability(
                        self.regions.root,
                        ty,
                        Capability::Sized,
                        CapabilityCause::LocalBinding,
                    )?;
                    continue;
                }
                return Err(self
                    .checker
                    .error(self.regions.root, "local bindings must be sized"));
            }
        }
        self.scratch.sized.clear();
        let mut scoped_call_signature = None;
        for index in 0..self.scratch.operations.len() {
            let (site, op) = self.scratch.operations[index];
            let operation = match op {
                PendingOp::Known(Operation::Unary(op, term, literal)) => {
                    let operand = self.finish_term(term)?;
                    let kind = self.checker.typed.types.get(operand);
                    let valid = match op {
                        UnaryOp::Negate => {
                            matches!(kind, Shape::Primitive(Primitive::Float(_)))
                                || matches!(kind, Shape::Primitive(Primitive::Integer(int)) if int.is_signed())
                        }
                        UnaryOp::Not => matches!(
                            kind,
                            Shape::Primitive(Primitive::Bool | Primitive::Integer(_))
                        ),
                        _ => false,
                    };
                    if !valid {
                        return Err(self
                            .checker
                            .error(site, "unary operator is not defined for this scalar type"));
                    }
                    Operation::Unary(op, operand, literal)
                }
                PendingOp::Known(Operation::Borrow(mutable)) => Operation::Borrow(mutable),
                PendingOp::Known(Operation::RawAddress { mutable, readdress }) => {
                    Operation::RawAddress { mutable, readdress }
                }
                PendingOp::Known(Operation::IndexDynamic) => Operation::IndexDynamic,
                PendingOp::Known(Operation::IndexRange(receiver, first, count)) => {
                    Operation::IndexRange(
                        self.finish_term(receiver)?,
                        self.finish_deref_steps(first, count)?,
                        count,
                    )
                }
                PendingOp::Known(Operation::IndexDeref(first, count, dynamic)) => {
                    Operation::IndexDeref(self.finish_deref_steps(first, count)?, count, dynamic)
                }
                PendingOp::Known(Operation::Dereference(reference)) => {
                    Operation::Dereference(self.finish_term(reference)?)
                }
                PendingOp::Known(Operation::Binary(op, left, right)) => {
                    let (left, right) = (self.finish_term(left)?, self.finish_term(right)?);
                    if !self.valid_binary(op, left) {
                        let message = match self.checker.typed.types.get(left) {
                            Shape::Opaque(..) if op.precedence() == COMPARISON => {
                                declarations::traits::UNSATISFIED
                            }
                            Shape::Aggregate(..) if self.checker.for_lowir => {
                                "operation requires a scalar type"
                            }
                            _ => "binary operator is not defined for these scalar types",
                        };
                        return Err(self.checker.error(site, message));
                    }
                    Operation::Binary(op, left, right)
                }
                PendingOp::Known(Operation::Assign(def, op, left, right)) => {
                    let (left, right) = (self.finish_term(left)?, self.finish_term(right)?);
                    self.check_assignment_storage(site, left)?;
                    if op != BinaryOp::Assign && !self.valid_binary(op, left) {
                        return Err(self
                            .checker
                            .error(site, "compound assignment is not defined for these types"));
                    }
                    Operation::Assign(def, op, left, right)
                }
                PendingOp::Known(Operation::AssignProject(op, left, right)) => {
                    let (left, right) = (self.finish_term(left)?, self.finish_term(right)?);
                    self.check_assignment_storage(site, left)?;
                    if op != BinaryOp::Assign && !self.valid_binary(op, left) {
                        return Err(self
                            .checker
                            .error(site, "compound assignment is not defined for these types"));
                    }
                    Operation::AssignProject(op, left, right)
                }
                PendingOp::Known(Operation::IndexCall(item, signature, first, count)) => {
                    let first = if count == 0 {
                        0
                    } else {
                        self.finish_deref_steps(first, count)?
                    };
                    Operation::IndexCall(
                        self.finish_term(item)?,
                        self.finish_term(signature)?,
                        first,
                        count,
                    )
                }
                PendingOp::Known(Operation::DerefCall(step)) => {
                    Operation::DerefCall(self.finish_deref_steps(step, 1)?)
                }
                PendingOp::Known(Operation::FieldDeref(selection, first, count)) => {
                    Operation::FieldDeref(selection, self.finish_deref_steps(first, count)?, count)
                }
                PendingOp::Known(Operation::OperatorCall(item, signature)) => {
                    Operation::OperatorCall(self.finish_term(item)?, self.finish_term(signature)?)
                }
                PendingOp::Known(Operation::ComparisonCall(item, signature)) => {
                    Operation::ComparisonCall(self.finish_term(item)?, self.finish_term(signature)?)
                }
                PendingOp::Known(Operation::For(index)) => Operation::For(self.finish_for(index)?),
                PendingOp::Known(Operation::Generator) => Operation::Generator,
                PendingOp::Known(Operation::Coroutine) => Operation::Coroutine,
                PendingOp::Known(Operation::AsyncBlock) => Operation::AsyncBlock,
                PendingOp::Known(Operation::Await(index)) => {
                    Operation::Await(self.finish_await(index)?)
                }
                PendingOp::Known(Operation::CompoundCall(item, borrow)) => {
                    self.finish_compound_assignment(site, item, borrow)?
                }
                PendingOp::Known(
                    operation @ (Operation::Call(_)
                    | Operation::CallDeref(..)
                    | Operation::CallBorrow(..)
                    | Operation::CallDerefChain(..)
                    | Operation::CallBorrowDerefChain(..)
                    | Operation::MethodDeref(..)),
                ) => {
                    self.finish_call_operation(site, operation, false, &mut scoped_call_signature)?
                }
                PendingOp::BoundCall(operation) => {
                    self.finish_call_operation(site, operation, true, &mut scoped_call_signature)?
                }
                PendingOp::Known(Operation::Predicate) => Operation::Predicate,
                PendingOp::Known(Operation::Aggregate(op)) => Operation::Aggregate(op),
                PendingOp::Known(Operation::ClosureMention) => Operation::ClosureMention,
                PendingOp::Known(Operation::ConstantRepeat) => Operation::ConstantRepeat,
                PendingOp::Known(Operation::Cast(kind, source, target)) => {
                    self.finish_known_cast(site, kind, source, target)?
                }
                PendingOp::AssemblyOutput(term, kind) => {
                    let ty = self.finish_term(term)?;
                    self.check_assembly_value(site, ty.into(), kind)?;
                    continue;
                }
                PendingOp::AssemblyRegister(term) => {
                    let ty = self.finish_term(term)?;
                    self.check_general_register(site, ty)?;
                    continue;
                }
                PendingOp::Known(Operation::AssemblySymbol(def)) => Operation::AssemblySymbol(def),
                PendingOp::InlineOperand(class, input, output) => {
                    let input = self.finish_term(input)?;
                    let output = output.map(|term| self.finish_term(term)).transpose()?;
                    super::assembly::check_source_operand(
                        self.checker.graph,
                        &self.checker.typed,
                        class,
                        input,
                        output,
                    )
                    .map_err(|message| self.checker.error(site, message))?;
                    continue;
                }
                PendingOp::Cast(source, target) => {
                    let source = self.finish_term(source)?;
                    if source == NEVER {
                        let Syntax::Cast(operand, _) = self.checker.syntax(site) else {
                            unreachable!()
                        };
                        self.coerce(source.into(), target, site.child(operand), site)?;
                        continue;
                    }
                    let target = self.finish_term(target)?;
                    let kind = self.cast_kind(site, source, target)?;
                    Operation::Cast(kind, source, target)
                }
            };
            self.checker.typed.operations.push((site, operation));
        }
        self.scratch.operations.clear();
        if let Some(fields) = &mut self.scratch.union_destructor_fields {
            fields.clear();
        }
        self.scratch.for_calls.clear();
        self.scratch.await_plans.clear();
        // Raw cast classification can request a projected pointee tail.
        self.finish_local_projections()?;
        self.finish_call_argument_borrows()?;
        self.finish_variadic_arguments()?;
        for index in 0..self.scratch.literals.len() {
            let PendingLiteral {
                site,
                id,
                term,
                negative,
            } = self.scratch.literals[index];
            let ty = self.finish_term(term)?;
            self.materialize(site, id, ty, negative)?;
        }
        self.scratch.literals.clear();
        self.finish_annotations()?;
        self.solve_queued_traits()?;
        self.finish_record_result_aliases()?;
        for index in 0..self.scratch.local_types.len() {
            let (def, term) = self.scratch.local_types[index];
            self.checker.typed.definitions[def.index()] = Some(self.finish_term(term)?);
        }
        // A nested reborrow has an outer adjustment whose type must be
        // available before the final coercion type is published.
        if self.checker.inspect_traits && self.scratch.outer_reborrows.is_empty() {
            self.finish_region_coercions()?;
        }
        for index in 0..self.scratch.nodes.len() {
            let (site, term) = self.scratch.nodes[index];
            let ty = self.finish_term(term)?;
            self.check_privacy(site, ty)?;
            self.checker.typed.record(site, ty);
        }
        self.retain_body_copies()?;
        self.scratch.method_calls.clear();
        self.retain_body_const_drops()?;
        self.scratch.local_types.clear();
        self.scratch.nodes.clear();
        self.finish_adjustments()?;
        self.finish_region_coercions()?;
        self.finish_selection()?;
        self.finish_storage_outlives()?;
        self.publish_pattern_selections()?;
        self.scratch.completed_body_regions = self
            .scratch
            .completed_body_regions
            .max(self.regions.next.get() - 1);
        Ok(())
    }

    fn body_storage_formed(&self, ty: TypeId) -> bool {
        let typed = &self.checker.typed;
        typed.types.well_formed(ty)
            || (self.checker.for_lowir
                && typed.types.has_parameters(ty)
                && self.scoped_storage_formation([(ty, false)]))
    }

    fn scoped_storage_formation(&self, roots: impl IntoIterator<Item = (TypeId, bool)>) -> bool {
        self.checker
            .typed
            .storage_formation(roots, |ty| self.assumes_sized(ty))
    }

    fn assumes_sized(&self, needed: TypeId) -> bool {
        self.scratch
            .trait_work
            .assumptions
            .implied
            .iter()
            .any(|(_, premise)| {
                matches!(premise, Predicate::Capability(ty, capability, _)
                if *ty == needed && capability.implies(Capability::Sized))
            })
    }

    fn finish_adjustments(&mut self) -> Result<()> {
        let mut outer_index = 0;
        for index in 0..self.scratch.adjustments.len() {
            let (site, adjustment, term) = self.scratch.adjustments[index];
            let target = self.finish_term(term)?;
            if let Some(&(position, outer)) = self.scratch.outer_reborrows.get(outer_index)
                && position as usize == index
            {
                self.finish_term(outer)?;
                outer_index += 1;
            }
            let adjustment = match adjustment {
                PendingAdjustment::RegionReborrow(borrow) => {
                    self.finish_term(borrow)?;
                    continue;
                }
                PendingAdjustment::Value(adjustment) => match adjustment {
                    Adjustment::Never => Adjustment::Never,
                    Adjustment::FunctionPointer => Adjustment::FunctionPointer,
                    Adjustment::RawPointer => Adjustment::RawPointer,
                    Adjustment::Dereference => Adjustment::Dereference,
                    Adjustment::DerefCall(step) => {
                        Adjustment::DerefCall(self.finish_deref_steps(step, 1)?)
                    }
                    Adjustment::Unsize(path) => Adjustment::Unsize(path),
                    Adjustment::Equality => Adjustment::Equality,
                    Adjustment::Reborrow(borrow, unsize) => {
                        Adjustment::Reborrow(self.finish_term(borrow)?, unsize)
                    }
                },
            };
            // Pattern output needs the canonical types and region records.
            if !self.checker.flow.patterns {
                self.checker
                    .typed
                    .adjustments
                    .push((site, adjustment, target));
            }
        }
        self.scratch.adjustments.clear();
        self.scratch.outer_reborrows.clear();
        Ok(())
    }

    fn relate(
        &mut self,
        left: Term,
        right: Term,
        relation: Relation,
        diagnostic: Site,
    ) -> Result<bool> {
        self.relate_at(left, right, relation, (diagnostic, None))
    }

    fn relate_at(
        &mut self,
        left: Term,
        right: Term,
        relation: Relation,
        (diagnostic, origin): (Site, Option<Site>),
    ) -> Result<bool> {
        let comparison = if relation == Relation::Coerce
            && self.checker.for_lowir
            && self.checker.graph.has_source_sysroot()
        {
            Relation::CoerceObjectRegions
        } else {
            relation
        };
        self.scratch
            .terms
            .relate(
                &self.checker.typed.types,
                left,
                right,
                comparison,
                self.checker.flow.regions,
            )
            .map_err(|failure| {
                let types = &self.checker.typed.types;
                let unresolved_result = |term| matches!(term, Some(Shape::Projection(..)));
                let left_shape = self.scratch.terms.shape(types, left);
                let right_shape = self.scratch.terms.shape(types, right);
                let left_projection = unresolved_result(left_shape);
                let right_projection = unresolved_result(right_shape);
                let missing_equality = left_projection != right_projection
                    || left_projection && self.checker.has_associated_equations()
                    || self.checker.for_lowir
                        && diagnostic == self.regions.root
                        && self.scratch.terms.projection_mismatch;
                let mismatch = failure == terms::Failure::Mismatch;
                let opaque_projection =
                    mismatch && self.unresolved_trait_opaque_result(left_shape, right_shape);
                let message = if mismatch && relation == Relation::CallPremise {
                    declarations::traits::UNSATISFIED
                } else if mismatch && missing_equality {
                    "body types require a provable associated-result equality"
                } else if opaque_projection {
                    terms::Failure::OpaqueProjection.message()
                } else {
                    failure.message()
                };
                let cause = origin
                    .filter(|_| {
                        self.checker.for_lowir
                            && mismatch
                            && !missing_equality
                            && !opaque_projection
                    })
                    .and_then(|origin| {
                        self.branch_component_failure(left, right, diagnostic, origin)
                    })
                    .unwrap_or(diagnostic);
                self.checker.error(cause, message)
            })?;
        let pairs = &self.scratch.terms.region_pairs;
        self.checker
            .typed
            .regions
            .extend(
                self.scratch
                    .terms
                    .object_equalities()
                    .iter()
                    .map(|&(left, right)| {
                        RegionFact::equality(self.regions.root, diagnostic, left, right)
                    }),
            );
        if matches!(relation, Relation::Equal | Relation::CallPremise) {
            let record_scope = !pairs.is_empty() && self.body_projected_record_result().is_some();
            let work = &self.scratch.trait_work;
            self.checker
                .typed
                .regions
                .extend(pairs.iter().filter_map(|&(left, right)| {
                    let redundant = record_scope
                        && (left != right)
                        && (work.universal_alias(left) == right
                            || work.universal_alias(right) == left);
                    (!redundant).then(|| {
                        RegionFact::equality(self.regions.root, self.regions.root, left, right)
                    })
                }));
        }
        Ok(!pairs.is_empty() || self.scratch.terms.binders_changed)
    }

    fn unify(&mut self, left: Term, right: Term, diagnostic: Site) -> Result<()> {
        self.relate(left, right, Relation::Equal, diagnostic)?;
        Ok(())
    }

    fn is_never(&mut self, term: Term) -> bool {
        self.scratch.terms.root(term).concrete() == Some(NEVER)
    }

    fn shape(&mut self, term: Term) -> (Term, Option<Shape<Term>>) {
        let root = self.scratch.terms.root(term);
        (
            root,
            self.scratch.terms.shape(&self.checker.typed.types, root),
        )
    }

    fn adjusted(&mut self, site: Site, kind: Adjustment<Term>, target: Term) {
        self.scratch
            .adjustments
            .push((site, PendingAdjustment::Value(kind), target));
    }

    fn expect(
        &mut self,
        site: Site,
        expected: Term,
        diagnostic: Site,
        reachable: bool,
    ) -> Result<Value> {
        let value = self.expression_with_expected(site, expected, reachable)?;
        self.coerce(value.term, expected, site, diagnostic)?;
        Ok(value)
    }

    fn expression_with_expected(
        &mut self,
        site: Site,
        expected: Term,
        reachable: bool,
    ) -> Result<Value> {
        let context = self.begin_item_context(site, expected, false);
        let value = self.expression(site, Some(expected), reachable);
        self.item_context = context;
        value
    }

    fn record(&mut self, site: Site, term: Term, binding: Option<DefId>, control: Option<NodeId>) {
        self.scratch.nodes.push((site, term));
        if let Some(binding) = binding {
            self.checker
                .typed
                .links
                .push((site, NodeLink::Binding(binding)));
        }
        if let Some(control) = control {
            self.checker
                .typed
                .links
                .push((site, NodeLink::Control(control)));
        }
    }

    fn simple(&mut self, site: Site, value: Value) -> Value {
        self.record(site, value.term, None, None);
        value
    }

    fn expression(&mut self, site: Site, hint: Option<Term>, reachable: bool) -> Result<Value> {
        self.expression_in_context(site, hint, reachable, false)
    }

    fn expression_in_context(
        &mut self,
        site: Site,
        hint: Option<Term>,
        reachable: bool,
        place: bool,
    ) -> Result<Value> {
        // Flat infix syntax can be deeper than the parser's nesting limit.
        if self.depth == 256 {
            return Err(self
                .checker
                .error(site, "body inference work budget exhausted"));
        }
        self.depth += 1;
        let result = self
            .expression_node(site, hint, reachable, place)
            .and_then(|mut value| {
                if let Some(hint) = hint
                    && let Some(target) = self.recursive_result(site, value.term, hint)?
                {
                    value.term = target;
                }
                if !place && self.scratch.capture_uses.is_some() {
                    self.capture_access(site, value.term, closure::CaptureAccess::Consume)?;
                }
                Ok(value)
            });
        self.depth -= 1;
        if self.retain_dependencies && (!reachable || result.as_ref().is_ok_and(|v| v.diverges)) {
            self.scratch.nonproducing.insert(site);
        }
        result
    }

    fn expression_node(
        &mut self,
        site: Site,
        hint: Option<Term>,
        reachable: bool,
        place: bool,
    ) -> Result<Value> {
        let child = |id| site.child(id);

        let value = match self.checker.syntax(site) {
            Syntax::Literal(id) => self.literal(site, id)?,
            Syntax::Name | Syntax::Path(..) => {
                if let Some(value) = self.projected_value_path(site, place, reachable)? {
                    value
                } else if let Some(value) = self.associated_constant_path(
                    site,
                    hint,
                    constant::ConstantContext::Expression { reachable },
                )? {
                    value
                } else {
                    self.path(site, hint, place, reachable)?
                }
            }
            Syntax::Qualified(ty, None, path) => {
                self.qualified_value(site, child(ty), child(path), place, reachable)?
            }
            Syntax::Qualified(ty, Some(trait_path), method)
                if self.checker.for_lowir || self.checker.listing.semantics =>
            {
                if let Some(value) = self.projected_qualified_value(
                    site,
                    child(ty),
                    child(trait_path),
                    child(method),
                    (place, reachable),
                )? {
                    value
                } else if let Some(value) = self.qualified_trait_constant(
                    site,
                    child(ty),
                    child(trait_path),
                    child(method),
                    constant::ConstantContext::Expression { reachable },
                )? {
                    value
                } else {
                    self.qualified_trait(site, child(ty), child(trait_path), child(method))?
                }
            }
            Syntax::Group(inner) | Syntax::Attributed(_, _, inner) => {
                self.expression_in_context(child(inner), hint, reachable, place)?
            }
            Syntax::Expansion(statements, Some(inner))
                if place && self.checker.children(site, statements).len() == 0 =>
            {
                self.expression_in_context(child(inner), hint, reachable, true)?
            }
            Syntax::Expansion(statements, tail)
            | Syntax::Block(BlockFlavor::Plain, statements, tail) => {
                return self.block(site, statements, tail, hint, reachable, None);
            }
            Syntax::Tuple(list) if self.checker.children(site, list).len() == 0 => Value::new(UNIT),
            Syntax::Tuple(list) => self.tuple(site, list, hint, reachable)?,
            Syntax::Array(list) => self.array(site, list, hint, reachable)?,
            Syntax::Repeat(operand, length) => {
                self.repeat(site, child(operand), child(length), hint, reachable)?
            }
            Syntax::Field(base, field) => self.field(site, child(base), field, reachable, place)?,
            Syntax::Index(base, index) => {
                self.index(site, child(base), child(index), reachable, place)?
            }
            Syntax::Struct(path, fields, base) => self.record_constructor(
                site,
                (child(path), hint),
                fields,
                base.map(child),
                reachable,
            )?,
            Syntax::Block(flavor @ (BlockFlavor::Gen | BlockFlavor::GenMove), statements, tail) => {
                return self.generator(
                    site,
                    statements,
                    tail,
                    matches!(flavor, BlockFlavor::GenMove),
                );
            }
            Syntax::Block(
                flavor @ (BlockFlavor::Async | BlockFlavor::AsyncMove),
                statements,
                tail,
            ) => {
                return self.async_block(
                    site,
                    (statements, tail),
                    matches!(flavor, BlockFlavor::AsyncMove),
                );
            }
            Syntax::Block(BlockFlavor::AssemblyUnreachable, ..) => Value::never(),
            Syntax::Block(BlockFlavor::AssemblyLabel, statements, tail) => {
                let outer = std::mem::replace(&mut self.unsafe_context, UnsafeContext::Safe);
                let result = self.block(site, statements, tail, hint, reachable, None);
                self.unsafe_context = outer;
                return result;
            }
            Syntax::Block(BlockFlavor::Const, statements, tail)
                if self.checker.constants.inspect || self.checker.for_lowir =>
            {
                return self.inline_constant(site, statements, tail, hint, reachable);
            }
            Syntax::Block(BlockFlavor::Unsafe, statements, tail)
                if self.checker.for_lowir
                    || self.checker.listing.types
                    || self.checker.library.is_some()
                    || self.const_query
                    || !self.checker.typed.traits.identities.is_empty()
                    || self.checker.has_inherent_methods() =>
            {
                let outer = std::mem::replace(&mut self.unsafe_context, UnsafeContext::Block);
                let result = self.block(site, statements, tail, hint, reachable, None);
                self.unsafe_context = outer;
                return result;
            }
            Syntax::Statement(inner, semi) => {
                if !self.checker.active(child(inner)) {
                    return Ok(Value::new(UNIT));
                }
                let value = if semi {
                    let value = self.expression(child(inner), None, reachable)?;
                    let closure_discard = self.checker.typed.closure_count != 0
                        && matches!(
                            self.shape(value.term).1,
                            None | Some(Shape::Closure(..) | Shape::Tuple(..) | Shape::Array(..))
                        );
                    if let Some(attributes) = &mut self.checker.attributes {
                        if attributes.has_type_marks() || closure_discard {
                            self.scratch.discards.push((child(inner), value.term));
                        } else {
                            attributes.discard(
                                self.checker.graph,
                                &self.checker.references,
                                child(inner),
                            )?;
                        }
                    }
                    value
                } else {
                    self.expect(child(inner), UNIT.into(), child(inner), reachable)?
                };
                Value {
                    term: if self.is_never(value.term) {
                        NEVER
                    } else {
                        UNIT
                    }
                    .into(),
                    ..value
                }
            }
            Syntax::EmptyStatement => Value::new(UNIT),
            Syntax::Item(id, _) => {
                let item = &self
                    .checker
                    .graph
                    .modules
                    .file(site.file)
                    .arena
                    .items
                    .records[id.0 as usize];
                return match item.kind {
                    crate::syntax::items::ItemKind::Const(..)
                    | crate::syntax::items::ItemKind::Static { .. } => {
                        Ok(self.simple(site, Value::new(UNIT)))
                    }
                    _ if self.checker.listing.types => Ok(self.simple(site, Value::new(UNIT))),
                    _ => Ok(Value::new(UNIT)),
                };
            }
            Syntax::Let {
                pattern,
                ty,
                value,
                otherwise,
                ..
            } => self.local(
                site,
                child(pattern),
                ty.map(child),
                value.map(child),
                otherwise.map(child),
                reachable,
            )?,
            Syntax::If(condition, then, otherwise) => self.if_expr(
                site,
                child(condition),
                child(then),
                otherwise.map(child),
                hint,
                reachable,
            )?,
            Syntax::Loop(body) => self.loop_expr(site, None, child(body), hint, reachable, None)?,
            Syntax::While(condition, body) => self.loop_expr(
                site,
                Some(child(condition)),
                child(body),
                hint,
                reachable,
                None,
            )?,
            Syntax::For(pattern, value, body) if self.checker.for_lowir => {
                self.for_expr(site, [pattern, value, body], reachable, None)?
            }
            Syntax::Range(inclusive, start, end)
                if self.checker.for_lowir
                    && (self.checker.graph.has_source_sysroot()
                        || !inclusive && start.is_some() && end.is_some()) =>
            {
                self.range_expr(
                    site,
                    inclusive,
                    [start.map(child), end.map(child)],
                    hint,
                    reachable,
                )?
            }
            Syntax::Label(_, inner) => return self.label(site, child(inner), hint, reachable),
            Syntax::Return(value) => {
                self.scratch.transfer_seen = true;
                let expected = self
                    .return_type
                    .ok_or_else(|| self.checker.error(site, "return is outside a function"))?;
                if let Some(value) = value {
                    self.expect(child(value), expected, child(value), reachable)?;
                } else {
                    self.unify(UNIT.into(), expected, site)?;
                }
                Value::never()
            }
            Syntax::Yield(value) => self.yield_value(site, value.map(child), reachable)?,
            Syntax::Break(label, value) => {
                return self.transfer(site, label.is_some(), true, value.map(child), reachable);
            }
            Syntax::Continue(label) => {
                return self.transfer(site, label.is_some(), false, None, reachable);
            }
            Syntax::Unary(UnaryOp::Await, inner) => {
                self.await_value(site, child(inner), reachable)?
            }
            Syntax::Unary(op, inner) => {
                self.unary(site, op, child(inner), hint, reachable, place)?
            }
            Syntax::Binary(op, left, right) => {
                return self.binary(site, op.kind, child(left), child(right), reachable);
            }
            Syntax::Cast(inner, target) => {
                self.cast(site, child(inner), child(target), hint, reachable)?
            }
            Syntax::LayoutOffset(owner, path) => {
                self.layout_offset(site, child(owner), child(path))?
            }
            Syntax::Closure {
                parameters,
                result,
                body,
                moving,
                ..
            } if self.checker.graph.is_coroutine_closure(site) => {
                self.coroutine(site, parameters, (result.map(child), child(body)), moving)?
            }
            Syntax::Closure { static_: true, .. } => {
                return Err(self
                    .checker
                    .error(site, "static closure requires a coroutine attribute"));
            }
            Syntax::Closure {
                asynchronous,
                parameters,
                result,
                body,
                ..
            } if self.checker.flow.loans
                && (!asynchronous || self.checker.graph.has_source_sysroot())
                || self.checker.graph.source_options.unwind
                || self.scratch.target_feature_owner.is_some() =>
            {
                self.closure(
                    (site, false, asynchronous),
                    child(body),
                    parameters,
                    result.map(child),
                    hint,
                )?
            }
            Syntax::ConstClosure(inner)
                if self.checker.for_lowir && self.checker.graph.has_source_sysroot() =>
            {
                self.const_closure(site, child(inner), hint)?
            }
            Syntax::Call(callee, args) => self.call(site, child(callee), args, hint, reachable)?,
            Syntax::MethodCall(receiver, name, arguments)
                if self.checker.for_lowir || self.checker.listing.semantics =>
            {
                let name = self.dot_method_name(site.file, name);
                self.dot_call(site, child(receiver), name, arguments, (hint, reachable))?
            }
            Syntax::GenericMethodCall(receiver, method, arguments)
                if self.checker.for_lowir || self.checker.listing.semantics =>
            {
                let name = self.method_name(child(method));
                self.dot_call(site, child(receiver), name, arguments, (hint, reachable))?
            }
            Syntax::Match(subject, arms) => {
                self.match_expression(site, child(subject), arms, hint, reachable)?
            }
            syntax => self.assembly_expression(syntax, site, hint, reachable)?,
        };
        Ok(self.simple(site, value))
    }

    fn path(
        &mut self,
        site: Site,
        hint: Option<Term>,
        place: bool,
        reachable: bool,
    ) -> Result<Value> {
        if let Some(root) = self.inline_parent
            && let Some(&def) = self.checker.references.get(&site)
        {
            let definition = self.checker.graph.def(def);
            if matches!(definition.kind, Kind::Local | Kind::Parameter)
                && let Some(binding) = definition.site
                && !self.checker.site_contains(root, binding)
            {
                return Err(self.checker.error(site, "unsupported value declaration"));
            }
        }
        if self
            .checker
            .graph
            .expansion
            .as_ref()
            .is_some_and(|expanded| expanded.optional_environment.contains_key(&site))
        {
            return self.optional_environment_value(site, place);
        }
        self.check_const_query_capture(site)?;
        if (self.const_query || self.const_argument.in_discriminant)
            && let Some(&def) = self.checker.references.get(&site)
        {
            let info = self.checker.graph.def(def);
            match info.kind {
                Kind::Const | Kind::Static if self.const_query => {
                    self.checker.require_initializer_type(def, site)?;
                }
                Kind::Function if self.const_query => {
                    self.checker.require_const_function(def, site)?;
                }
                Kind::Generic
                    if info.namespace == Namespace::Value && self.rejects_const_captures() =>
                {
                    return Err(self.checker.error(site, declarations::CONST_CAPTURE));
                }
                _ => {}
            }
            if self.const_query {
                let context = self
                    .constructor_hint
                    .filter(|_| self.direct_callee == Some(site))
                    .and_then(|(_, hint)| self.scratch.terms.root(hint).concrete());
                self.checker.require_const_constructor(def, site, context)?;
            }
        }
        if self.associated_initializer()
            && let Some(&def) = self.checker.references.get(&site)
            && self.checker.graph.def(def).kind == Kind::Generic
            && self.checker.graph.def(def).namespace == Namespace::Value
        {
            self.checker
                .typed
                .traits
                .constants_mut()?
                .parameter_uses
                .entry(self.regions.root)
                .or_default()
                .push((site, def));
        }
        if self.checker.explicit_destructors.contains(&site) {
            return Err(self.checker.error(
                site,
                "explicit destructor calls or function values are forbidden",
            ));
        }
        if self.checker.flow.regions
            && let Some(&owner) = self.checker.associated_values.get(&site)
        {
            if let Some((ty, bits)) = self.primitive_path_constant(site)? {
                return Ok(self.record_primitive_constant(site, ty, bits)?);
            }
            if self.checker.graph.def(owner).kind == Kind::Alias {
                return self.alias_associated_value(site, owner, place);
            }
            if self.checker.graph.def(owner).kind == Kind::SelfType
                && let Some((subject, variant)) =
                    self.self_variant(site, owner, Namespace::Value)?
            {
                return self.selected_variant(site, subject, variant, place);
            }
            if let Some(method) = self.associated_method_path(site, owner)? {
                return Ok(method);
            }
            self.check_missing_trait_method(site)?;
            if self.checker.for_lowir && !self.checker.references.contains_key(&site) {
                return Err(self
                    .checker
                    .unresolved_value(site, "missing value resolution"));
            }
        }
        if self.checker.for_lowir || self.checker.listing.semantics {
            if let Some(def) = self.checker.references.get(&site).copied()
                && self.checker.graph.def(def).kind == Kind::Function
            {
                if let Some(&owner) = self.checker.inherent.methods.get(&def)
                    && let Some(item) = self.associated_method_path(site, owner)?
                {
                    return Ok(item);
                }
                if let Some(&(trait_def, _)) = self.checker.typed.traits.method_traits.get(&def) {
                    return self.direct_trait_method(site, trait_def, def);
                }
            }
            if let Some(def) = self.checker.references.get(&site).copied()
                && self.checker.graph.def(def).kind == Kind::SelfType
            {
                return self.self_constructor(site, def);
            }
        }
        if let Some(def) = self.checker.references.get(&site).copied()
            && self.checker.graph.def(def).kind == crate::names::Kind::Struct
            && let Some(ty) = self.checker.typed.definitions[def.index()]
            && let Shape::Aggregate(_, nominal, _, _) = self.checker.typed.types.get(ty)
            && let Some(constructor) =
                self.checker.typed.aggregates.nominals[nominal as usize].constructor
        {
            self.checker.references.insert(site, constructor);
        }
        let lexical = if self.closure_lexical.is_some()
            && let Some(&def) = self.checker.references.get(&site)
            && !self.scratch.locals.contains_key(&def)
            && self.wildcard_upvar.is_none_or(|(root, _)| root != def)
        {
            self.lexical_capture(site, def)?
        } else {
            None
        };
        let resolved = self.checker.references.get(&site).and_then(|&def| {
            self.scratch
                .locals
                .get(&def)
                .copied()
                .or_else(|| {
                    self.wildcard_upvar
                        .filter(|&(root, _)| root == def)
                        .map(|(_, term)| term)
                })
                .or(lexical)
                .or_else(|| {
                    let definition = self.checker.graph.def(def);
                    if self.scratch.closure_body
                        && matches!(definition.kind, Kind::Parameter | Kind::Local)
                    {
                        return None;
                    }
                    self.checker.typed.definitions[def.index()].map(Into::into)
                })
                .map(|term| (def, term))
        });
        let (def, mut term) = resolved.ok_or_else(|| {
            if self.scratch.closure_body
                && self.checker.references.get(&site).is_some_and(|&def| {
                    matches!(
                        self.checker.graph.def(def).kind,
                        Kind::Parameter | Kind::Local
                    )
                })
            {
                return self
                    .checker
                    .error(site, "captured places require a closure environment");
            }
            self.checker
                .error(site, "unsupported value in scalar profile")
        })?;
        self.capture_resumable_place(site, def, term)?;
        self.check_constructor_value(site, def)?;
        self.record_unit_constructor(site, def);
        if (self.checker.for_lowir || self.checker.listing.types)
            && self.raw_address_direct != Some(site)
            && self.checker.graph.def(def).kind == Kind::Static
        {
            if self.checker.graph.mutable_static(def) {
                self.require_unsafe(site, "mutable static access requires an unsafe context")?;
            } else if self
                .checker
                .typed
                .imported_statics
                .get(&def)
                .is_some_and(|info| info.unsafe_)
            {
                self.require_unsafe(site, "foreign static access requires an unsafe context")?;
            }
        }
        if self.checker.flow.regions {
            if let Some(item) = self.contextual_generic_constructor(site, def, term)? {
                term = item;
            } else {
                let mut prepared = None;
                term =
                    self.region_item_with_captures(site, term, &[], false, Some(&mut prepared))?;
                term = self.generic_item(site, def, term, prepared, hint)?;
            }
        }
        if !place {
            self.require_guard_copy(site, def, term)?;
        }
        // Inline constants build a body for region checking even during a
        // type listing. Preserve their nonlocal references as well. The
        // listing itself prints bindings only at their declaration sites.
        if self.checker.requests.bodies {
            let link = if self.retain_dependencies
                && reachable
                && matches!(self.checker.graph.def(def).kind, Kind::Const | Kind::Static)
            {
                NodeLink::Data(def)
            } else {
                NodeLink::Binding(def)
            };
            self.checker.typed.links.push((site, link));
        }
        Ok(Value {
            term,
            diverges: self.is_never(term)
                && !(place
                    && matches!(
                        self.checker.graph.def(def).kind,
                        super::super::Kind::Local
                            | super::super::Kind::Parameter
                            | super::super::Kind::Static
                    )),
        })
    }

    fn block(
        &mut self,
        site: Site,
        statements: Children,
        tail: Option<NodeId>,
        hint: Option<Term>,
        reachable: bool,
        labeled: Option<usize>,
    ) -> Result<Value> {
        let arena = &self.checker.graph.modules.file(site.file).arena;
        let mut diverges = false;
        for node in arena.children(statements) {
            let statement = site.child(node);
            if !self.checker.active(statement) {
                continue;
            }
            let value = self.expression(statement, None, reachable && !diverges)?;
            diverges |= value.diverges;
        }
        let tail = tail
            .map(|node| site.child(node))
            .filter(|&site| self.checker.active(site))
            .filter(|&site| {
                !matches!(self.checker.syntax(self.transparent(site)),
                Syntax::Expansion(list, None) if list.is_empty())
            });
        let tail_value = match tail {
            Some(tail) => self.expression(tail, hint, reachable && !diverges)?,
            None if diverges => Value::never(),
            None => Value::new(UNIT),
        };
        diverges |= tail_value.diverges;
        let mut term = tail_value.term;
        if let Some(index) = labeled {
            if self.scratch.controls[index].reference_breaks.is_some() {
                if matches!(self.shape(term).1, Some(Shape::Reference(..))) {
                    self.push_reference_break(
                        index,
                        (term, tail.ok_or(Missing("reference tail"))?),
                    )?;
                } else if !self.is_never(term) {
                    self.coerce(
                        term,
                        self.scratch.controls[index]
                            .ty
                            .ok_or(Missing("type of a constant place"))?
                            .0,
                        tail.unwrap_or(site),
                        site,
                    )?;
                }
                let control = &self.scratch.controls[index];
                let (first, _) = control
                    .reference_breaks
                    .ok_or(Missing("reference breaks"))?;
                term = if control.contextual_reference {
                    self.join_contextual_breaks(
                        site,
                        first,
                        control.expected.ok_or(Missing("expected"))?,
                    )?
                } else {
                    self.join_reference_breaks(site, first)?
                };
            } else if let Some((expected, _)) = self.scratch.controls[index].ty {
                let source = if self.checker.for_lowir && self.storage_join_candidate(expected) {
                    tail.unwrap_or(site)
                } else {
                    site
                };
                self.coerce(term, expected, source, site)?;
                term = self.scratch.terms.root(expected);
            }
            diverges &= !self.scratch.controls[index].reachable_break;
        } else if let (Some(tail), Some(hint)) = (tail, hint)
            && (self.regions.root == site || self.inline_parent == Some(site))
            && matches!(
                self.shape(hint).1,
                Some(Shape::Reference(..) | Shape::Pointer(..) | Shape::Function { .. })
            )
            && !self.is_never(term)
        {
            // Keep item identity through a same-item join until the result coercion.
            if !self.checker.requests.bodies || !matches!(self.shape(term).1, Some(Shape::Item(..)))
            {
                self.coerce(term, hint, tail, site)?;
                term = hint;
            }
        }
        let value = self.inline_output_boundary(site, Value { term, diverges });
        Ok(self.simple(site, value))
    }

    fn local(
        &mut self,
        site: Site,
        pattern: Site,
        annotation: Option<Site>,
        initializer: Option<Site>,
        otherwise: Option<Site>,
        reachable: bool,
    ) -> Result<Value> {
        if (self.closure_lexical.is_some() || self.suspension.block_capture().is_some())
            && otherwise.is_none()
            && let Some(initializer) = initializer
            && matches!(
                self.checker.syntax(self.transparent(pattern)),
                Syntax::Wildcard
            )
            && let Some(value) =
                self.capture_wildcard_mention(site, initializer, annotation, reachable)?
        {
            return Ok(value);
        }
        let projections = self.scratch.local_projections.pending.as_deref().map_or(
            0,
            super::declarations::traits::projections::LocalProjections::request_count,
        );
        let ty = if let Some(annotation) = annotation {
            self.local_annotation(annotation)?
        } else {
            self.scratch.terms.variable(Class::Any)
        };
        if annotation.is_some()
            && let Some(initializer) = initializer
            && let Some(work) = &mut self.scratch.local_projections.pending
        {
            work.record_initializer(projections, initializer)?;
        }
        let annotation_root =
            annotation.and_then(|_| self.scratch.annotation_roots.len().checked_sub(1));
        let annotation_known = ty.concrete().is_some();
        let selected = otherwise.is_some() || !self.direct_pattern(pattern);
        let wildcard = self.checker.requests.bodies
            && matches!(
                self.checker.syntax(self.transparent(pattern)),
                Syntax::Wildcard
            );
        let first_initializer_item = self.scratch.generic_items.len();
        let value = initializer
            .map(|value| {
                self.check_initializer(
                    value,
                    pattern,
                    ty,
                    (annotation.is_none(), annotation_root),
                    (selected, wildcard, reachable),
                )
            })
            .transpose()?;
        let invalid =
            selected && initializer.is_some_and(|value| self.possibly_invalid_place(value));
        let diverges = value.is_some_and(|value| value.diverges);
        if !diverges
            && otherwise.is_none()
            && self.scratch.generic_items.len() != first_initializer_item
            && let Some(initializer) = initializer
        {
            self.retain_constructor_binding(
                initializer,
                pattern,
                annotation.map(|site| (site, annotation_known)),
            );
        }
        if self.checker.inspect_generics
            && !selected
            && !diverges
            && let Some(initializer) = initializer
        {
            self.remember_receiver_constructor(pattern, initializer, ty, first_initializer_item);
        }
        if self.checker.for_lowir
            && !diverges
            && (self.checker.typed.contracts.quantifiers.get().is_some()
                || self.checker.opaque_readiness.is_some())
            && value.is_some()
        {
            self.retain_nominal_binding_source(
                (ty, first_initializer_item),
                annotation.unwrap_or(pattern),
            );
        }
        if annotation.is_none() && !diverges && self.checker.generics.has_nominal_traits() {
            self.retain_local_nominal_context(
                pattern,
                (ty, initializer, value),
                first_initializer_item,
            );
        }
        if selected {
            if let Some(input) = initializer
                && matches!(
                    self.checker.syntax(self.transparent(pattern)),
                    Syntax::Binding { by_ref: true, .. }
                )
            {
                self.check_static_reference(
                    if otherwise.is_some() { site } else { pattern },
                    input,
                )?;
            }
            if let Some(otherwise) = otherwise {
                let input = initializer.ok_or(Missing("initializer"))?;
                let pattern = self.select_pattern(pattern, ty, Some(input))?;
                if !reachable {
                    self.checker.dead_places.pattern(input, pattern, false);
                }
                self.checker
                    .typed
                    .patterns
                    .conditions
                    .push(super::patterns::Condition {
                        source: site,
                        input,
                        pattern,
                        otherwise: Some(otherwise),
                    });
                self.expect(otherwise, NEVER.into(), otherwise, reachable && !diverges)?;
            } else {
                let pattern = self.select_binding(pattern, ty, invalid, initializer)?;
                if !reachable && let Some(input) = initializer {
                    self.checker.dead_places.pattern(input, pattern, false);
                }
            }
            return Ok(Value {
                term: if value.is_some_and(|value| value.diverges && self.is_never(value.term)) {
                    NEVER
                } else {
                    UNIT
                }
                .into(),
                diverges,
            });
        }
        if annotation.is_none() && !diverges && initializer.is_some() {
            self.retain_captured_projection_use(self.transparent(pattern), ty);
        }
        let mut pattern = pattern;
        let binding = loop {
            match self.checker.syntax(pattern) {
                Syntax::Group(inner) | Syntax::Attributed(_, _, inner) => {
                    self.record(pattern, ty, None, None);
                    pattern = pattern.child(inner);
                }
                Syntax::Name
                | Syntax::Binding {
                    by_ref: false,
                    subpattern: None,
                    ..
                } => {
                    let binding = self
                        .checker
                        .bindings
                        .get(&pattern)
                        .copied()
                        .ok_or_else(|| self.checker.error(pattern, "unsupported local pattern"))?;
                    self.scratch.locals.insert(binding, ty);
                    self.scratch.local_types.push((binding, ty));
                    break Some(binding);
                }
                Syntax::Wildcard => break None,
                _ => return Err(self.checker.error(pattern, "unsupported local pattern")),
            }
        };
        if self.checker.status.private_nominal {
            self.scratch.privacy_patterns.push((pattern, ty));
        }
        self.record(pattern, ty, binding, None);
        if let Some(binding) = binding {
            self.scratch.sized.push((site, ty, true));
            if let Some(initializer) = initializer {
                self.record_zero_binding(binding, pattern, initializer);
            }
        }
        let never = value.is_some_and(|value| value.diverges && self.is_never(value.term));
        Ok(Value {
            term: if never { NEVER } else { UNIT }.into(),
            diverges,
        })
    }

    fn annotation(&mut self, site: Site) -> Result<Term> {
        if let Some(ty) = self.planned_projection_argument(site) {
            self.scratch.annotations.push((site, ty.into()));
            self.scratch.annotation_roots.push(AnnotationRoot {
                index: u32::try_from(self.scratch.annotations.len() - 1)?,
                capability: CapabilityCause::NominalArgument,
                nominal_checked: false,
            });
            return Ok(ty.into());
        }
        self.lower_body_annotation(declarations::BodyAnnotation::Type(site))
    }

    fn lower_body_annotation(&mut self, source: declarations::BodyAnnotation) -> Result<Term> {
        let reject_const_captures = self.rejects_const_captures();
        let projection_scope = self.checker.typed.traits.results.is_some();
        if projection_scope {
            self.prepare_trait_assumptions()?;
        }
        let (assumptions, aliases) = self
            .scratch
            .trait_work
            .annotation_regions(self.regions.next, self.checker.inspect_traits);
        let term = self.checker.body_annotation(
            &mut self.scratch.terms,
            &mut self.scratch.annotations,
            &mut self.regions,
            &mut self.binder,
            (source, reject_const_captures, self.scoped_self),
            (
                &mut self.scratch.local_projections,
                projection_scope.then_some(assumptions),
                aliases,
            ),
        )?;
        self.elaborate_local_result_contracts()?;
        if self.checker.flow.regions {
            self.scratch.annotation_roots.push(AnnotationRoot {
                index: u32::try_from(self.scratch.annotations.len() - 1)?,
                capability: CapabilityCause::NominalArgument,
                nominal_checked: false,
            });
        }
        self.open_named_opaque_annotation(term)
    }

    fn rejects_const_captures(&self) -> bool {
        (self.const_argument.in_discriminant
            || self.const_query && self.scratch.closure_contract_owner.is_none())
            && !self.associated_initializer()
    }

    fn written_lifetime(&mut self, site: Site, name: Site) -> Result<Region> {
        if self.rejects_const_captures() && self.checker.references.contains_key(&name) {
            return Err(self.checker.error(name, declarations::CONST_CAPTURE));
        }
        self.checker
            .body_lifetime(&mut self.regions, &mut self.binder, site, name)
    }

    fn if_expr(
        &mut self,
        site: Site,
        condition: Site,
        then: Site,
        otherwise: Option<Site>,
        hint: Option<Term>,
        reachable: bool,
    ) -> Result<Value> {
        let condition = self.condition(site, condition, reachable)?;
        let reachable = reachable && !condition.diverges;
        let Some(otherwise) = otherwise else {
            self.expect(then, UNIT.into(), then, reachable)?;
            return Ok(Value {
                term: UNIT.into(),
                diverges: condition.diverges,
            });
        };
        let lhs = self.expression(then, hint, reachable)?;
        let context = self.begin_item_context(otherwise, lhs.term, true);
        let rhs = self.expression(otherwise, hint, reachable)?;
        self.item_context = context;
        let (left, lshape) = self.shape(lhs.term);
        let (right, rshape) = self.shape(rhs.term);
        let recursive = self.inspected_recursive_reference_join(
            site,
            [(then, left, lshape), (otherwise, right, rshape)],
            hint,
        )?;
        let term = if let Some(join) = recursive {
            join
        } else if left == NEVER.into() && right == NEVER.into() {
            self.coerce(left, left, then, site)?;
            self.coerce(right, right, otherwise, site)?;
            left
        } else if self.checker.requests.bodies
            && left == right
            && matches!(lshape, Some(Shape::Item(..)))
        {
            left
        } else if let Some(expected) = hint
            && (matches!(
                self.shape(expected).1,
                Some(Shape::Function { .. } | Shape::Reference(..) | Shape::Pointer(..))
            ) || left != right
                && matches!(
                    (lshape, rshape),
                    (Some(Shape::Aggregate(a, ..)), Some(Shape::Aggregate(b, ..))) if a == b
                )
                && (self.unsizing_result_hint(site, left, expected)?
                    || self.unsizing_result_hint(site, right, expected)?))
        {
            // Different concrete pointees can share an unsized destination.
            // Each arm proves and records its own conversion to that target.
            if (self.return_type.is_none() || self.checker.flow.loans)
                && let (Some(lhs), Some(rhs), Some(target)) = (
                    Reference::from_shape(lshape),
                    Reference::from_shape(rshape),
                    Reference::from_shape(self.shape(expected).1),
                )
                && (!target.mutable || lhs.mutable && rhs.mutable)
            {
                self.initializer_reference_join(
                    site,
                    [(then, left, lhs), (otherwise, right, rhs)],
                    (expected, target),
                )?;
            } else {
                self.coerce(left, expected, then, site)?;
                self.coerce(right, expected, otherwise, site)?;
            }
            expected
        } else if left == NEVER.into() {
            self.coerce(left, right, then, site)?;
            right
        } else if right == NEVER.into() {
            self.coerce(right, left, otherwise, site)?;
            left
        } else if let Some(common) = self.same_item_branch(left, right) {
            self.coerce(left, common, then, site)?;
            common
        } else if let Some(common) = self.raw_pointer_join((left, lshape), (right, rshape), site)? {
            self.coerce(left, common, then, site)?;
            self.coerce(right, common, otherwise, site)?;
            common
        } else if let Some(common) = self.function_join(left, lshape, right, rshape) {
            self.coerce(left, common, then, site)?;
            self.coerce(right, common, otherwise, site)?;
            common
        } else if let Some(common) =
            self.deref_branch_join(site, [(then, left, lshape), (otherwise, right, rshape)])?
        {
            common
        } else if let (Some(lhs), Some(rhs)) =
            (Reference::from_shape(lshape), Reference::from_shape(rshape))
            && left != right
        {
            let reference = self.reference_join(lhs, rhs, site)?;
            let opaque_join = self.inspects_opaque_result_context(hint);
            let common = if opaque_join {
                // Publish the hidden result's shape before its branch join.
                let region = self.region_var(site, RegionOrigin::Inference);
                let shape = Shape::Reference(reference.mutable, region, reference.referent);
                self.scratch.terms.defer_structure(shape, &[])
            } else {
                self.fresh_branch_reference(site, reference)?
            };
            if self.checker.flow.regions {
                let target = Reference::from_shape(self.shape(common).1)
                    .ok_or(Missing("reference shape"))?;
                for (source, term, reference) in [(then, left, lhs), (otherwise, right, rhs)] {
                    let relation = self.relate_referents(reference, target, site)?;
                    let adjustment = if self.checker.flow.loans
                        && (reference.mutable != target.mutable || relation.unsize)
                    {
                        ReborrowTarget::Result
                    } else if opaque_join {
                        ReborrowTarget::OpaqueJoin
                    } else if target.mutable && lhs.referent != rhs.referent {
                        ReborrowTarget::InferredJoin
                    } else {
                        ReborrowTarget::Join
                    };
                    self.record_reborrow(
                        source,
                        (term, reference),
                        (common, target),
                        relation,
                        adjustment,
                    )?;
                }
            } else {
                self.coerce(left, common, then, site)?;
                self.coerce(right, common, otherwise, site)?;
            }
            common
        } else if left != right
            && self.joins_tuple_storage(left, lshape)
            && matches!(rshape, Some(Shape::Tuple(_)))
            && hint.is_none_or(|hint| self.shape(hint).1.is_none())
            && let Some(common) = self.fresh_tuple_storage(site, left)?
        {
            // No branch owns the other branch's component lifetimes.
            self.coerce(left, common, then, site)?;
            self.coerce(right, common, otherwise, site)?;
            common
        } else if self.checker.for_lowir
            && hint.is_none_or(|hint| self.shape(hint).1.is_none())
            && left != right
            && self.nominal_branch_accepts_static((left, lshape), (right, rshape))
        {
            self.coerce(left, right, then, site)?;
            right
        } else if self.checker.for_lowir
            && left != right
            && let Some(Shape::Aggregate(def, index, store::List::EMPTY, args)) = lshape
            && let Some(Shape::Aggregate(owner, _, store::List::EMPTY, other)) = rshape
            && def == owner
            && hint.is_none_or(|hint| self.shape(hint).1.is_none())
            && let Some(common) =
                self.fresh_reference_arguments(site, left, (def, index, args), Some((right, other)))
        {
            self.coerce(left, common, then, site)?;
            self.coerce(right, common, otherwise, site)?;
            common
        } else {
            self.coerce_opaque_branch((otherwise, site), right, left, hint)?;
            left
        };
        Ok(Value {
            term,
            diverges: condition.diverges || (lhs.diverges && rhs.diverges),
        })
    }

    fn initializer_reference_join(
        &mut self,
        site: Site,
        [(then, mut left, mut lhs), (otherwise, mut right, mut rhs)]: [(Site, Term, Reference); 2],
        (expected, target): (Term, Reference),
    ) -> Result<()> {
        let mut left_operand = (left, 0);
        let mut right_operand = (right, 0);
        if self.checker.flow.loans {
            (left, left_operand.1) = self.deref_coercion(left, expected, Some((then, then)))?;
            (right, right_operand.1) =
                self.deref_coercion(right, expected, Some((otherwise, otherwise)))?;
            let target = self.shape(expected);
            let (mut left_shape, mut right_shape) = (self.shape(left).1, self.shape(right).1);
            (left, left_shape) = self.coerce_reference_target(
                (then, site),
                (left, left_shape),
                target,
                left_operand,
            )?;
            (right, right_shape) = self.coerce_reference_target(
                (otherwise, site),
                (right, right_shape),
                target,
                right_operand,
            )?;
            lhs = Reference::from_shape(left_shape).ok_or(Missing("reference shape"))?;
            rhs = Reference::from_shape(right_shape).ok_or(Missing("reference shape"))?;
        }
        // The join and the declared type have identical referents. Check
        // each branch's referent once and publish both lifetime obligations.
        let region = self.region_var(site, RegionOrigin::Inference);
        let common = self.scratch.terms.defer_structure(
            Shape::Reference(target.mutable, region, target.referent),
            &[],
        );
        let joined = Reference { region, ..target };
        let left_relation = self.relate_referents(lhs, target, site)?;
        self.record_reborrow(
            then,
            (left, lhs),
            (common, joined),
            left_relation,
            ReborrowTarget::Join,
        )?;
        let right_relation = self.relate_referents(rhs, target, site)?;
        self.record_reborrow(
            otherwise,
            (right, rhs),
            (common, joined),
            right_relation,
            ReborrowTarget::Join,
        )?;
        self.record_dereferenced_reborrow(
            then,
            (left, lhs),
            (expected, target),
            left_relation,
            (ReborrowTarget::Result, left_operand),
        )?;
        self.record_dereferenced_reborrow(
            otherwise,
            (right, rhs),
            (expected, target),
            right_relation,
            (ReborrowTarget::Result, right_operand),
        )?;
        Ok(())
    }

    fn condition(&mut self, owner: Site, condition: Site, reachable: bool) -> Result<Value> {
        let writes = self.local_writes;
        if self.has_pattern_condition(condition) {
            return self.pattern_condition(condition, reachable);
        }
        let value = self.expect(condition, BOOL.into(), condition, reachable)?;
        if self.local_writes != writes {
            // A short-circuit predicate can establish different local state
            // on its true and false edges. Preserve those edges in the CFG.
            self.scratch
                .operations
                .push((owner, PendingOp::Known(Operation::Predicate)));
        }
        Ok(value)
    }

    fn push_control(
        &mut self,
        site: Site,
        kind: ControlKind,
        expected: Option<Term>,
        label: Option<DefId>,
    ) -> usize {
        let index = self.scratch.controls.len();
        let contextual_reference = self.checker.flow.loans
            && expected.is_some_and(|hint| {
                matches!(self.shape(hint).1, Some(Shape::Reference(..)))
                    && (kind == ControlKind::Loop
                        || kind == ControlKind::Block
                            && self.checker.for_lowir
                            && self.storage_join_candidate(hint))
            });
        self.scratch.controls.push(Control {
            site,
            kind,
            expected,
            ty: None,
            reference_breaks: None,
            contextual_reference,
            reachable_break: false,
        });
        if let Some(label) = label {
            self.scratch.labels.insert(label, index);
        }
        index
    }

    fn pop_control(&mut self, label: Option<DefId>) -> FactResult<Control> {
        if let Some(label) = label {
            self.scratch.labels.remove(&label);
        }
        self.scratch
            .controls
            .pop()
            .ok_or(Missing("active control scope"))
    }

    fn loop_expr(
        &mut self,
        site: Site,
        condition: Option<Site>,
        body: Site,
        hint: Option<Term>,
        reachable: bool,
        label: Option<DefId>,
    ) -> Result<Value> {
        let kind = if condition.is_some() {
            ControlKind::WhileCondition
        } else {
            ControlKind::Loop
        };
        let index = self.push_control(site, kind, hint, label);
        let mut condition_diverges = false;
        if let Some(condition) = condition {
            condition_diverges = self.condition(site, condition, reachable)?.diverges;
            self.scratch.controls[index].kind = ControlKind::WhileBody;
        }
        self.expect(body, UNIT.into(), body, reachable && !condition_diverges)?;
        let control = self.pop_control(label)?;
        if condition.is_some() {
            Ok(Value {
                term: UNIT.into(),
                diverges: condition_diverges && !control.reachable_break,
            })
        } else {
            let term = if let Some((first, _)) = control.reference_breaks {
                if control.contextual_reference {
                    self.join_contextual_breaks(
                        site,
                        first,
                        control.expected.ok_or(Missing("expected"))?,
                    )?
                } else {
                    self.join_reference_breaks(site, first)?
                }
            } else {
                control.ty.map_or(NEVER.into(), |(term, _)| term)
            };
            Ok(Value {
                term,
                diverges: !control.reachable_break,
            })
        }
    }

    fn push_reference_break(
        &mut self,
        control: usize,
        (term, source): (Term, Site),
    ) -> FactResult<()> {
        let breaks = &mut self.scratch.reference_breaks;
        let id = NonZeroU32::MIN
            .checked_add(output_index(breaks.len())?)
            .ok_or(Missing("reference break index"))?;
        breaks.push(ReferenceBreak {
            source,
            term,
            next: None,
        });
        let list = &mut self.scratch.controls[control].reference_breaks;
        if let Some((_, last)) = list {
            breaks[last.get() as usize - 1].next = Some(id);
            *last = id;
        } else {
            *list = Some((id, id));
        }
        Ok(())
    }

    fn join_reference_breaks(&mut self, site: Site, first: NonZeroU32) -> Result<Term> {
        let first_term = self.scratch.reference_breaks[first.get() as usize - 1].term;
        let (first_term, first_shape) = self.shape(first_term);
        let mut common = Reference::from_shape(first_shape).ok_or(Missing("reference shape"))?;
        let mut next = self.scratch.reference_breaks[first.get() as usize - 1].next;
        let mut distinct = false;
        while let Some(id) = next {
            let &ReferenceBreak {
                source,
                term,
                next: following,
            } = &self.scratch.reference_breaks[id.get() as usize - 1];
            next = following;
            let (term, shape) = self.shape(term);
            if term != first_term {
                distinct = true;
                let joined = self.reference_join(
                    common,
                    Reference::from_shape(shape).ok_or(Missing("reference shape"))?,
                    site,
                )?;
                if self.checker.for_lowir && joined.referent != common.referent {
                    return Err(self.checker.error(source, "incompatible types"));
                }
                common = joined;
            }
        }
        if !distinct {
            return Ok(first_term);
        }
        let target = self.fresh_reference_join(site, common);
        common = Reference::from_shape(self.shape(target).1).ok_or(Missing("reference shape"))?;
        next = Some(first);
        while let Some(id) = next {
            let &ReferenceBreak {
                source,
                term,
                next: following,
            } = &self.scratch.reference_breaks[id.get() as usize - 1];
            next = following;
            let actual =
                Reference::from_shape(self.shape(term).1).ok_or(Missing("reference shape"))?;
            let relation = self.relate_referents(actual, common, source)?;
            if actual.mutable != common.mutable || relation.unsize {
                self.record_reborrow(
                    source,
                    (term, actual),
                    (target, common),
                    relation,
                    ReborrowTarget::Result,
                )?;
            } else {
                // A common lifetime for an inferred value preserves the original move.
                self.scratch.region_coercions.push((
                    source,
                    term,
                    target,
                    RegionCoercion::SameShape,
                ));
                self.adjusted(source, Adjustment::Equality, target);
            }
        }
        Ok(target)
    }

    fn join_contextual_breaks(
        &mut self,
        site: Site,
        first: NonZeroU32,
        expected: Term,
    ) -> Result<Term> {
        let (expected, shape) = self.shape(expected);
        let target = Reference::from_shape(shape).ok_or(Missing("reference shape"))?;
        // The result must cover the enclosing use. The provisional common
        // type checks the incoming breaks before selecting the reborrows
        // that feed that result. A break of the determined type stays a move
        // or a copy, as if it had been used directly in the enclosing context.
        let result = self.region_var(site, RegionOrigin::Inference);
        let common = self.region_var(site, RegionOrigin::Inference);
        self.checker.typed.regions.push(RegionFact::equality(
            self.regions.root,
            self.regions.root,
            result,
            target.region,
        ));
        self.require_predicate(site, Predicate::Region(result, common));
        let mut next = Some(first);
        while let Some(id) = next {
            let entry = &self.scratch.reference_breaks[id.get() as usize - 1];
            let (source, term) = (entry.source, entry.term);
            next = entry.next;
            self.coerce_to(
                term,
                expected,
                source,
                source,
                (Some(common), None),
                ReborrowTarget::Result,
            )?;
        }
        Ok(expected)
    }

    fn label(
        &mut self,
        site: Site,
        inner: Site,
        hint: Option<Term>,
        reachable: bool,
    ) -> Result<Value> {
        let label = self.checker.bindings.get(&site).copied();
        let value = match self.checker.syntax(inner) {
            Syntax::Loop(body) => {
                let value =
                    self.loop_expr(inner, None, inner.child(body), hint, reachable, label)?;
                self.record(inner, value.term, None, None);
                value
            }
            Syntax::While(condition, body) => {
                let value = self.loop_expr(
                    inner,
                    Some(inner.child(condition)),
                    inner.child(body),
                    hint,
                    reachable,
                    label,
                )?;
                self.record(inner, value.term, None, None);
                value
            }
            Syntax::For(pattern, value, body) if self.checker.for_lowir => {
                let value = self.for_expr(inner, [pattern, value, body], reachable, label)?;
                self.record(inner, value.term, None, None);
                value
            }
            Syntax::Block(BlockFlavor::Plain, statements, tail) => {
                let index = self.push_control(inner, ControlKind::Block, hint, label);
                let value = self.block(inner, statements, tail, hint, reachable, Some(index))?;
                self.pop_control(label)?;
                value
            }
            _ => return Err(self.checker.error(site, "unsupported labeled expression")),
        };
        self.record(site, value.term, label, None);
        Ok(value)
    }

    fn transfer(
        &mut self,
        site: Site,
        labeled: bool,
        is_break: bool,
        value: Option<Site>,
        reachable: bool,
    ) -> Result<Value> {
        self.scratch.transfer_seen = true;
        let index = if labeled {
            self.checker
                .references
                .get(&site)
                .and_then(|def| self.scratch.labels.get(def))
                .copied()
        } else {
            self.scratch.controls.len().checked_sub(1)
        }
        .filter(|&index| index >= self.inline_control_start)
        .ok_or_else(|| {
            self.checker
                .error(site, "break or continue is outside a loop")
        })?;
        let target = &self.scratch.controls[index];
        let kind = target.kind;
        let target_site = target.site;
        let contextual_reference = target.contextual_reference;
        if !labeled && matches!(kind, ControlKind::Block | ControlKind::WhileCondition) {
            return Err(self.checker.error(
                site,
                "control transfer here requires an explicit loop label",
            ));
        }
        if !is_break && kind == ControlKind::Block {
            return Err(self.checker.error(site, "cannot continue a labeled block"));
        }
        if is_break {
            if matches!(
                kind,
                ControlKind::WhileBody | ControlKind::WhileCondition | ControlKind::ForBody
            ) {
                if value.is_some() {
                    let message = if kind == ControlKind::ForBody {
                        "for loops cannot break with a value"
                    } else {
                        "while loops cannot break with a value"
                    };
                    return Err(self.checker.error(site, message));
                }
                self.scratch.controls[index].reachable_break |= reachable;
            } else {
                let context = target.expected;
                let source = value.unwrap_or(site);
                let first_item = self.scratch.generic_items.len();
                let current = match value {
                    Some(value) => self.expression(value, context, reachable)?,
                    None => Value::new(UNIT),
                };
                if !current.diverges && self.scratch.generic_items.len() != first_item {
                    self.scratch
                        .nominal_break_values
                        .get_or_insert_with(Box::default)
                        .entry(target_site)
                        .or_default()
                        .push(source);
                }
                // Evaluating the operand may itself contribute a break to this target.
                let previous = self.scratch.controls[index].ty;
                let reference_break = self.checker.flow.loans
                    && (contextual_reference
                        || context.is_none_or(|hint| self.shape(hint).1.is_none()))
                    && matches!(self.shape(current.term).1, Some(Shape::Reference(..)))
                    && (kind == ControlKind::Loop
                        || kind == ControlKind::Block
                            && self.checker.for_lowir
                            && (contextual_reference || self.storage_join_candidate(current.term)));
                let expected = if let Some(hint) =
                    context.filter(|_| contextual_reference || !reference_break)
                {
                    if !reference_break {
                        self.coerce(current.term, hint, source, source)?;
                    }
                    hint
                } else if let Some((ty, prior_site)) = previous {
                    if self.is_never(ty) && !self.is_never(current.term) {
                        self.coerce(ty, current.term, prior_site, prior_site)?;
                        current.term
                    } else if reference_break
                        && self.scratch.controls[index].reference_breaks.is_some()
                    {
                        ty
                    } else {
                        let diagnostic = match self.shape(ty).1 {
                            None if !self.is_never(current.term) => prior_site,
                            _ => source,
                        };
                        self.coerce(current.term, ty, source, diagnostic)?;
                        ty
                    }
                } else {
                    current.term
                };
                if reference_break {
                    self.push_reference_break(index, (current.term, source))?;
                }
                self.scratch.controls[index].ty =
                    Some((expected, previous.map_or(source, |(_, site)| site)));
                self.scratch.controls[index].reachable_break |= reachable && !current.diverges;
            }
        }
        self.record(site, NEVER.into(), None, Some(target_site.node));
        Ok(Value::never())
    }
}

impl Body<'_, '_> {
    fn literal(&mut self, site: Site, id: u32) -> Result<Value> {
        let term = self.literal_term(site, id)?;
        if term
            .concrete()
            .is_some_and(|ty| matches!(self.checker.typed.types.get(ty), Shape::Reference(..)))
        {
            return Ok(Value::new(term));
        }
        self.scratch.literals.push(PendingLiteral {
            site,
            id,
            term,
            negative: false,
        });
        Ok(Value::new(term))
    }

    fn literal_term(&mut self, site: Site, id: u32) -> Result<Term> {
        let graph = self.checker.graph;
        let file = graph.modules.file(site.file);
        file.arena.literals.with(&file.source, id, |literal| {
            Ok(match literal {
                Literal::Boolean(_) => BOOL.into(),
                Literal::Character(_) => Primitive::Char.ty().into(),
                Literal::Byte(_) => Primitive::Integer(IntType::U8).ty().into(),
                Literal::Integer(value) => match value.suffix {
                    Some(kind) => Primitive::Integer(kind).ty().into(),
                    None => self.scratch.terms.variable(Class::Integer),
                },
                Literal::Float { suffix, .. } => match suffix {
                    Some(kind) => {
                        self.checker.check_float_literal(site, *kind)?;
                        Primitive::Float(*kind).ty().into()
                    }
                    None => self.scratch.terms.variable(Class::Float),
                },
                Literal::String(kind, bytes) => {
                    let referent = match kind {
                        StringKind::Utf8 => Primitive::Str.ty(),
                        StringKind::Bytes => {
                            let length = bytes.len() as u64;
                            self.checker.typed.types.intern(Shape::Array(
                                Primitive::Integer(IntType::U8).ty(),
                                length_words(length),
                            ))
                        }
                        StringKind::C => {
                            let role = graph.role(crate::names::source_bindings::Role::CStr);
                            if let Some(def) = role
                                && self.checker.typed.definitions[def.index()].is_none()
                                && graph.def(def).site.is_none()
                            {
                                self.checker.demand_imported_declaration(def, site)?;
                            }
                            let Some(ty) =
                                role.and_then(|def| self.checker.typed.definitions[def.index()])
                            else {
                                return Err(self.checker.error(
                                    site,
                                    if graph.has_source_sysroot() {
                                        "C string requires a source CStr declaration"
                                    } else {
                                        "C-string values require a later assignment"
                                    },
                                ));
                            };
                            if let Some(backing) =
                                self.checker.typed.byte_slice_backing(ty, bytes.len() + 1)
                            {
                                self.checker.typed.types.intern(backing);
                            }
                            ty
                        }
                    };
                    self.checker
                        .typed
                        .types
                        .intern(Shape::Reference(false, Region::Static, referent))
                        .into()
                }
            })
        })
    }

    fn materialize(&mut self, site: Site, id: u32, ty: TypeId, negative: bool) -> Result<()> {
        let scalar = self.scalar_literal(site, site, id, ty, negative)?;
        self.checker.typed.scalars.push(scalar);
        Ok(())
    }

    fn scalar_literal(
        &mut self,
        site: Site,
        diagnostic: Site,
        id: u32,
        ty: TypeId,
        negative: bool,
    ) -> Result<Scalar> {
        let mut overflow = None;
        let (kind, bits) = self.checker.literal(site, id, |literal| -> Result<_> {
            let shape = self.checker.typed.types.get(ty);
            Ok(match literal {
                Literal::Boolean(value) => (ScalarKind::Bool, u128::from(*value)),
                Literal::Character(value) => (ScalarKind::Char, u128::from(u32::from(*value))),
                Literal::Byte(value) => (ScalarKind::Integer, u128::from(*value)),
                Literal::Integer(value) => {
                    let Shape::Primitive(Primitive::Integer(target)) = shape else {
                        unreachable!()
                    };
                    let result = value.convert(target, negative).map_err(|_| {
                        self.checker.error(
                            diagnostic,
                            "unary operator is not defined for this scalar type",
                        )
                    })?;
                    if result.overflow {
                        overflow = Some("integer literal is out of range for its type");
                    }
                    (
                        ScalarKind::Integer,
                        value.magnitude() & constants::mask(target),
                    )
                }
                Literal::Float { decimal, .. } => {
                    let Shape::Primitive(Primitive::Float(target)) = shape else {
                        unreachable!()
                    };
                    self.checker.check_float_literal(site, target)?;
                    let bits = decimal.to_bits(target)?;
                    let infinity = match target {
                        FloatType::F16 => 0x7c00,
                        FloatType::F32 => 0x7f80_0000,
                        FloatType::F64 => 0x7ff0_0000_0000_0000,
                        FloatType::F128 => 0x7fff_u128 << 112,
                    };
                    if bits == infinity {
                        overflow = Some("floating literal is out of range for its type");
                    }
                    (ScalarKind::Float(target), bits)
                }
                Literal::String(..) => unreachable!(),
            })
        })?;
        if let Some(message) = overflow {
            self.checker.overflowing_literal(site, message)?;
        }
        Ok(Scalar {
            site,
            kind,
            bits: bits.to_ne_bytes(),
        })
    }

    fn transparent(&self, mut site: Site) -> Site {
        while let Syntax::Group(inner)
        | Syntax::Attributed(_, _, inner)
        | Syntax::Expansion(_, Some(inner)) = self.checker.syntax(site)
        {
            site = site.child(inner);
        }
        site
    }

    fn reborrow_source(&self, mut site: Site) -> Site {
        // A result coercion reborrows the tail before its block closes.
        loop {
            match self.checker.syntax(site) {
                Syntax::Group(inner)
                | Syntax::Attributed(_, _, inner)
                | Syntax::Block(BlockFlavor::Plain | BlockFlavor::Unsafe, _, Some(inner))
                | Syntax::Expansion(_, Some(inner))
                    if self.checker.active(site.child(inner)) =>
                {
                    site = site.child(inner);
                }
                _ => return site,
            }
        }
    }

    fn assignment_value(
        &mut self,
        right: Site,
        expected: Term,
        source: Site,
        reachable: bool,
    ) -> Result<Value> {
        if self.checker.inspect_generics && self.shape(expected).1.is_none() {
            let first_coercion = self.scratch.region_coercions.len();
            let context = self.begin_item_context(right, expected, false);
            let actual = self.expression(right, Some(expected), reachable)?;
            self.item_context = context;
            if let Some(result) =
                self.infer_opaque_local_input(right, expected, actual, first_coercion)?
            {
                return Ok(result);
            }
            self.coerce(actual.term, expected, right, source)?;
            return Ok(actual);
        }
        if self.checker.flow.loans && self.shape(expected).1.is_none() {
            let actual = self.expression(right, Some(expected), reachable)?;
            if let (_, Some(Shape::Reference(mutable, _, referent))) = self.shape(actual.term) {
                let region = self.region_var(right, RegionOrigin::LocalInput);
                let target = self.scratch.terms.structure(
                    &mut self.checker.typed.types,
                    Shape::Reference(mutable, region, referent),
                    &[],
                );
                return self.infer_local_input(right, expected, actual, target, false);
            }
            self.coerce(actual.term, expected, right, source)?;
            return Ok(actual);
        }
        let diagnostic = if matches!(self.shape(expected).1, Some(Shape::Item(_, _, arguments, ..)) if arguments != store::List::EMPTY)
        {
            right
        } else {
            source
        };
        self.expect(right, expected, diagnostic, reachable)
    }

    fn operand_types(&mut self, op: BinaryOp, left: Term, right: Term, site: Site) -> Result<()> {
        if matches!(
            op,
            BinaryOp::Shl | BinaryOp::Shr | BinaryOp::ShlAssign | BinaryOp::ShrAssign
        ) {
            let lhs = self.scratch.terms.variable(Class::Integer);
            let rhs = self.scratch.terms.variable(Class::Integer);
            self.unify(left, lhs, site)?;
            self.unify(right, rhs, site)
        } else if self.is_never(left) || self.is_never(right) {
            Err(self.checker.error(site, "incompatible types"))
        } else {
            self.unify(left, right, site)
        }
    }

    fn valid_binary(&self, op: BinaryOp, ty: TypeId) -> bool {
        use BinaryOp::{
            Add, AddAssign, And, AndAssign, Assign, BitAnd, BitOr, BitXor, Div, DivAssign, Eq, Ge,
            Gt, Le, Lt, Mul, MulAssign, Ne, Or, OrAssign, Rem, RemAssign, Shl, ShlAssign, Shr,
            ShrAssign, Sub, SubAssign, XorAssign,
        };
        if matches!(ty, UNIT | NEVER) {
            return op.precedence() == COMPARISON;
        }
        if self.checker.for_lowir && matches!(self.checker.typed.types.get(ty), Shape::Pointer(..))
        {
            return op.precedence() == COMPARISON;
        }
        let Shape::Primitive(primitive) = self.checker.typed.types.get(ty) else {
            return false;
        };
        match op {
            Eq | Ne | Lt | Le | Gt | Ge => !matches!(primitive, Primitive::Str),
            Shl | Shr | ShlAssign | ShrAssign => matches!(primitive, Primitive::Integer(_)),
            BitAnd | BitOr | BitXor | AndAssign | OrAssign | XorAssign => {
                matches!(primitive, Primitive::Bool | Primitive::Integer(_))
            }
            And | Or => primitive == Primitive::Bool,
            Add | Sub | Mul | Div | Rem | AddAssign | SubAssign | MulAssign | DivAssign
            | RemAssign => matches!(primitive, Primitive::Integer(_) | Primitive::Float(_)),
            Assign => unreachable!(),
        }
    }

    fn rust_associated_callable(&self, def: DefId) -> bool {
        self.checker.typed.traits.method_traits.contains_key(&def)
            || self.checker.inherent.methods.contains_key(&def)
    }
}
