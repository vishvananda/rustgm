use super::super::declarations::generics::Argument;
use super::super::regions::OUTLIVES;
use super::super::regions::substitute::SignatureOrder;
use super::super::regions::types::Walk;
use super::{
    Adjustment, AggregateOp, Binder, BlockFlavor, Body, BodyScratch, Checker, Children, Class,
    ClosureId, DefId, DerefStep, ExpansionError, FactOffsets, Function, HashMap, Kind, Missing,
    ModuleId, NodeLink, NonZeroU32, Operation, Parameter, PendingAdjustment, PendingLiteral,
    PendingOp, Predicate, Region, RegionCoercion, RegionFact, RegionOrigin, RegionUnit, Relation,
    Result, Scalar, Shape, Site, Syntax, Term, Terms, TypeId, TypedCrate, Types, UNIT, UnaryOp,
    Value, declarations, instances, methods, store, terms,
};
use crate::source::output_index;
use store::{Abi, List};

mod environment;
mod inline;
mod return_places;
mod settled;
mod wildcard;
pub(in crate::names::types) use environment::Environment;
pub(super) use environment::{Access as CaptureAccess, PendingEnvironments, Uses as CaptureUses};
pub(in crate::names::types) use environment::{
    AdjustmentPath, Projection as CaptureProjection, prepend_receiver,
};
pub(super) use inline::InlineOutput;
mod signature;
use signature::{CapturedRegions, Scope};
pub(in crate::names::types) use signature::{SharedInputs, is_shared_input};
pub(super) use wildcard::Lexical;
pub(in crate::names::types) use wildcard::WildcardCaptures;

use crate::fasthash::HashSet;
use crate::names::external::CallTrait;

struct ClosureInputViews<'a> {
    input_views: Option<&'a [Option<TypeId>]>,
    receivers: Option<&'a HashMap<NonZeroU32, Option<NonZeroU32>>>,
}

type KnownClosureSignature = (TypeId, Vec<u32>);

type ReceiverRegions = HashMap<NonZeroU32, Option<NonZeroU32>>;

pub(super) type LateInputs = HashMap<ClosureId, HashSet<Region>>;

pub(super) use declarations::traits::ContextualCallable;

pub(super) struct CallableHint {
    pub(super) signature: Term,
    pub(super) kind: CallTrait,
}

#[derive(Clone, Copy)]
pub(in crate::names::types) struct SignatureOwner {
    pub(super) body: Site,
    pub(super) shared: bool,
    deferred: bool,
}

pub(super) fn foreign_signature_regions(
    typed: &TypedCrate,
    walk: &mut Walk,
    signature: TypeId,
    (enclosing, shared_unit): (u32, bool),
) -> bool {
    foreign_signature_regions_with(typed, walk, signature, enclosing, |_| !shared_unit)
}

fn foreign_signature_regions_with(
    crate_data: &TypedCrate,
    walk: &mut Walk,
    signature: TypeId,
    enclosing: u32,
    mut foreign_pending: impl FnMut(NonZeroU32) -> bool,
) -> bool {
    let types = &crate_data.types;
    if !types.has_regions(signature) {
        return false;
    }
    let Shape::Function {
        binders,
        parameters,
        result,
        ..
    } = types.get(signature)
    else {
        unreachable!();
    };
    types
        .lists
        .get(parameters)
        .iter()
        .copied()
        .chain([result])
        .any(|ty| {
            walk.any_free_region(crate_data, ty, |region| match region {
                Region::Pending(id) => foreign_pending(id),
                Region::Bound { depth: 0, index } => index >= binders,
                Region::Bound { depth: 1, index } => index >= enclosing,
                Region::Bound { .. } => true,
                _ => false,
            })
        })
        || walk.exhausted
}

fn imports_argument_lifetimes(
    typed: &TypedCrate,
    walk: &mut Walk,
    signature: TypeId,
    enclosing: u32,
) -> bool {
    if enclosing == 0 {
        return false;
    }
    let Shape::Function {
        binders: 0,
        parameters,
        result,
        ..
    } = typed.types.get(signature)
    else {
        return false;
    };
    let mut inputs = crate::fasthash::HashSet::default();
    for &ty in typed.types.lists.get(parameters) {
        for &region in &walk.summary(typed, ty).free {
            match region {
                Region::Bound { depth: 0, index } if index < enclosing => {
                    inputs.insert(region);
                }
                Region::Static | Region::Erased => {}
                _ => return false,
            }
        }
    }
    !inputs.is_empty()
        && walk.summary(typed, result).free.iter().all(|region| {
            matches!(region, Region::Static | Region::Erased) || inputs.contains(region)
        })
        && !walk.exhausted
}

pub(super) struct Pending {
    id: ClosureId,
    source: Site,
    root: Site,
    parameters: Vec<(Site, Option<DefId>)>,
    parent: Option<DefId>,
    infer_output_lifetimes: bool,
    imported_lifetimes: u32,
    enclosing_lifetimes: u32,
    private_capture_start: u32,
    state: State,
    facts: TraversalFacts,
}

impl Pending {
    // A parked closure and its caller share type variables. The caller
    // can use a concrete pointee without importing child-local regions.
    pub(super) fn result_pointee(
        &self,
        types: &Types,
        terms: &Terms,
    ) -> Option<(Site, Term, TypeId)> {
        let State::Deferred(child) = &self.state else {
            return None;
        };
        let scratch = child.scratch.full()?;
        let casts = scratch.inferred_casts.get()?;
        let shape = |term| terms.shape(types, terms.find_root(term));
        let Shape::Pointer(_, result) = shape(child.output)? else {
            return None;
        };
        let result = terms.find_root(result);
        terms.variable_class(result)?;
        let mut selected = None;
        for &index in casts {
            let (site, PendingOp::Cast(source, target)) = scratch.operations[index as usize] else {
                continue;
            };
            let Some(Shape::Pointer(_, pointee)) = shape(target) else {
                continue;
            };
            if terms.find_root(pointee) != result {
                continue;
            }
            let Some(Shape::Reference(_, _, from) | Shape::Pointer(_, from)) = shape(source) else {
                continue;
            };
            let from = terms.find_root(from).concrete()?;
            if types.has_regions(from)
                || types.has_parameters(from)
                || selected.is_some_and(|(_, _, ty)| ty != from)
            {
                return None;
            }
            selected = Some((site, result, from));
        }
        selected
    }

    pub(super) fn source_for(closures: &[Self], id: ClosureId) -> Option<Site> {
        let mut work: Vec<_> = closures.iter().collect();
        while let Some(closure) = work.pop() {
            if closure.id == id {
                return Some(closure.source);
            }
            work.extend(match &closure.state {
                State::Checked(checked) => &checked.children[..],
                State::Deferred(deferred) => deferred
                    .scratch
                    .full()
                    .map_or(&[][..], |scratch| &scratch.pending_closures[..]),
            });
        }
        None
    }
}

enum State {
    Checked(Checked),
    Deferred(Deferred),
}

struct Checked {
    signature: TypeId,
    types: Vec<TypeId>,
    children: Vec<Pending>,
    late_inputs: Option<Box<LateInputs>>,
    transfer: bool,
}

struct Deferred {
    module: ModuleId,
    signature: Term,
    output: Term,
    regions: RegionUnit,
    binder: Option<Binder>,
    universal_slots: u32,
    lexical_slots: u32,
    open_components: Vec<Term>,
    // Creator terms bound here, saved in this body's lifetime frame.
    body_holes: Box<[(Term, TypeId)]>,
    owned_inputs: Vec<(NonZeroU32, Option<Region>)>,
    trait_owner: Option<DefId>,
    scoped_self: Option<(DefId, TypeId)>,
    creator: Option<Box<settled::Creator>>,
    scratch: DeferredScratch,
}

enum DeferredScratch {
    Full(Box<BodyScratch>),
    InlineBorrow(Box<inline::BorrowFacts>),
}

impl DeferredScratch {
    fn full(&self) -> Option<&BodyScratch> {
        match self {
            Self::Full(scratch) => Some(scratch),
            Self::InlineBorrow(_) => None,
        }
    }
}

struct Signature {
    term: Term,
    output: Term,
    output_hint: Option<Term>,
    parameters: Vec<(Site, Option<DefId>)>,
    parameter_facts_end: usize,
    infer_input_lifetimes: bool,
    infer_output_lifetimes: bool,
    late_capture: Option<Site>,
    inline_output: Option<InlineOutput>,
    // Caller terms of the contextual signature that were still open. The
    // body may settle them in its own frame; the caller reads its own.
    context_holes: Vec<Term>,
}

// A contextual signature: its term, binders, inputs and result.
type ClosureContext = (Term, u32, List, Term);

// A child's type equations share the enclosing inference arena. Its
// obligations and typed uses stay together until its own body is published.
struct TraversalFacts {
    start: FactStart,
    links: Vec<(Site, NodeLink)>,
    scalars: Vec<Scalar>,
    operations: Vec<(Site, Operation<TypeId>)>,
    adjustments: Vec<(Site, Adjustment<TypeId>, TypeId)>,
    regions: Vec<RegionFact>,
    uses: Vec<(Site, Site, Predicate)>,
    annotations: Vec<(Site, Site, TypeId)>,
    promotions: Vec<(u32, Site)>,
    dispatch: Vec<u32>,
}

struct FactStart {
    node: FactOffsets,
    regions: usize,
    uses: usize,
    annotations: usize,
    promotions: usize,
    dispatch: usize,
}

impl FactStart {
    fn new(typed: &TypedCrate) -> Result<Self> {
        Ok(Self {
            node: typed.fact_offsets()?,
            regions: typed.regions.len(),
            uses: typed.contracts.uses.len(),
            annotations: typed.contracts.annotations.len(),
            promotions: typed.contracts.promotion_inputs.len(),
            dispatch: typed.contracts.dispatch_proofs.len(),
        })
    }

    fn take(self, typed: &mut TypedCrate, root: Site) -> Result<TraversalFacts> {
        Ok(TraversalFacts {
            links: typed.links.split_off(self.node.links as usize),
            scalars: typed.scalars.split_off(self.node.scalars as usize),
            operations: typed.operations.split_off(self.node.operations as usize),
            adjustments: typed.adjustments.split_off(self.node.adjustments as usize),
            regions: typed.regions.split_off(self.regions),
            uses: typed.contracts.uses.split_off(self.uses),
            annotations: typed.contracts.annotations.split_off(self.annotations),
            promotions: typed.contracts.promotion_inputs.split_off(self.promotions),
            dispatch: typed
                .contracts
                .dispatch_proofs
                .iter()
                .enumerate()
                .skip(self.dispatch)
                .filter(|(_, proof)| proof.body == root)
                .map(|(index, _)| output_index(index))
                .collect::<std::result::Result<_, _>>()?,
            start: self,
        })
    }
}

impl TraversalFacts {
    fn publish(
        self,
        typed: &mut TypedCrate,
        body: u32,
        deferred: Option<&mut Deferred>,
    ) -> Result<()> {
        let current = FactStart::new(typed)?;
        if let Some(DeferredScratch::Full(scratch)) = deferred.map(|deferred| &mut deferred.scratch)
        {
            let offset = self.start.node.links as usize;
            for (link, _) in &mut scratch.callable_uses {
                *link = *link - offset + current.node.links as usize;
            }
            if let Some(projections) = scratch.local_projections.pending.as_mut() {
                projections.rebase_callable_alias_inputs(self.start.regions, current.regions);
            }
        }
        for &index in &self.dispatch {
            let proof = &mut typed.contracts.dispatch_proofs[index as usize];
            let shift =
                |index: u32, old: usize, new: usize| output_index(index as usize - old + new);
            proof.facts = shift(proof.facts.start, self.start.regions, current.regions)?
                ..shift(proof.facts.end, self.start.regions, current.regions)?;
            proof.requirements = shift(proof.requirements.start, self.start.uses, current.uses)?
                ..shift(proof.requirements.end, self.start.uses, current.uses)?;
        }
        typed.links.extend(self.links);
        typed.scalars.extend(self.scalars);
        typed.operations.extend(self.operations);
        typed.adjustments.extend(self.adjustments);
        typed.regions.extend(self.regions);
        typed.contracts.uses.extend(self.uses);
        typed.contracts.annotations.extend(self.annotations);
        typed
            .contracts
            .promotion_inputs
            .extend(self.promotions.into_iter().map(|(_, site)| (body, site)));
        Ok(())
    }
}

impl Checked {
    fn take(signature: TypeId, scratch: &mut BodyScratch) -> Self {
        Self {
            signature,
            types: std::mem::take(&mut scratch.template_types),
            children: std::mem::take(&mut scratch.pending_closures),
            late_inputs: scratch.late_closure_inputs.take(),
            transfer: scratch.transfer_seen,
        }
    }
}

impl Body<'_, '_> {
    // Validate the implementation selected by an annotation in a closure's
    // signature without binding its caller's lifetimes to that selection.
    pub(super) fn queue_closure_trait(
        &mut self,
        site: Site,
        mut goal: declarations::traits::Application,
    ) {
        let typed = &mut self.checker.typed;
        let mut lifetimes = typed.types.region_lists.get(goal.lifetimes).to_vec();
        let mut aliases = HashMap::default();
        for region in &mut lifetimes {
            if matches!(*region, Region::Bound { depth: 0, .. }) {
                *region = *aliases.entry(*region).or_insert_with(|| {
                    self.regions
                        .fresh(&mut typed.regions, site, RegionOrigin::Inference)
                });
            }
        }
        goal.lifetimes = typed.types.region_lists.intern(&lifetimes);
        self.queue_annotation_trait(site, goal);
    }

    pub(super) fn closure_expression(&self, site: Site) -> Option<Site> {
        match self.checker.syntax(site) {
            Syntax::Closure { .. } => Some(site),
            Syntax::ConstClosure(closure) => Some(site.child(closure)),
            _ => None,
        }
    }

    pub(super) fn direct_closure_callee(
        &mut self,
        callee: Site,
        source: Site,
        arguments: Children,
        reachable: bool,
    ) -> Result<Value> {
        let inputs = self.direct_closure_input_types(source, arguments);
        let previous = std::mem::replace(
            &mut self.direct_closure_inputs,
            inputs.map(|inputs| (source, inputs)),
        );
        let value = self.expression(callee, None, reachable);
        self.direct_closure_inputs = previous;
        value
    }

    fn direct_closure_input_types(
        &mut self,
        callee: Site,
        arguments: Children,
    ) -> Option<Box<[Option<TypeId>]>> {
        let Syntax::Closure {
            asynchronous: false,
            parameters,
            ..
        } = self.checker.syntax(callee)
        else {
            return None;
        };
        let file = self.checker.graph.modules.file(callee.file);
        let mut parameters = file
            .arena
            .children(parameters)
            .filter_map(|node| self.checker.graph.unwrapped(callee.child(node)));
        let mut types = Vec::new();
        let mut infer_input = false;
        for (index, arg) in file
            .arena
            .children(arguments)
            .filter(|&node| file.configuration.is_active(node))
            .enumerate()
        {
            let parameter = parameters.next()?;
            let mut input = None;
            if let Syntax::Parameter(_, annotation) = self.checker.syntax(parameter) {
                infer_input |= annotation.is_none();
                let arg = self.transparent(callee.child(arg));
                if matches!(self.checker.syntax(arg), Syntax::Name | Syntax::Path(..))
                    && let Some(&def) = self.checker.references.get(&arg)
                    && let Some(ty) = self
                        .scratch
                        .locals
                        .get(&def)
                        .and_then(|&term| self.scratch.terms.root(term).concrete())
                        .or_else(|| {
                            self.deferred_closure_inputs
                                .as_ref()?
                                .get(&def)
                                .map(|&(_, ty)| ty)
                        })
                        // A captured local must use the caller's capture
                        // slot before we reserve the nested closure's
                        // lexical prefix. Its original definition names
                        // a different body's regions.
                        .or_else(|| {
                            self.closure_lexical
                                .as_ref()?
                                .import_local(
                                    def,
                                    &mut self.checker.typed.types,
                                    &mut self.scratch.terms,
                                    &mut self.scratch.substitutions,
                                )?
                                .concrete()
                        })
                        .or_else(|| self.checker.typed.definitions[def.index()])
                    && self.checker.typed.types.has_regions(ty)
                    && (annotation.is_none()
                        || matches!(self.checker.typed.types.get(ty), Shape::Reference(..)))
                {
                    input = Some(ty);
                }
            }
            if input.is_some() || !types.is_empty() {
                types.resize(index, None);
                types.push(input);
            }
        }
        // An expression such as a tuple or constructor can give the input
        // its creator's lifetimes through the expected result. Reserve the
        // lexical prefix even if there are no named inputs to import yet.
        (parameters.next().is_none() && (infer_input || !types.is_empty()))
            .then(|| types.into_boxed_slice())
    }

    pub(super) fn contextual_callable_type(
        &mut self,
        signature: ContextualCallable,
        quantified: u32,
    ) -> TypeId {
        signature.function_type(
            &mut self.checker.typed.types,
            quantified,
            &mut self.scratch.substitutions,
        )
    }

    fn closure_result_hint(
        &mut self,
        source: Site,
        hint: Option<Term>,
    ) -> Result<(Option<Term>, bool)> {
        if let Some(application) = self.named_opaque_application_for_hint(hint) {
            let predicates = self
                .checker
                .opaque_predicates(source, application, application)?;
            let types = &self.checker.typed.types;
            let Shape::Opaque(id, ..) = types.get(application) else {
                unreachable!()
            };
            let selected = self.checker.contextual_call_signature(
                predicates.into_iter().map(|(_, predicate)| predicate),
                |ty| matches!(types.get(ty), Shape::Opaque(owner, ..) if owner == id),
            );
            return self.normalize_opaque_closure_hint(source, hint, selected);
        }
        let Some((_, declared)) = self.opaque_return else {
            return Ok((hint, false));
        };
        let [(index, hidden)] = self.scratch.opaque_results.as_slice() else {
            return Ok((hint, false));
        };
        let terms = &self.scratch.terms;
        if !hint.is_some_and(|hint| terms.find_root(hint) == terms.find_root(*hidden)) {
            return Ok((hint, false));
        }
        let typed = &self.checker.typed;
        let Shape::Opaque(id, ..) = typed.types.get(declared) else {
            return Ok((hint, false));
        };
        if id.index != *index {
            return Ok((hint, false));
        }
        let declaration = typed
            .opaque_returns
            .as_ref()
            .ok_or(Missing("opaque return table"))?
            .get(id);
        // A quantified callable bound carries the same opaque declaration
        // with its captures shifted into the bound's scope.
        let selected = self.checker.contextual_call_signature(
            declaration.bounds.iter().map(|&(_, predicate)| predicate),
            |ty| matches!(typed.types.get(ty), Shape::Opaque(owner, ..) if owner == id),
        );
        self.normalize_opaque_closure_hint(source, hint, selected)
    }

    fn normalize_opaque_closure_hint(
        &mut self,
        source: Site,
        hint: Option<Term>,
        selected: Option<(ContextualCallable, u32)>,
    ) -> Result<(Option<Term>, bool)> {
        match selected {
            Some((signature, binders)) => {
                let consuming = signature.kind() == CallTrait::Once;
                let signature = self.contextual_callable_type(signature, binders);
                self.normalize_callable_type(source, signature.into(), false)
                    .map(|ty| (Some(ty), consuming))
            }
            None => Ok((hint, false)),
        }
    }

    pub(super) fn demand_closure(
        &mut self,
        source: Site,
        closure: Term,
        reachable: bool,
        pointer: bool,
    ) {
        if !reachable {
            return;
        }
        let (closure, Some(Shape::Closure(id, _, arguments, _))) = self.shape(closure) else {
            unreachable!()
        };
        let ordinary =
            arguments == List::EMPTY && !self.checker.typed.templates.contains_key(&id.symbol());
        let links = &mut self.checker.typed.links;
        let link = if ordinary {
            NodeLink::Closure(id)
        } else {
            self.scratch.callable_uses.push((links.len(), closure));
            if pointer {
                NodeLink::ClosurePointer(UNIT)
            } else {
                NodeLink::Callable(UNIT)
            }
        };
        links.push((source, link));
    }

    fn start_closure_template(&mut self, id: ClosureId) -> Result<(Option<DefId>, List)> {
        let Some(owner) = self.scratch.closure_parent else {
            return Ok((None, List::EMPTY));
        };
        let typed = &mut self.checker.typed;
        let arguments = if let Some(arguments) = self.scratch.closure_arguments {
            arguments
        } else {
            let inputs = typed.templates[&owner].rigid_inputs(typed, self.checker.graph)?;
            let arguments = typed.types.arguments.intern(&inputs);
            self.scratch.closure_arguments = Some(arguments);
            arguments
        };
        typed
            .templates
            .insert(id.symbol(), instances::Template::closure(owner, Vec::new()));
        Ok((Some(owner), arguments))
    }

    pub(super) fn closure_source(&self) -> Option<Site> {
        self.closure_lexical.as_ref().map(|lexical| lexical.source)
    }

    fn record_closure_owner(&mut self, id: ClosureId) {
        if self.checker.requests.type_names
            && let Some(owner) = self
                .closure_lexical
                .as_ref()
                .map(|lexical| lexical.id.symbol())
                .or(self.scratch.closure_contract_owner)
                .or(self.initializer)
        {
            self.checker
                .typed
                .named_closures
                .get_or_insert_with(Box::default)
                .insert(id, owner);
        }
        if self
            .checker
            .library
            .is_some_and(|library| library.publish_metadata)
        {
            self.checker
                .typed
                .closure_lexical_owners
                .get_or_insert_with(Box::default)
                .insert(id, (self.regions.root, self.inline_parent));
        }
    }

    pub(super) fn const_closure(
        &mut self,
        site: Site,
        source: Site,
        hint: Option<Term>,
    ) -> Result<Value> {
        let graph = self.checker.graph;
        if !graph.requests_feature("const_closures")
            && !graph.expansion.as_ref().is_some_and(|expanded| {
                expanded.permits_feature(site.file, self.checker.span(site).start, "const_closures")
            })
        {
            return Err(self
                .checker
                .error(site, "const closure requires the const_closures feature"));
        }
        let Syntax::Closure {
            asynchronous: false,
            parameters,
            result,
            body,
            ..
        } = self.checker.syntax(source)
        else {
            unreachable!()
        };
        let value = self.closure(
            (source, true, false),
            true,
            source.child(body),
            parameters,
            result.map(|node| source.child(node)),
            hint,
        )?;
        Ok(self.simple(source, value))
    }

    fn enclosing_closure_scope(&self) -> (u32, Option<DefId>) {
        // A nested callback can use a region imported by an enclosing
        // capture before the enclosing closure has finished its signature.
        let enclosing_slots = self
            .closure_lexical
            .as_ref()
            .map_or(self.universal_slots, |lexical| {
                self.universal_slots.max(lexical.regions.end())
            });
        let trait_owner = self.trait_owner.filter(|owner| {
            // Early lifetime evidence requires a distinct import into the
            // child proof. Type-only predicates already have rigid identities.
            let contracts = &self.checker.typed.contracts;
            contracts.body_universals.get(owner).copied().unwrap_or(0) == 0
                && contracts.arities.get(owner).copied().unwrap_or(0) == 0
        });
        (enclosing_slots, trait_owner)
    }

    pub(super) fn closure(
        &mut self,
        (source, constant, asynchronous): (Site, bool, bool),
        reachable: bool,
        root: Site,
        parameters: Children,
        result: Option<Site>,
        hint: Option<Term>,
    ) -> Result<Value> {
        if (self.const_argument.in_discriminant || self.const_query) && !constant {
            return Err(self
                .checker
                .error(source, "closure requires a supported body owner"));
        }
        let (mut hint, mut consuming) = self.closure_result_hint(source, hint)?;
        consuming |= self.callback_kind == Some((source, CallTrait::Once));
        if let Some(current) = hint
            && let Some(callback) = self.aggregate_closure_hint(current)?
        {
            hint = Some(callback.signature);
            consuming = callback.kind == CallTrait::Once;
        }
        if let Some(signature) = hint {
            self.infer_tuple_parameters(source, parameters, signature)?;
        }
        let (enclosing_slots, trait_owner) = self.enclosing_closure_scope();
        let enclosing_lifetimes = if hint.is_none() && result.is_none() {
            enclosing_slots
        } else {
            0
        };
        let id = self.reserve_closure(source, constant, asynchronous)?;
        let (parent, arguments) = self.start_closure_template(id)?;
        let (mut scratch, module) = (
            self.scratch.closure_spare.take().unwrap_or_default(),
            self.module,
        );
        let outer_binder = self.binder.as_ref();
        let input_views = self
            .direct_closure_inputs
            .as_ref()
            .filter(|(callee, _)| *callee == source)
            .map(|(_, inputs)| &inputs[..]);
        let written_inputs = self.written_closure_inputs(source, parameters);
        let imports = enclosing_slots != 0
            && (result.is_some()
                || hint.is_some()
                || input_views.is_some()
                || written_inputs
                // Inherited bounds keep the owner's early lifetime indices.
                // Reserve their lexical slots before captures can assign
                // different meanings to those indices in discovery order.
                || trait_owner
                    .and_then(|owner| self.checker.typed.contracts.signatures.get(&owner))
                    .is_some_and(|signature| !signature.early.is_empty()));
        let imported = imports.then_some(outer_binder).flatten();
        let names = imported.and_then(|binder| {
            if self.scratch.closure_names.is_none() {
                self.scratch.closure_names = binder.closure_names();
            }
            self.scratch.closure_names.clone()
        });
        let scope = Scope::new(
            &self.checker.typed,
            &mut self.scratch.region_types,
            (if imports { enclosing_slots } else { 0 }, names, consuming),
            hint.map(|term| (term, &self.scratch.terms)),
            input_views,
        );
        let prefix = scope.imported();
        // With no enclosing lifetime slots, rigid type bounds still apply
        // and can be inherited without remapping any region indices.
        let enclosing_contract = self
            .scratch
            .closure_contract_owner
            .filter(|_| imports || enclosing_slots == 0);
        let contract_owner = enclosing_contract.or(trait_owner);
        if let Some(owner) = contract_owner {
            self.checker
                .typed
                .closure_contract_owners
                .get_or_insert_with(Box::default)
                .insert(id.symbol(), owner);
        }
        let capture_regions = CapturedRegions::default();
        let target_feature_owner = self.scratch.target_feature_owner;
        if let Some(owner) = target_feature_owner {
            let features = self.checker.typed.target_features(owner);
            self.checker
                .typed
                .set_target_features(id.symbol(), features.inherited());
        }
        let mut child = Body::new(self.checker, &mut scratch, root, module, None, None);
        child.execution.propagates_unwind = child.checker.graph.source_options.unwind;
        child.execution.const_function = constant;
        if asynchronous {
            child.suspension = super::resumable::Suspension::AsyncFunction;
        }
        child.scratch.closure_body = true;
        child.scratch.retain_template = parent.is_some();
        child.scratch.closure_parent = parent;
        child.scratch.closure_contract_owner =
            contract_owner.or(self.scratch.closure_contract_owner.filter(|_| constant));
        child.scratch.target_feature_owner = target_feature_owner;
        child.scratch.closure_arguments = Some(arguments);
        child.closure_lexical = Some(Lexical {
            id,
            source,
            body: self.regions.root,
            locals: &self.scratch.locals,
            enclosing: self.closure_lexical.as_ref(),
            inherited_slots: if imports { enclosing_slots } else { 0 },
            signature: &scope,
            regions: &capture_regions,
            result_slots: NonZeroU32::MIN..NonZeroU32::MIN,
        });
        child.depth = self.depth;
        child.unsafe_context = self.unsafe_context;
        child.scoped_self = self.scoped_self;
        let starts = FactStart::new(&child.checker.typed)?;
        scope.retain_receiver_premises(
            root,
            self.scratch.callback_receiver_regions.as_deref(),
            &mut child.checker.typed.regions,
        );
        std::mem::swap(&mut child.scratch.terms, &mut self.scratch.terms);
        child.scratch.terms.enter_observer_scope();
        let outer = child.scratch.terms.enter_closure_frame();
        let checked = child.check_closure_body(
            (source, root),
            (parameters, result),
            hint,
            trait_owner,
            (&scope, &capture_regions, &starts),
            ClosureInputViews {
                input_views,
                receivers: self.scratch.callback_receiver_regions.as_deref(),
            },
        );
        child.pause_closure_traits();
        std::mem::swap(&mut child.scratch.terms, &mut self.scratch.terms);
        let (mut signature, known) = checked?;
        if let Some(operands) = child.scratch.deferred_numeric_operands.take() {
            // These variables belong to the shared inference table. A call
            // outside the closure can give one operand a numeric class.
            if let Some(pending) = self.scratch.deferred_numeric_operands.get_mut() {
                pending.extend_from(*operands);
            } else {
                self.scratch.deferred_numeric_operands.restore(operands);
            }
        }
        let mut facts = starts.take(&mut child.checker.typed, root)?;
        let capture_uses = child.scratch.capture_uses.take();
        let mut state = if let Some((signature, _)) = known.as_ref() {
            let checked = Checked::take(*signature, child.scratch);
            self.scratch.closure_spare = Some(scratch);
            State::Checked(checked)
        } else {
            let compact = signature.inline_output.is_some()
                && !constant
                && child.trait_owner.is_none()
                && child.scratch.closure_contract_owner.is_none()
                && child.scratch.target_feature_owner.is_none()
                && !child.scratch.retain_template
                && child.is_inline_literal_borrow(root);
            State::Deferred(Deferred {
                module,
                signature: signature.term,
                output: signature.output,
                regions: child.regions,
                binder: child.binder,
                universal_slots: child.universal_slots,
                lexical_slots: scope.lexical(),
                open_components: Vec::new(),
                body_holes: Box::default(),
                owned_inputs: Vec::new(),
                trait_owner: child.trait_owner,
                scoped_self: child.scoped_self,
                creator: None,
                scratch: if compact {
                    let facts = inline::BorrowFacts::take(&mut scratch);
                    self.scratch.closure_spare = Some(scratch);
                    DeferredScratch::InlineBorrow(Box::new(facts))
                } else {
                    DeferredScratch::Full(scratch)
                },
            })
        };
        let env = self.form_environment(source, id, capture_uses, (&scope, &capture_regions))?;
        // Forming the environment may finish an aggregate that contains a
        // newly settled element. Include that binding before leaving the frame.
        self.scratch
            .terms
            .include_creator_bindings(&mut signature.context_holes);
        self.scratch.terms.leave_closure_frame(outer);
        capture_regions.form_joins(self, source, id, &scope)?;
        capture_regions.record_origins(root, self.regions.root, &scope, &mut facts.regions);
        scope.constrain_receiver_inputs(
            (source, self.regions.root, root),
            &capture_regions,
            self.scratch.callback_receiver_regions.as_deref(),
            &mut facts.regions,
            &mut self.checker.typed,
            self.checker.body_regions.shared_closure_inputs.as_deref(),
        );
        let needs_caller_inference = known.is_none();
        let public = self.publish_closure_signature(
            (source, root, id),
            (&signature, known),
            (&scope, &capture_regions),
            &mut state,
            &facts,
        )?;
        // A written signature can require even an unused closure's creator
        // to supply a static lifetime. Resolve holes before checking the
        // exported signature, which keeps call-bound regions under its binder.
        if reachable && enclosing_slots != 0 && (written_inputs || result.is_some()) {
            self.scratch.inferred_well_formed.push((source, public));
        }
        self.scratch.pending_closures.push(Pending {
            id,
            source,
            root,
            parameters: signature.parameters,
            parent,
            infer_output_lifetimes: signature.infer_output_lifetimes,
            imported_lifetimes: prefix,
            enclosing_lifetimes: if needs_caller_inference {
                enclosing_lifetimes
            } else {
                0
            },
            private_capture_start: capture_regions.public_end(),
            state,
            facts,
        });
        let types = &mut self.checker.typed.types;
        Ok(Value::new(
            if let (Some(signature), Some(env)) = (public.concrete(), env.concrete()) {
                types
                    .intern(Shape::Closure(id, signature, arguments, env))
                    .into()
            } else {
                self.scratch
                    .terms
                    .closure(id, public, types.arguments.get(arguments), env)
            },
        ))
    }

    fn publish_closure_signature(
        &mut self,
        (source, root, id): (Site, Site, ClosureId),
        (signature, known): (&Signature, Option<(TypeId, Vec<u32>)>),
        captures: (&Scope, &CapturedRegions),
        state: &mut State,
        facts: &TraversalFacts,
    ) -> Result<Term> {
        let (public, shared) = if let Some(output) = signature.inline_output {
            (self.export_inline_closure_output(source, id, output), false)
        } else if let Some((ty, slots)) = known {
            let (scope, captures) = captures;
            let slots: Vec<_> = slots
                .into_iter()
                .map(|slot| (slot, self.region_var(source, RegionOrigin::Inference)))
                .collect();
            // Input holes may have settled while checking the body,
            // either from the context or inside a written parameter.
            // The earlier capture pass could not see their new slots.
            if !slots.is_empty() {
                self.forward_formed_requirements(
                    (id, source, root),
                    ty,
                    &slots,
                    (scope, captures),
                    facts,
                )?;
            }
            let public = scope.export(self, ty, captures, &slots)?;
            self.translate_context_holes(
                &signature.context_holes,
                (scope, captures, &slots),
                None,
                None,
            );
            (
                public.into(),
                scope.imported() != 0 || captures.has_imports() || !slots.is_empty(),
            )
        } else {
            self.export_closure_signature(
                (id, source, signature.term, signature.output_hint),
                (captures, &signature.context_holes),
                state,
                (
                    &facts.regions,
                    signature.parameter_facts_end - facts.start.regions,
                ),
            )?
        };
        let public = self.relate_exported_closure_output(source, public, signature.output_hint)?;
        let public = if shared
            && self.checker.for_lowir
            && signature.infer_output_lifetimes
            && signature.parameters.is_empty()
        {
            self.infer_captured_result(source, public)?
        } else {
            public
        };
        self.record_closure_signature_owner(
            id,
            public,
            shared,
            matches!(state, State::Deferred(_)),
        );
        self.record_creator((id, public), state, captures, &signature.context_holes);
        Ok(public)
    }

    // A named `|| Some(row)` can supply a fallback for a different borrow.
    // Infer its result in the creator's scope. The function coercion checks
    // variance and keeps the result within the captured borrow's lifetime.
    // Input-dependent results keep their existing input witnesses.
    fn infer_captured_result(&mut self, source: Site, public: Term) -> Result<Term> {
        let Some(ty) = self
            .scratch
            .terms
            .finish_known(&mut self.checker.typed.types, public)
            .map_err(|failure| self.checker.error(source, failure.message()))?
        else {
            return Ok(public);
        };
        let Shape::Function {
            binders: 0,
            parameters,
            result,
            unsafe_,
            abi,
            variadic,
        } = self.checker.typed.types.get(ty)
        else {
            return Ok(public);
        };
        if !self.checker.typed.types.has_regions(result) {
            return Ok(public);
        }
        let inferred = self.fresh_operand_regions_under(source, result, 1)?;
        if inferred == result {
            return Ok(public);
        }
        let signature = self.checker.typed.types.intern(Shape::Function {
            binders: 0,
            parameters,
            result: inferred,
            unsafe_,
            abi,
            variadic,
        });
        self.scratch.region_coercions.push((
            source,
            public,
            signature.into(),
            RegionCoercion::FunctionPointer,
        ));
        Ok(signature.into())
    }

    fn reserve_closure(
        &mut self,
        source: Site,
        constant: bool,
        asynchronous: bool,
    ) -> Result<ClosureId> {
        let id = ClosureId(self.checker.typed.closure_count);
        self.record_closure_owner(id);
        if constant {
            self.checker
                .typed
                .const_closures
                .get_or_insert_with(Box::default)
                .insert(id.symbol(), self.scratch.closure_contract_owner);
        }
        if asynchronous {
            self.checker.require_poll_contract(source)?;
            self.checker
                .typed
                .async_closures
                .get_or_insert_with(Box::default)
                .insert(id);
        }
        self.checker.typed.closure_count += 1;
        Ok(id)
    }

    fn check_closure_body(
        &mut self,
        (source, root): (Site, Site),
        (parameters, result): (Children, Option<Site>),
        hint: Option<Term>,
        trait_owner: Option<DefId>,
        (scope, capture_regions, starts): (&Scope, &CapturedRegions, &FactStart),
        ClosureInputViews {
            input_views,
            receivers,
        }: ClosureInputViews<'_>,
    ) -> Result<(Signature, Option<KnownClosureSignature>)> {
        if let Some(owner) = trait_owner {
            self.start_trait_assumptions(owner, 0)?;
        }
        let mut signature = self.closure_signature_and_body(
            source,
            parameters,
            result,
            hint,
            root,
            (scope, input_views, starts, receivers),
        )?;
        if signature.inline_output.is_some() {
            return Ok((signature, None));
        }
        self.infer_closure_nominals(source, signature.term)?;
        // A fully determined signature can be published with compact
        // facts. Only a child that still needs caller inference is parked.
        let mut known = self.known_type(source, signature.term)?;
        let mut inferred_places = self
            .scratch
            .capture_uses
            .as_ref()
            .is_some_and(|uses| uses.has_inferred_places(&self.scratch.terms));
        let pending_traits = known.is_none() && self.has_open_callable_traits();
        if (inferred_places || pending_traits)
            && self.checker.for_lowir
            && !self.checker.inspect_traits
            && self.checker.graph.has_source_sysroot()
        {
            // A call inside the closure can constrain its inputs even when
            // its output is known. This includes the trait calls generated
            // for `?`. Feed them back before the caller solves a projection
            // that depends on the closure's arguments or result.
            self.prepare_trait_assumptions()?;
            self.advance_callable_traits()?;
            // A dispatch can settle the last referent of an inferred
            // input. Bind its lifetimes using the completed proof.
            if pending_traits {
                known = self.known_type(source, signature.term)?;
            }
            inferred_places = self
                .scratch
                .capture_uses
                .as_ref()
                .is_some_and(|uses| uses.has_inferred_places(&self.scratch.terms));
        }
        if inferred_places
            && self.checker.for_lowir
            && self.checker.typed.opaque_returns.is_some()
            && let Some(work) = self.scratch.local_projections.pending.as_deref()
        {
            work.infer_captured_receivers(self.checker, &mut self.scratch.terms)?;
        }
        let known = if known.is_some() && !inferred_places && signature.late_capture.is_none() {
            Some(self.finish_formed_closure_signature(
                source,
                &mut signature,
                (scope, capture_regions, starts),
            )?)
        } else {
            signature.term =
                self.anchor_closure_inputs(signature.term, scope, capture_regions, starts, true)?;
            None
        };
        Ok((signature, known))
    }

    fn record_closure_signature_owner(
        &mut self,
        id: ClosureId,
        public: Term,
        shared: bool,
        deferred: bool,
    ) {
        let deferred = deferred && public.concrete().is_none();
        if (deferred || shared)
            && public.concrete().is_none_or(|signature| {
                foreign_signature_regions(
                    &self.checker.typed,
                    &mut self.scratch.region_types,
                    signature,
                    (0, false),
                )
            })
        {
            self.checker
                .typed
                .closure_signature_owners
                .get_or_insert_with(Box::default)
                .insert(
                    id,
                    SignatureOwner {
                        body: self.regions.root,
                        shared,
                        deferred,
                    },
                );
        }
    }

    fn finish_formed_closure_signature(
        &mut self,
        source: Site,
        signature: &mut Signature,
        (scope, captures, start): (&Scope, &CapturedRegions, &FactStart),
    ) -> Result<(TypeId, Vec<u32>)> {
        self.finish()?;
        let ty = self.finish_term(signature.term)?;
        let ty = self
            .anchor_closure_inputs(ty.into(), scope, captures, start, false)?
            .resolved_type()?;
        let (ty, caller_slots) = self.bind_inferred_closure_inputs(
            ty,
            source,
            start.regions,
            signature.infer_input_lifetimes,
        )?;
        let (ty, caller_slots) = if signature.infer_input_lifetimes {
            (ty, caller_slots)
        } else {
            self.scratch
                .terms
                .include_creator_bindings(&mut signature.context_holes);
            let ty =
                self.anchor_context_regions(ty, &signature.context_holes, start.regions, captures);
            let (ty, settled) =
                self.bind_settled_hole_inputs(ty, source, &signature.context_holes, start.regions);
            let mut caller_slots = caller_slots;
            caller_slots.extend(settled);
            caller_slots.sort_unstable();
            (ty, caller_slots)
        };
        if foreign_signature_regions(
            &self.checker.typed,
            &mut self.scratch.region_types,
            ty,
            (0, false),
        ) {
            return Err(self
                .checker
                .error(source, "closure signature has an unresolved lifetime"));
        }
        Ok((ty, caller_slots))
    }

    fn export_closure_signature(
        &mut self,
        (id, source, signature, hint): (ClosureId, Site, Term, Option<Term>),
        ((scope, captures), holes): ((&Scope, &CapturedRegions), &[Term]),
        state: &mut State,
        (facts, parameter_end): (&[RegionFact], usize),
    ) -> Result<(Term, bool)> {
        let shared = scope.imported() != 0 || captures.has_imports();
        let State::Deferred(deferred) = state else {
            unreachable!()
        };
        let (public, open, exported_inputs) = if let Some(ty) = signature.concrete() {
            (scope.export(self, ty, captures, &[])?.into(), None, None)
        } else {
            let inputs = self.export_closure_inputs(
                signature,
                facts,
                (parameter_end, captures.public_end() - scope.imported()),
                &mut deferred.owned_inputs,
            );
            // A caller may supply a borrowed type argument after
            // checking a factory, even without lexical parameters.
            // Track open fields in contextual results as well as holes
            // shared with a pending associated type.
            let (factory, deferred_result) = match self.shape(signature).1 {
                Some(Shape::Function {
                    binders,
                    parameters,
                    result,
                    ..
                }) if self.checker.for_lowir => match self.shape(result).1 {
                    Some(Shape::Aggregate(..) | Shape::Tuple(..)) => {
                        (parameters == List::EMPTY, true)
                    }
                    Some(Shape::Opaque(..)) => (false, true),
                    // An unconstrained result can acquire a borrow from a
                    // parameter when a later call chooses the input type.
                    None => (false, hint.is_some() || parameters != List::EMPTY),
                    // A higher-ranked deferred signature can still have open
                    // parameter holes whose settled lifetimes need translation
                    // on resumption when the result carries no unanchored
                    // body-local pending regions.
                    _ => (
                        false,
                        binders != 0
                            && self
                                .signature_regions(result, |region| {
                                    matches!(region, Region::Pending(_))
                                })
                                .is_empty(),
                    ),
                },
                _ => (false, false),
            };
            let projected_result = factory
                && deferred
                    .scratch
                    .full()
                    .and_then(|scratch| scratch.local_projections.pending.as_deref())
                    .is_some_and(|work| work.request_count() != 0);
            if shared || !inputs.is_empty() || deferred_result || projected_result {
                let (ty, mut open) =
                    scope.export_deferred(self, (id, source), signature, (captures, &inputs))?;
                if projected_result
                    && let Some(work) = deferred
                        .scratch
                        .full()
                        .and_then(|scratch| scratch.local_projections.pending.as_deref())
                {
                    work.include_projection_aliases(&self.scratch.terms, &mut open);
                }
                (ty, Some(open), Some(inputs))
            } else {
                (signature, None, Some(inputs))
            }
        };
        // A deferred body can already have bound a captured place, even
        // when the callable signature itself is concrete.
        self.translate_context_holes(
            holes,
            (scope, captures, &[]),
            exported_inputs.as_ref(),
            Some(deferred),
        );
        let shared = shared || open.is_some();
        if let Some(open) = open {
            let caller_result = self.closure_result_uses_caller_scope(public, &open, hint, scope);
            if !open.is_empty()
                && scope.lexical() != 0
                && let Some(Shape::Function {
                    binders: 0,
                    parameters,
                    ..
                }) = self.shape(public).1
                && (0..self
                    .scratch
                    .terms
                    .list_len(&self.checker.typed.types, public, parameters))
                    .any(|i| {
                        self.scratch
                            .terms
                            .list_child(&self.checker.typed.types, public, parameters, i)
                            .concrete()
                            .is_none()
                    })
            {
                // A later argument can supply a borrow inside a
                // destructured parameter. If that field is returned,
                // both positions must enter the signature together.
                self.scratch.terms.retain_caller_inputs(public);
            } else if caller_result {
                self.scratch.terms.retain_caller_child(public);
            }
            // Imported regions have separate slots. A resumed body that
            // borrows an input for the caller's result must still send the
            // corresponding outlives requirement back to its creator.
            // A nested result hole can also be settled by an associated
            // output of a second callable. That proof writes its arguments
            // under a signature binder. Translate those names on resumption.
            if !caller_result
                || captures.end() != scope.lexical()
                || scope.lexical() < self.universal_slots
                || matches!(self.shape(public).1,
                    Some(Shape::Function { result, .. })
                        if !open.contains(&self.scratch.terms.find_root(result)))
            {
                deferred.open_components = open;
            }
        }
        Ok((public, shared))
    }

    fn written_closure_inputs(&self, source: Site, parameters: Children) -> bool {
        self.checker
            .graph
            .modules
            .file(source.file)
            .arena
            .children(parameters)
            .any(|node| {
                self.checker
                    .graph
                    .unwrapped(source.child(node))
                    .is_some_and(|site| {
                        matches!(self.checker.syntax(site), Syntax::Parameter(_, Some(_)))
                    })
            })
    }

    pub(super) fn unresolved_closure_cast(&self, closure: Term) -> Option<ExpansionError> {
        let types = &self.checker.typed.types;
        let terms = &self.scratch.terms;
        let Shape::Closure(id, ..) = terms.shape(types, terms.find_root(closure))? else {
            return None;
        };
        let child = self
            .scratch
            .pending_closures
            .iter()
            .find(|child| child.id == id)?;
        let State::Deferred(child) = &child.state else {
            return None;
        };
        for &(site, operation) in &child.scratch.full()?.operations {
            let PendingOp::Cast(source, _) = operation else {
                continue;
            };
            if terms.shape(types, terms.find_root(source)).is_some() {
                continue;
            }
            let Syntax::Cast(operand, _) = self.checker.syntax(site) else {
                unreachable!()
            };
            let operand = self.transparent(site.child(operand));
            let declaration = match self.checker.syntax(operand) {
                Syntax::Call(callee, _) => self
                    .checker
                    .references
                    .get(&self.transparent(operand.child(callee)))
                    .and_then(|def| self.checker.typed.definitions[def.index()]),
                _ => None,
            };
            let associated = declaration.is_some_and(|ty| {
                let Shape::Item(_, signature, ..) = types.get(ty) else {
                    return false;
                };
                let Shape::Function { result, .. } = types.get(signature) else {
                    unreachable!()
                };
                matches!(types.get(result), Shape::Projection(..))
            });
            let failure = if associated {
                terms::Failure::OpaqueProjection
            } else {
                terms::Failure::Unresolved
            };
            return Some(self.checker.error(operand, failure.message()));
        }
        None
    }

    // A call inside a deferred closure may now have a known result head,
    // e.g. collect infers Result<Vec<_>, E> from the enclosing iterator.
    // Prove its ready bounds in the child's own environment. The caller
    // and child share type variables, but have separate trait observers.
    pub(super) fn advance_child_calls(&mut self) -> Result<()> {
        for index in 0..self.scratch.pending_closures.len() {
            self.advance_deferred_child(index, true)?;
        }
        Ok(())
    }

    pub(super) fn has_deferred_numeric_closure(&self) -> bool {
        self.scratch.pending_closures.iter().any(|pending| {
            let State::Deferred(child) = &pending.state else {
                return false;
            };
            self.deferred_closure_has_numeric(child)
        })
    }

    fn deferred_closure_has_numeric(&self, child: &Deferred) -> bool {
        self.term_has_numeric_variable(child.output) == Some(true)
            || self.term_has_numeric_variable(child.signature) == Some(true)
    }

    fn advance_deferred_child(&mut self, index: usize, projections: bool) -> Result<()> {
        let numeric = projections
            && matches!(
                &self.scratch.pending_closures[index].state,
                State::Deferred(child) if self.deferred_closure_has_numeric(child)
            );
        let pending = &mut self.scratch.pending_closures[index];
        let State::Deferred(child) = &mut pending.state else {
            return Ok(());
        };
        let DeferredScratch::Full(scratch) = &mut child.scratch else {
            return Ok(());
        };
        // Leave terms that require a binder translation for full
        // closure resumption, where their original names are restored.
        let output = self.scratch.terms.find_root(child.output);
        let stalled = projections
            && (numeric
                || output.concrete().is_none()
                    && matches!(
                        self.scratch.terms.shape(&self.checker.typed.types, output),
                        Some(Shape::Aggregate(..) | Shape::Tuple(..))
                    ));
        let open_traits = projections
            && (scratch.trait_work.has_open_work(
                self.checker.has_trait_predicates(),
                scratch.generic_items.len(),
            ) || !scratch.pending_closures.is_empty());
        if !child.body_holes.is_empty() {
            return Ok(());
        }
        if !stalled && !Self::has_pending_formations(scratch) {
            if open_traits {
                self.probe_deferred_child_traits(index)?;
            }
            return Ok(());
        }
        let mut own_binder_holes = Vec::new();
        if let Some(creator) = &child.creator
            && self
                .scratch
                .terms
                .needs_region_translation(&self.checker.typed.types, &child.open_components)
                .map_err(|failure| self.checker.error(pending.source, failure.message()))?
            && !translate_own_binder_components(
                self.checker,
                (
                    &mut self.scratch.terms,
                    &mut self.scratch.region_types,
                    &mut self.scratch.substitutions,
                ),
                (
                    pending.source,
                    child.lexical_slots,
                    child.universal_slots,
                    &child.open_components,
                ),
                creator,
                &mut own_binder_holes,
            )?
        {
            for hole in own_binder_holes.into_iter().rev() {
                self.scratch.terms.restore_hole(hole);
            }
            if stalled || open_traits {
                self.probe_deferred_child_traits(index)?;
            }
            return Ok(());
        }
        let start = FactStart::new(&self.checker.typed)?;
        let regions = std::mem::replace(&mut child.regions, RegionUnit::new(pending.root));
        let mut body = Body::with_regions(
            self.checker,
            scratch,
            regions,
            child.module,
            Some(child.output),
            child.binder.take(),
        );
        body.trait_owner = child.trait_owner;
        body.universal_slots = child.universal_slots;
        body.scoped_self = child.scoped_self;
        std::mem::swap(&mut body.scratch.terms, &mut self.scratch.terms);
        body.scratch.terms.enter_observer_scope();
        let result = body
            .prepare_trait_assumptions()
            .and_then(|()| body.advance_capture_formations())
            .and_then(|()| {
                if stalled {
                    body.advance_child_calls()?;
                    body.advance_callable_traits()?;
                    body.advance_numeric_operands()?;
                    body.advance_factory_projections()
                } else {
                    Ok(())
                }
            });
        body.pause_closure_traits();
        std::mem::swap(&mut body.scratch.terms, &mut self.scratch.terms);
        for hole in own_binder_holes.into_iter().rev() {
            self.scratch.terms.restore_hole(hole);
        }
        child.binder = body.binder;
        child.regions = body.regions;
        let added = start.take(&mut self.checker.typed, pending.root)?;
        let prior_regions = pending.facts.regions.len();
        let prior_uses = pending.facts.uses.len();
        for &dispatch_index in &added.dispatch {
            let proof = &mut self.checker.typed.contracts.dispatch_proofs[dispatch_index as usize];
            let shift =
                |value: u32, from: usize, to: usize| output_index(value as usize - from + to);
            let region_base = pending.facts.start.regions + prior_regions;
            let use_base = pending.facts.start.uses + prior_uses;
            proof.facts = shift(proof.facts.start, added.start.regions, region_base)?
                ..shift(proof.facts.end, added.start.regions, region_base)?;
            proof.requirements = shift(proof.requirements.start, added.start.uses, use_base)?
                ..shift(proof.requirements.end, added.start.uses, use_base)?;
        }
        pending.facts.links.extend(added.links);
        pending.facts.scalars.extend(added.scalars);
        pending.facts.operations.extend(added.operations);
        pending.facts.adjustments.extend(added.adjustments);
        pending.facts.regions.extend(added.regions);
        pending.facts.uses.extend(added.uses);
        pending.facts.annotations.extend(added.annotations);
        pending.facts.promotions.extend(added.promotions);
        pending.facts.dispatch.extend(added.dispatch);
        result
    }

    pub(super) fn unresolved_child_dispatch(
        &mut self,
        callee: Site,
        outer: &declarations::traits::Goal,
    ) -> Option<Site> {
        if self.scratch.pending_closures.is_empty() {
            return None;
        }
        let terms = &mut self.scratch.terms;
        let types = &self.checker.typed.types;
        let mut dependencies = Vec::new();
        terms
            .dependencies(
                types,
                std::iter::once(Argument::Type(outer.subject))
                    .chain(outer.arguments.iter().copied())
                    .chain(self.scratch.trait_work.call_operand_types(callee)),
                &mut dependencies,
            )
            .ok()?;
        if dependencies.is_empty() {
            return None;
        }
        let mut subject_dependencies = Vec::new();
        let mut children: Vec<_> = self.scratch.pending_closures.iter().rev().collect();
        while let Some(child) = children.pop() {
            let (work, output) = match &child.state {
                State::Checked(checked) => {
                    children.extend(checked.children.iter().rev());
                    continue;
                }
                State::Deferred(deferred) => {
                    let Some(scratch) = deferred.scratch.full() else {
                        continue;
                    };
                    (scratch, terms.find_root(deferred.output))
                }
            };
            children.extend(work.pending_closures.iter().rev());
            for (source, goal) in work.trait_work.unsettled_uses() {
                let subject = terms.find_root(goal.subject);
                let dispatch = matches!(
                    goal.origin,
                    Some(declarations::traits::GoalOrigin::Dispatch { .. })
                );
                let result_bound = subject == output && !goal.arguments.is_empty();
                if !result_bound
                    && (!dispatch || terms.shape(&self.checker.typed.types, subject).is_some())
                {
                    continue;
                }
                subject_dependencies.clear();
                terms
                    .dependencies(
                        &self.checker.typed.types,
                        std::iter::once(Argument::Type(subject))
                            .chain(goal.arguments.iter().copied().filter(|_| result_bound)),
                        &mut subject_dependencies,
                    )
                    .ok()?;
                if !subject_dependencies
                    .iter()
                    .any(|key| dependencies.binary_search(key).is_ok())
                {
                    continue;
                }
                // The child owns the dispatch whose Self is still unknown.
                // Consult its assumptions without publishing any equations
                // into the enclosing body's inference or region scope.
                let checkpoint = terms.checkpoint();
                let proof = declarations::traits::TraitProof::default().prove(
                    self.checker,
                    *source,
                    terms,
                    &work.trait_work.assumptions,
                    goal,
                    None,
                );
                terms.resolve_checkpoint(checkpoint, false);
                if matches!(proof, Ok(declarations::traits::Outcome::Deferred)) && dispatch
                    || result_bound && matches!(proof, Ok(declarations::traits::Outcome::Missing))
                {
                    return Some(*source);
                }
            }
        }
        None
    }

    fn contextual_result_lifetimes(
        &mut self,
        source: Site,
        output: Term,
        expected: Term,
        first: NonZeroU32,
    ) -> Result<Term> {
        if first == self.regions.next {
            return Ok(output);
        }
        // Preview only the slots written as elided result lifetimes.
        // Keep the outer call's type variables independent of this body.
        let terms = &mut self.scratch.terms;
        let checkpoint = terms.checkpoint();
        let related = terms.relate(
            &self.checker.typed.types,
            output,
            expected,
            Relation::Equal,
            true,
        );
        let mut replacements = HashMap::default();
        if related.is_ok() {
            for &(actual, bound) in &terms.region_pairs {
                if let Region::Pending(slot) = actual
                    && (first..self.regions.next).contains(&slot)
                    && matches!(bound, Region::Bound { depth: 0, .. })
                {
                    replacements.insert(actual, bound);
                }
            }
        }
        terms.resolve_checkpoint(checkpoint, false);
        if let Err(failure @ terms::Failure::Budget) = related {
            return Err(self.checker.error(source, failure.message()));
        }
        if replacements.is_empty() {
            return Ok(output);
        }
        for (&actual, &bound) in &replacements {
            self.checker.typed.regions.push(RegionFact::equality(
                self.regions.root,
                source,
                actual,
                bound,
            ));
        }
        self.scratch.substitutions.reset();
        Ok(self.rewrite_deferred_regions(output, &replacements, &mut HashMap::default()))
    }

    fn constrain_written_result_fields(
        &mut self,
        expected: Term,
        output: Term,
        source: Site,
    ) -> Result<()> {
        let (expected, shape) = self.shape(expected);
        if output.concrete().is_none() {
            // A written result such as Result<_, E> still borrows through
            // the contextual result. Its bound slots have already been
            // imported into the closure's scope. Use those slots for the
            // omitted type before checking the body against the signature.
            let mut bindings = Vec::new();
            if self.scratch.terms.expected_result_bindings(
                &self.checker.typed.types,
                (output, expected),
                &mut bindings,
            ) {
                for (hole, ty) in bindings {
                    let types = &self.checker.typed.types;
                    if types.has_regions(ty) && !types.contains_projection(ty) {
                        self.unify(hole, ty.into(), source)?;
                    }
                }
            }
        }
        // A fold can share its accumulator's type with the callback result.
        // Resolve numeric tuple fields before looking up methods in the body.
        // Other fields can carry child lifetimes and need the usual export.
        if expected.concrete().is_some() {
            return Ok(());
        }
        let Some(Shape::Tuple(inputs)) = shape else {
            return Ok(());
        };
        let (output, Some(Shape::Tuple(outputs))) = self.shape(output) else {
            return Ok(());
        };
        let terms = &self.scratch.terms;
        let types = &self.checker.typed.types;
        let len = terms.list_len(types, expected, inputs);
        if len != terms.list_len(types, output, outputs) {
            return Ok(());
        }
        for index in 0..len {
            let terms = &self.scratch.terms;
            let types = &self.checker.typed.types;
            let input = terms.list_child(types, expected, inputs, index);
            if matches!(
                terms.variable_class(terms.find_root(input)),
                Some(Class::Integer | Class::Float)
            ) {
                let field = terms.list_child(types, output, outputs, index);
                if matches!(self.shape(field).1, Some(Shape::Primitive(_))) {
                    self.unify(input, field, source)?;
                }
            }
        }
        Ok(())
    }

    /// The contextual signature a closure expression receives, as its
    /// signature term, binders, inputs and result, with the caller's terms
    /// in it that are still open.
    fn closure_context(&mut self, hint: Option<Term>) -> (Option<ClosureContext>, Vec<Term>) {
        let context = hint.and_then(|hint| {
            let (signature, shape) = self.shape(hint);
            let Shape::Function {
                binders,
                parameters,
                result,
                ..
            } = shape?
            else {
                return None;
            };
            Some((signature, binders, parameters, result))
        });
        let holes = context.map_or_else(Vec::new, |(signature, ..)| {
            self.scratch
                .terms
                .open_terms(&self.checker.typed.types, signature)
        });
        (context, holes)
    }

    fn inferred_closure_input(&mut self) -> Term {
        // A later call can supply a generic or overloaded operand.
        // Keep untyped parameters eligible for trait selection until
        // that call determines the operator's input types.
        let input = self.scratch.terms.variable(Class::Any);
        if self.checker.graph.has_source_sysroot() {
            self.scratch.terms.mark_open_operator_operand(input);
        }
        input
    }

    fn written_closure_input(
        &mut self,
        param: Site,
        annotation: Site,
        expected: Option<Term>,
        scope: &Scope,
        view: Option<TypeId>,
    ) -> Result<Term> {
        let written = self.annotation(annotation)?;
        if let Some(expected) = expected {
            self.relate(written, expected, Relation::Equal, param)?;
            self.binder
                .as_mut()
                .ok_or(Missing("lifetime binder"))?
                .relate_closure_input_regions(&self.scratch.terms.region_pairs);
            return Ok(expected);
        }
        if written.concrete().is_none()
            && let Some(view) = view
        {
            // The argument of an immediately called closure can settle holes
            // in a written input like &Batch<_>. Keep the parameter's own
            // binder and prove the argument normally at the call.
            let actual = scope.input(self, view);
            let bindings = self.expected_input_bindings(None, written, actual.into());
            self.apply_expected_input(param, written, &bindings)?;
        }
        Ok(written)
    }

    fn closure_signature_and_body(
        &mut self,
        source: Site,
        parameters: Children,
        result: Option<Site>,
        hint: Option<Term>,
        root: Site,
        (scope, input_views, facts, receivers): (
            &Scope,
            Option<&[Option<TypeId>]>,
            &FactStart,
            Option<&ReceiverRegions>,
        ),
    ) -> Result<Signature> {
        let hint = scope.context(self, source, hint)?;
        // A pattern can borrow from a reference produced in the body,
        // even if the callback takes only owned inputs. Keep its origin
        // so the output can name e.g. a field of a static enum.
        self.scratch.selection.track_borrow_origins = self.checker.for_lowir;
        let (context, context_holes) = self.closure_context(hint);
        let typed = &self.checker.typed;
        let count = context.map(|(signature, _, list, _)| {
            self.scratch.terms.list_len(&typed.types, signature, list)
        });
        let file = self.checker.graph.modules.file(source.file);
        let mut inputs = Vec::new();
        let mut bindings = Vec::new();
        self.binder = Some(Binder::closure_inputs(
            scope.names.clone(),
            scope.imported(),
            context.is_some(),
        ));
        for node in file.arena.children(parameters) {
            let Some(param) = self.checker.graph.unwrapped(source.child(node)) else {
                continue;
            };
            let Syntax::Parameter(pattern, annotation) = self.checker.syntax(param) else {
                unreachable!();
            };
            let expected = context
                .filter(|_| count.is_some_and(|count| inputs.len() < count))
                .map(|(signature, _, list, _)| {
                    self.scratch.terms.list_child(
                        &self.checker.typed.types,
                        signature,
                        list,
                        inputs.len(),
                    )
                });
            let pattern = source.child(pattern);
            let plain = self.direct_pattern(pattern);
            let view = input_views.and_then(|views| views.get(inputs.len()).copied().flatten());
            let input = if let Some(annotation) = annotation {
                self.written_closure_input(param, source.child(annotation), expected, scope, view)?
            } else {
                expected
                    .or_else(|| {
                        view.filter(|_| !plain)
                            .map(|input| scope.input(self, input).into())
                    })
                    .unwrap_or_else(|| self.inferred_closure_input())
            };
            let def = if plain {
                let binding = self.transparent(pattern);
                let def = self.checker.bindings.get(&binding).copied();
                if let Some(def) = def {
                    self.scratch.locals.insert(def, input);
                    self.scratch.local_types.push((def, input));
                    if expected.is_none()
                        && annotation.is_none()
                        && let Some(view) = view
                    {
                        let view = scope.input(self, view);
                        self.deferred_closure_inputs
                            .get_or_insert_with(Box::default)
                            .insert(def, (param, view));
                    }
                }
                self.record(binding, input, def, None);
                bindings.push((binding, def));
                def
            } else {
                self.select_binding(pattern, input, false, None)?;
                bindings.push((pattern, None));
                None
            };
            self.record(param, input, def, None);
            inputs.push(input);
        }
        if count.is_some_and(|count| count != inputs.len()) {
            return Err(self.checker.error(source, "incompatible types"));
        }
        let parameter_facts_end = self.checker.typed.regions.len();
        self.binder
            .as_mut()
            .ok_or(Missing("lifetime binder"))?
            .closure_output(context.is_some());
        let result_start = self.regions.next;
        let (output, output_hint, requested) = if let Some(result) = result {
            let mut output = self.annotation(result)?;
            if let Some((.., expected)) = context {
                self.constrain_written_result_fields(expected, output, result)?;
                output =
                    self.contextual_result_lifetimes(result, output, expected, result_start)?;
            }
            (output, None, Vec::new())
        } else {
            match context {
                Some((.., result)) => scope.infer_result(self, source, result, receivers),
                None => (self.scratch.terms.variable(Class::Any), None, Vec::new()),
            }
        };
        // Signature annotations use the closure's own binder. Mark them
        // before collecting local storage annotations from its body.
        for root in &mut self.scratch.annotation_roots {
            root.closure_signature = true;
        }
        // Record a hole in a written result such as `Option<_>` before the
        // body supplies the captured reference. Honor explicit lifetimes.
        let infer_output_lifetimes = context.is_none()
            && (result.is_none()
                || inputs.is_empty()
                    && output.concrete().is_none()
                    && self.signature_regions(output, |_| true).is_empty());
        if context.is_some() {
            self.closure_lexical
                .as_mut()
                .ok_or(Missing("closure lexical scope"))?
                .result_slots = result_start..self.regions.next;
        }
        let binders = self
            .binder
            .as_mut()
            .ok_or(Missing("lifetime binder"))?
            .closure_locals()
            .max(context.map_or(0, |(_, binders, _, _)| binders));
        let capture_regions = self
            .closure_lexical
            .as_ref()
            .ok_or(Missing("closure lexical scope"))?
            .regions;
        capture_regions.start(binders);
        self.universal_slots = binders;
        self.return_type = Some(output);
        if self.checker.constants.inspect
            && result.is_none()
            && context.is_none()
            && inputs.is_empty()
        {
            self.inferred_inline_output = self.inline_closure_tail(root);
        }
        self.expect(root, output, root, true)?;
        if let Some(inline) = self.inferred_inline_output.take()
            && let Some(inline_output) = self.infer_inline_closure_output(inline, output)
        {
            return Ok(Signature {
                term: inline_output.signature,
                output,
                output_hint,
                parameters: bindings,
                parameter_facts_end,
                infer_input_lifetimes: true,
                infer_output_lifetimes: true,
                late_capture: None,
                inline_output: Some(inline_output),
                context_holes,
            });
        }
        if let Some(inputs) = self.deferred_closure_inputs.take() {
            for (_, def) in &bindings {
                if let Some(def) = def
                    && let Some(&(param, view)) = inputs.get(def)
                {
                    self.relate(
                        self.scratch.locals[def],
                        view.into(),
                        Relation::Equal,
                        param,
                    )?;
                }
            }
        }
        let late_capture = self.complete_capture_accesses()?;
        let expected_result = context
            .filter(|_| result.is_none())
            .map(|(.., result)| result);
        let inferred_result = self.anchor_borrowed_outputs(
            output,
            (scope, capture_regions),
            facts,
            &mut inputs,
            (context.is_some(), expected_result, &requested),
        )?;
        if !context_holes.is_empty() {
            self.equate_anchored_output(source, (output, inferred_result), &inputs)?;
        }
        if let Some(site) = late_capture {
            let lexical = self
                .closure_lexical
                .as_ref()
                .ok_or(Missing("closure lexical scope"))?;
            if !self.checker.for_lowir
                || self.checker.inspect_traits
                || self.execution.const_function
                || !self
                    .scratch
                    .capture_uses
                    .as_ref()
                    .ok_or(Missing("closure capture uses"))?
                    .can_defer_formation(lexical.locals)?
            {
                return Err(self
                    .checker
                    .error(site, "captured place requires a known type"));
            }
        }
        let binders = capture_regions.end();
        self.universal_slots = binders;
        let signature = self.scratch.terms.structure(
            &mut self.checker.typed.types,
            Shape::Function {
                binders,
                parameters: List::EMPTY,
                result: inferred_result,
                unsafe_: false,
                abi: Abi::Rust,
                variadic: false,
            },
            &inputs,
        );
        Ok(Signature {
            term: signature,
            output,
            output_hint,
            parameters: bindings,
            parameter_facts_end,
            // A written return type leaves holes in the input annotations
            // to be inferred from the body, just as for an inferred result.
            infer_input_lifetimes: context.is_none(),
            infer_output_lifetimes,
            late_capture,
            inline_output: None,
            context_holes,
        })
    }

    pub(super) fn relate_closure_input_view(&mut self, site: Site, expected: Term) -> Result<()> {
        if self.deferred_closure_inputs.is_none()
            || !matches!(self.shape(expected).1, Some(Shape::Reference(..)))
        {
            return Ok(());
        }
        let operand = self.transparent(site);
        if let Some(&def) = self.checker.references.get(&operand)
            && let Some((_, view)) = self
                .deferred_closure_inputs
                .as_mut()
                .ok_or(Missing("deferred closure inputs"))?
                .remove(&def)
        {
            // A reference input already required by this call can relate the
            // caller's known shape before checking its reborrow.
            self.relate(
                self.scratch.locals[&def],
                view.into(),
                Relation::Equal,
                site,
            )?;
        }
        Ok(())
    }
}

impl Checker<'_> {
    pub(super) fn finish_closure_collection(&mut self) {
        self.typed.closure_signature_owners = None;
        self.body_regions.shared_closure_inputs = None;
        self.typed.closures.sort_unstable_by_key(|body| body.def);
        if let Some(mentions) = &mut self.typed.closure_mentions {
            mentions.release_indexes();
        }
    }

    pub(in crate::names::types) fn finish_closures(
        &mut self,
        owner: &mut BodyScratch,
    ) -> Result<()> {
        if owner.pending_closures.is_empty() {
            return Ok(());
        }
        let mut regions = Walk::default();
        let mut late_inputs = owner.late_closure_inputs.take();
        let mut spare = owner.closure_spare.take();
        let mut inherited_holes = Vec::new();
        let mut forwarded = settled::ForwardedRequirements::default();
        let contract_owner = owner.closure_contract_owner;
        for child in owner.pending_closures.drain(..) {
            let inputs = late_inputs
                .as_mut()
                .and_then(|inputs| inputs.remove(&child.id));
            self.finish_closure(
                child,
                &mut owner.terms,
                &mut regions,
                inputs.as_ref(),
                contract_owner,
                &mut spare,
                &mut inherited_holes,
                &mut forwarded,
            )?;
        }
        forwarded.publish(&mut self.typed.regions);
        owner.closure_spare = spare;
        self.prepare_applications()
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "closure resumption passes shared scratch state alongside inherited settled holes and forwarded requirements"
    )]
    fn finish_closure(
        &mut self,
        pending: Pending,
        terms: &mut Terms,
        signature_regions: &mut Walk,
        late_inputs: Option<&HashSet<Region>>,
        contract_owner: Option<DefId>,
        spare: &mut Option<Box<BodyScratch>>,
        inherited_holes: &mut Vec<Term>,
        forwarded: &mut settled::ForwardedRequirements,
    ) -> Result<()> {
        let Pending {
            id,
            source,
            root,
            parameters,
            parent,
            infer_output_lifetimes,
            imported_lifetimes,
            enclosing_lifetimes,
            private_capture_start,
            mut state,
            facts,
        } = pending;
        let offsets = self.typed.fact_offsets()?;
        let body_facts = u32::try_from(self.typed.body_facts.len())?;
        let published = (self.typed.regions.len(), self.typed.contracts.uses.len());
        let deferred = match &mut state {
            State::Deferred(deferred) => Some(deferred),
            State::Checked(_) => None,
        };
        facts.publish(&mut self.typed, body_facts, deferred)?;
        let (
            Checked {
                signature,
                types: mut template_types,
                children,
                late_inputs: mut child_inputs,
                transfer,
            },
            resumed,
        ) = match state {
            State::Checked(checked) => (checked, None),
            State::Deferred(deferred) => self.resume_closure(
                (id, source),
                deferred,
                (terms, published),
                late_inputs,
                spare,
                inherited_holes,
                forwarded,
            )?,
        };
        let child_end = (self.typed.regions.len(), self.typed.contracts.uses.len());
        let saved_holes = inherited_holes.len();
        if let Some(resumed) = &resumed
            && let Some(settled) = &resumed.settled
        {
            inherited_holes.extend(settled.translated_holes());
        }
        let result = (|| {
            let types = &self.typed.types;
            if foreign_signature_regions(&self.typed, signature_regions, signature, (0, false)) {
                // Argument equations can supply rigid caller lifetimes after
                // the child was suspended.
                // Prove the child in its own frame with universals for those
                // inputs. An output slot still needs an actual input witness.
                if !imports_argument_lifetimes(
                    &self.typed,
                    signature_regions,
                    signature,
                    enclosing_lifetimes,
                ) {
                    return Err(self.error(source, "closure signature has an unresolved lifetime"));
                }
                self.typed
                    .contracts
                    .body_universals
                    .insert(id.symbol(), enclosing_lifetimes);
            }
            if !types.function_io_sized(signature) {
                // The method's predicates can make a closure input or output
                // sized even when the impl parameter was declared `?Sized`.
                let owner = contract_owner.or_else(|| {
                    self.typed
                        .closure_contract_owners
                        .as_deref()
                        .and_then(|owners| owners.get(&id.symbol()).copied())
                });
                let sized = match owner {
                    Some(owner) if self.typed.signature_assumes_sized(owner, signature) => true,
                    Some(owner) => self.trait_signature_sized(owner, source, signature, true)?,
                    None => false,
                };
                if !sized {
                    return Err(self.error(source, "function parameters and result must be sized"));
                }
            }
            let types = &self.typed.types;
            let Shape::Function {
                parameters: inputs,
                result,
                binders,
                ..
            } = types.get(signature)
            else {
                unreachable!()
            };
            // Without a contextual output binder, an inferred result cannot
            // borrow under a lifetime introduced by one of the closure's inputs.
            if infer_output_lifetimes
                && binders != 0
                && signature_regions.any_free_region(&self.typed, result, |region| {
                    matches!(region, Region::Bound { depth: 0, index }
                        if index >= imported_lifetimes && index < private_capture_start)
                })
            {
                let cause = if types.has_parameters(result) {
                    self.private_closure_input_source(
                        source,
                        result,
                        signature_regions,
                        imported_lifetimes..private_capture_start,
                    )
                } else {
                    source
                };
                return Err(self.error(cause, OUTLIVES));
            }
            let first = u32::try_from(self.typed.parameters.len())?;
            for (index, ((source, def), &ty)) in parameters
                .into_iter()
                .zip(self.typed.types.lists.get(inputs))
                .enumerate()
            {
                self.typed.parameters.push(Parameter {
                    source: source.node,
                    def,
                    ty,
                    index: u32::try_from(index)?,
                });
            }
            let signature = self.typed.closure_body_signature(id, signature);
            self.typed.closures.push(Function {
                hints: self
                    .attributes
                    .as_ref()
                    .map(|a| a.codegen_hints(source))
                    .unwrap_or_default(),
                def: id.symbol(),
                source,
                body: root,
                signature,
                parameters: (first, u32::try_from(self.typed.parameters.len())?),
                facts: body_facts,
            });
            if self.typed.is_const_closure(id.symbol()) {
                self.const_facts
                    .functions
                    .insert(id.symbol(), self.typed.closures.len() - 1);
                self.const_facts
                    .record_function(id.symbol(), offsets, self.typed.fact_offsets()?);
            }
            if let Some(owner) = parent {
                template_types.sort_unstable_by_key(|ty| ty.index());
                template_types.dedup();
                self.typed
                    .templates
                    .get_mut(&id.symbol())
                    .ok_or(Missing("body template for a symbol"))?
                    .complete_closure(owner, template_types);
            }
            if transfer && (parent.is_some() || !self.typed.aggregates.destructors.is_empty()) {
                self.typed.transfer_bodies.push(body_facts);
            }
            self.typed.body_facts.push(offsets);
            for child in children {
                if child.imported_lifetimes >= binders {
                    self.typed
                        .contracts
                        .enclosing_inputs
                        .ensure()
                        .insert(child.id.symbol(), (id.symbol(), inputs));
                }
                let inputs = child_inputs
                    .as_mut()
                    .and_then(|inputs| inputs.remove(&child.id));
                self.finish_closure(
                    child,
                    terms,
                    signature_regions,
                    inputs.as_ref(),
                    contract_owner,
                    spare,
                    inherited_holes,
                    forwarded,
                )?;
            }
            Ok(())
        })();
        inherited_holes.truncate(saved_holes);
        if let Some(resumed) = resumed {
            let forward = if result.is_ok()
                && let Some(creator) = resumed.creator.as_deref()
            {
                self.forward_child_settled_requirements(
                    (id, source, root),
                    (resumed.settled.as_ref(), creator, resumed.universal_slots),
                    (published, child_end),
                    forwarded,
                )
            } else {
                Ok(())
            };
            if let Some(settled) = resumed.settled {
                settled.restore_terms(terms);
            }
            for hole in resumed.restore.into_iter().rev() {
                terms.restore_hole(hole);
            }
            result?;
            return forward;
        }
        result
    }

    fn private_closure_input_source(
        &self,
        source: Site,
        result: TypeId,
        walk: &mut Walk,
        slots: std::ops::Range<u32>,
    ) -> Site {
        let regions: Vec<_> = walk.summary(&self.typed, result).free.iter().copied()
            .filter(|region| matches!(region, Region::Bound { depth: 0, index } if slots.contains(index)))
            .collect();
        let Syntax::Closure { parameters, .. } = self.syntax(source) else {
            unreachable!()
        };
        let mut annotations: Vec<_> = self
            .children(source, parameters)
            .filter_map(|parameter| {
                let parameter = self.graph.unwrapped(parameter)?;
                let Syntax::Parameter(_, Some(ty)) = self.syntax(parameter) else {
                    return None;
                };
                Some(parameter.child(ty))
            })
            .collect();
        let types = &self.typed.types;
        while let Some(annotation) = annotations.pop() {
            let Some(annotation) = self.graph.unwrapped(annotation) else {
                continue;
            };
            let Syntax::Type(_, children) = self.syntax(annotation) else {
                continue;
            };
            if self.typed.facts[annotation.file.index()][annotation.node.index()]
                .is_some_and(|ty| matches!(types.get(ty), Shape::Reference(_, region, _) if regions.contains(&region)))
            {
                return annotation;
            }
            annotations.extend(self.children(annotation, children));
        }
        source
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "resuming a parked closure threads shared scratch, inherited holes, and forwarded requirements"
    )]
    fn resume_closure(
        &mut self,
        (id, source): (ClosureId, Site),
        deferred: Deferred,
        (terms, published): (&mut Terms, (usize, usize)),
        late_inputs: Option<&HashSet<Region>>,
        spare: &mut Option<Box<BodyScratch>>,
        inherited_holes: &[Term],
        forwarded: &mut settled::ForwardedRequirements,
    ) -> Result<(Checked, Option<ResumedSettled>)> {
        let Deferred {
            module,
            signature,
            output,
            regions,
            binder,
            universal_slots,
            lexical_slots,
            open_components,
            body_holes,
            owned_inputs,
            trait_owner,
            scoped_self,
            creator,
            scratch,
        } = deferred;
        let (mut scratch, compact) = match scratch {
            DeferredScratch::Full(scratch) => (scratch, false),
            DeferredScratch::InlineBorrow(facts) => {
                let mut scratch = spare.take().unwrap_or_default();
                facts.restore(&mut scratch);
                (scratch, true)
            }
        };
        let mut creator = creator.filter(|creator| settled::can_forward(&self.typed, creator));
        let mut body =
            Body::with_regions(self, &mut scratch, regions, module, Some(output), binder);
        body.execution.const_function = body.checker.typed.is_const_closure(id.symbol());
        body.trait_owner = trait_owner;
        body.universal_slots = universal_slots;
        body.scoped_self = scoped_self;
        std::mem::swap(terms, &mut body.scratch.terms);
        // The creator may have exported these bindings through several
        // nested closures. Resume with this body's original names.
        let mut restore = Vec::with_capacity(body_holes.len());
        for &(hole, ty) in &body_holes {
            restore.extend(body.scratch.terms.translate_hole(hole, ty));
        }
        let settled = match &creator {
            Some(creator) => body.translate_settled_holes(
                &open_components,
                creator,
                (lexical_slots, universal_slots),
                inherited_holes,
            )?,
            None => None,
        };
        body.finish()?;
        let mut signature = body.finish_term(signature)?;
        if let Some(settled) = &settled {
            signature = body.extend_settled_binders(signature, settled);
        }
        let shared_inputs = body
            .checker
            .body_regions
            .shared_closure_inputs
            .as_deref_mut()
            .and_then(|inputs| inputs.take(id));
        let inputs = match (late_inputs, shared_inputs) {
            (Some(local), Some(mut shared)) => {
                shared.extend(local);
                Some(shared)
            }
            (None, shared) => shared,
            (Some(_), None) => None,
        };
        let (signature, input_regions) = body.import_late_closure_inputs(
            source,
            signature,
            inputs.as_ref().or(late_inputs),
            (lexical_slots, &owned_inputs),
            creator.as_deref_mut(),
        );
        for component in open_components {
            let translated = settled
                .as_ref()
                .and_then(|settled| settled.translated(component));
            let ty = match translated {
                Some(ty) => ty,
                None => body.finish_term(component)?,
            };
            // A late referent may carry caller endpoints. Reusing a local
            // pattern's numeric slot here would conflate different regions.
            if body
                .scratch
                .region_types
                .any_free_region(&body.checker.typed, ty, |region| {
                    let own_binder = matches!(
                        region,
                        Region::Bound { depth: 0, index }
                            if index >= lexical_slots
                                && index < universal_slots
                                && creator.as_ref().is_some_and(|creator| {
                                    creator
                                        .origins
                                        .get(index as usize)
                                        .copied()
                                        .flatten()
                                        .is_none()
                                })
                    );
                    !matches!(region, Region::Static | Region::Erased)
                        && !own_binder
                        && !settled
                            .as_ref()
                            .is_some_and(|settled| settled.names(region))
                        && (!input_regions.contains_key(&region)
                            || matches!(
                                region,
                                Region::Pending(id)
                                    if owned_inputs
                                        .binary_search_by_key(&id, |&(owned, _)| owned)
                                        .is_ok()
                            ))
                })
                || body.scratch.region_types.exhausted
            {
                return Err(body
                    .checker
                    .error(source, "closure signature has an unresolved lifetime"));
            }
        }
        if let Some(creator) = creator.as_deref() {
            body.forward_settled_requirements(
                (id, source),
                settled.as_ref(),
                creator,
                published,
                forwarded,
            )?;
        }
        let has_deferred_children = body
            .scratch
            .pending_closures
            .iter()
            .any(|child| matches!(child.state, State::Deferred(_)));
        let resumed = if has_deferred_children
            && (settled.is_some() || creator.is_some() || !restore.is_empty())
        {
            Some(ResumedSettled {
                settled,
                creator,
                restore,
                universal_slots: body.universal_slots,
            })
        } else {
            if let Some(settled) = settled {
                settled.restore(&mut body);
            }
            for hole in restore.into_iter().rev() {
                body.scratch.terms.restore_hole(hole);
            }
            None
        };
        std::mem::swap(terms, &mut body.scratch.terms);
        let checked = Checked::take(signature, &mut scratch);
        if compact {
            *spare = Some(scratch);
        }
        Ok((checked, resumed))
    }
}

struct ResumedSettled {
    settled: Option<settled::Settled>,
    creator: Option<Box<settled::Creator>>,
    restore: Vec<terms::SettledHole>,
    universal_slots: u32,
}

fn translate_own_binder_components(
    checker: &mut Checker<'_>,
    (terms, region_types, substitutions): (
        &mut Terms,
        &mut Walk,
        &mut super::super::regions::substitute::Substituter,
    ),
    (source, lexical, universal, components): (Site, u32, u32, &[Term]),
    creator: &settled::Creator,
    translated: &mut Vec<terms::SettledHole>,
) -> Result<bool> {
    let mut pending = Vec::new();
    let mut seen = HashSet::default();
    for (position, &component) in components.iter().enumerate() {
        let (captured, caller_frame) = creator.component_frame(position);
        let Some(ty) = terms
            .finish_known(&mut checker.typed.types, component)
            .map_err(|failure| checker.error(source, failure.message()))?
        else {
            if !captured
                && terms
                    .needs_region_translation(&checker.typed.types, &[component])
                    .map_err(|failure| checker.error(source, failure.message()))?
            {
                return Ok(false);
            }
            continue;
        };
        let visible = match checker.typed.types.get(ty) {
            Shape::Item(_, signature, ..) => signature,
            _ => ty,
        };
        let free = region_types.summary(&checker.typed, visible).free.clone();
        if region_types.exhausted {
            return Ok(false);
        }
        let mut needs_shift = false;
        for region in free {
            match region {
                Region::Static | Region::Erased => {}
                Region::Bound { depth, index } if !captured && depth == 1 && index < lexical => {
                    needs_shift = true;
                }
                Region::Bound { depth: 0, index } if caller_frame && index < lexical => {}
                Region::Bound { depth: 0, index }
                    if !caller_frame
                        && lexical + index < universal
                        && creator
                            .origins
                            .get((lexical + index) as usize)
                            .copied()
                            .flatten()
                            .is_none() =>
                {
                    if lexical != 0 {
                        needs_shift = true;
                    }
                }
                _ => return Ok(false),
            }
        }
        if needs_shift && seen.insert(component) {
            substitutions.reset();
            let shifted = substitutions.rewrite(&mut checker.typed.types, ty, 0, &|r, n| match r {
                Region::Bound { depth, index }
                    if !captured && depth == n + 1 && index < lexical =>
                {
                    Region::Bound { depth: n, index }
                }
                Region::Bound { depth, index }
                    if !caller_frame
                        && depth == n
                        && lexical != 0
                        && lexical + index < universal
                        && creator
                            .origins
                            .get((lexical + index) as usize)
                            .copied()
                            .flatten()
                            .is_none() =>
                {
                    Region::Bound {
                        depth,
                        index: lexical + index,
                    }
                }
                _ => r,
            });
            pending.push((component, shifted));
        }
    }
    for (component, shifted) in pending {
        if let Some(hole) = terms.translate_hole(component, shifted) {
            translated.push(hole);
        }
    }
    Ok(true)
}
