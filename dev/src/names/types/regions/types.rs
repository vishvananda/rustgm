use super::super::store::List;
use super::{
    DefId, Edge, HashMap, HashSet, LIMIT, Node, NonZeroU32, Predicate, Proof, Region,
    RegionCoercion, Shape, Site, TypeId, TypedCrate, Types, store,
};

#[derive(Default)]
pub(in crate::names::types) struct Summary {
    pub(in crate::names::types) free: Vec<Region>,
    pub(super) well_formed: Vec<(Region, Region)>,
    pub(super) rigid: Option<Box<ParameterSummary>>,
}

impl Summary {
    pub(in crate::names::types) fn required_static_regions(&self) -> impl Iterator<Item = Region> {
        self.well_formed.iter().filter_map(|&(longer, shorter)| {
            (shorter == Region::Static && longer != shorter).then_some(longer)
        })
    }
}

#[derive(Default)]
pub(super) struct ParameterSummary {
    pub(super) parameters: Vec<DefId>,
    pub(super) bounds: Vec<(DefId, Region)>,
    pub(super) projections: Option<Box<ProjectionSummary>>,
}

#[derive(Default)]
pub(super) struct ProjectionSummary {
    pub(super) types: Vec<TypeId>,
    pub(super) bounds: Vec<(TypeId, Region)>,
}

type SummaryVisit = (TypeId, u32, Option<Region>);
const RETAINED_SUMMARY_VISITS: usize = 128;

#[derive(Default)]
struct AsyncBlockIndex {
    scanned: usize,
    prefix_site: Option<Site>,
    defs: HashSet<DefId>,
}

impl AsyncBlockIndex {
    fn contains(&mut self, crate_data: &TypedCrate, def: DefId) -> bool {
        if self.defs.contains(&def) {
            return true;
        }
        let operations = &crate_data.operations;
        if operations.is_empty() {
            return false;
        }
        let monotonic = self.scanned <= operations.len()
            && self.prefix_site.is_none_or(|site| {
                self.scanned
                    .checked_sub(1)
                    .and_then(|index| operations.get(index))
                    .is_some_and(|&(recorded, _)| recorded == site)
            });
        let start = if monotonic { self.scanned } else { 0 };
        let mut next_scanned = start;
        let mut blocked = false;
        for (offset, &(site, operation)) in operations[start..].iter().enumerate() {
            if matches!(operation, super::super::Operation::AsyncBlock) {
                if let Some(ty) = crate_data
                    .facts
                    .get(site.file.index())
                    .and_then(|file| file.get(site.node.index()))
                    .copied()
                    .flatten()
                {
                    if let Shape::Future(id, ..) = crate_data.types.get(ty) {
                        self.defs.insert(id.owner);
                    }
                } else {
                    blocked = true;
                }
            }
            if !blocked {
                next_scanned = start + offset + 1;
            }
        }
        self.scanned = next_scanned;
        self.prefix_site = next_scanned
            .checked_sub(1)
            .and_then(|index| operations.get(index))
            .map(|&(site, _)| site);
        self.defs.contains(&def)
    }
}

fn resumable_block_captures(
    crate_data: &TypedCrate,
    async_blocks: &mut Option<Box<AsyncBlockIndex>>,
    ty: TypeId,
    id: store::OpaqueId,
) -> Option<Vec<TypeId>> {
    if crate_data.async_function(id.owner).is_some() || crate_data.async_closure_owner(ty).is_some()
    {
        return None;
    }
    if let Some(captures) = crate_data.resumable_block_captures(id.owner) {
        return Some(captures);
    }
    if id.index != 0
        || crate_data.operations.is_empty()
        || crate_data
            .definitions
            .get(id.owner.index())
            .is_some_and(Option::is_some)
    {
        return None;
    }
    // `Operation::AsyncBlock` is flushed into `crate_data.operations` strictly
    // after `finish_capture_environments()` populates `resumable_environments`,
    // and only in the same body-checking modes that populate it. A finished
    // local async block absent from `resumable_environments` therefore has
    // zero selected captures (whether it referenced no outer bindings or had
    // all mentions elided under disjoint capture).
    async_blocks
        .get_or_insert_with(Box::default)
        .contains(crate_data, id.owner)
        .then(Vec::new)
}

#[derive(Default)]
struct SummaryWork {
    stack: Vec<SummaryVisit>,
    visited: HashSet<SummaryVisit>,
    binder_scope: Option<Box<super::binder_scope::BinderScope>>,
    async_blocks: Option<Box<AsyncBlockIndex>>,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum RegionUse {
    #[default]
    General,
    Constraining,
    Runtime,
    Loan,
    Signature,
    ClosureDeclaration,
}

impl RegionUse {
    fn nominal_bounds(
        self,
        crate_data: &TypedCrate,
        (def, arguments, generics): (DefId, &[Region], List),
        depth: u32,
        bounds: &mut Vec<(Region, Region)>,
        bounds_seen: &mut HashSet<(Region, Region)>,
        stack: &mut Vec<SummaryVisit>,
    ) {
        use super::super::declarations::generics::Argument;
        let Some(nominal) = crate_data.contracts.nominals.get(&def) else {
            return;
        };
        let applied_region = |region| match region {
            Region::Bound { depth: 0, index } => outside(arguments[index as usize], depth),
            other => Some(other),
        };
        for &(longer, shorter) in &nominal.bounds {
            if self == Self::ClosureDeclaration && shorter != Region::Static {
                continue;
            }
            if let Some(pair) = applied_region(longer).zip(applied_region(shorter))
                && bounds_seen.insert(pair)
            {
                bounds.push(pair);
            }
        }
        let declared = nominal.declared.iter().filter_map(|&(_, predicate)| {
            let Predicate::Type(parameter, shorter) = predicate else {
                return None;
            };
            let Shape::Parameter(parameter, _) = crate_data.types.get(parameter) else {
                return None;
            };
            let &(owner, index) = crate_data.types.parameter_origins.get(&parameter)?;
            (owner == def).then_some((index, shorter))
        });
        let actuals = crate_data.types.arguments.get(generics);
        for (index, shorter) in nominal.parameter_bounds.iter().copied().chain(declared) {
            if self == Self::ClosureDeclaration && shorter != Region::Static {
                continue;
            }
            if let Some(Argument::Type(ty)) = actuals.get(index as usize)
                && let Some(shorter) = applied_region(shorter)
            {
                stack.push((ty.canonical_type(), depth, Some(shorter)));
            }
        }
    }

    fn runtime(self) -> bool {
        matches!(self, Self::Runtime | Self::Loan)
    }

    fn includes_signatures(self) -> bool {
        self.runtime() || self == Self::Signature
    }
}

#[derive(Default)]
struct IncludedTypes {
    applied_fields: bool,
    opaque_results: bool,
    projection_inputs: bool,
}

#[derive(Default)]
pub(in crate::names::types) struct Walk {
    summaries: HashMap<TypeId, Summary>,
    summary_work: Option<Box<SummaryWork>>,
    pub(in crate::names::types) exhausted: bool,
    usage: RegionUse,
    include: IncludedTypes,
    prove_outlives: bool,
    outlives: Option<Box<OutlivesView>>,
}

#[derive(Default)]
struct OutlivesView {
    roots: crate::fasthash::HashSet<TypeId>,
    alternative: Walk,
}

impl Walk {
    pub(in crate::names::types) fn constraining() -> Self {
        Self {
            usage: RegionUse::Constraining,
            ..Self::default()
        }
    }

    pub(in crate::names::types) fn clear(&mut self) {
        self.summaries.clear();
        if let Some(work) = &mut self.summary_work {
            work.binder_scope = None;
            work.async_blocks = None;
        }
        if let Some(outlives) = &mut self.outlives {
            outlives.roots.clear();
            outlives.alternative.clear();
        }
        self.exhausted = false;
    }

    pub(super) fn include_applied_fields(&mut self) {
        self.include.applied_fields = true;
    }

    pub(super) fn use_opaque_results(&mut self) {
        self.include.opaque_results = true;
    }

    pub(super) fn include_projection_inputs(&mut self) {
        self.include.projection_inputs = true;
    }

    pub(in crate::names::types) fn runtime() -> Self {
        Self {
            usage: RegionUse::Runtime,
            ..Self::default()
        }
    }

    pub(in crate::names::types) fn loan_use() -> Self {
        // An empty result need not store a pointer to carry an input
        // lifetime through its type to a later use.
        Self {
            usage: RegionUse::Loan,
            ..Self::default()
        }
    }

    pub(in crate::names::types) fn includes_signatures(&self) -> bool {
        self.usage.includes_signatures()
    }

    pub(in crate::names::types) fn closure_declaration() -> Self {
        Self {
            usage: RegionUse::ClosureDeclaration,
            ..Self::default()
        }
    }

    pub(in crate::names::types) fn signature_export() -> Self {
        Self {
            usage: RegionUse::Signature,
            ..Self::default()
        }
    }

    pub(in crate::names::types) fn formation_is_unconditional(
        &mut self,
        typed: &TypedCrate,
        ty: TypeId,
    ) -> bool {
        if typed.types.contains_projection(ty) {
            return false;
        }
        let summary = self.summary(typed, ty);
        summary
            .well_formed
            .iter()
            .all(|&(left, right)| left == right || left == Region::Static)
            && summary.rigid.as_ref().is_none_or(|rigid| {
                rigid.bounds.is_empty()
                    && rigid
                        .projections
                        .as_ref()
                        .is_none_or(|projections| projections.bounds.is_empty())
            })
            && !self.exhausted
    }

    pub(in crate::names::types) fn any_free_region(
        &mut self,
        crate_data: &TypedCrate,
        ty: TypeId,
        mut matches: impl FnMut(Region) -> bool,
    ) -> bool {
        let types = &crate_data.types;
        if !types.has_regions(ty) {
            return false;
        }
        if let Shape::Reference(_, region, referent) = types.get(ty)
            && !types.has_regions(referent)
        {
            // A single outer region requires no cached walk or relation list.
            return matches(region);
        }
        self.summary(crate_data, ty)
            .free
            .iter()
            .copied()
            .any(matches)
    }

    pub(super) fn outlives_summary(&mut self, typed: &TypedCrate, ty: TypeId) -> &Summary {
        // Nominal outlives uses declared arguments. Applied fields still
        // participate in formation. Opaque values can use a public promise.
        self.summary(typed, ty);
        if let Some(outlives) = self
            .outlives
            .as_mut()
            .filter(|work| work.roots.contains(&ty))
        {
            let walk = &mut outlives.alternative;
            walk.include.opaque_results = true;
            walk.prove_outlives = true;
            walk.include.projection_inputs = self.include.projection_inputs;
            let summary = walk.summary(typed, ty);
            // The caller checks both budgets after consuming the summary.
            return summary;
        }
        &self.summaries[&ty]
    }

    pub(super) fn outlives_exhausted(&self) -> bool {
        self.exhausted
            || self
                .outlives
                .as_ref()
                .is_some_and(|work| work.alternative.exhausted)
    }

    pub(in crate::names::types) fn summary(
        &mut self,
        crate_data: &TypedCrate,
        root: TypeId,
    ) -> &Summary {
        self.summaries.entry(root).or_insert_with(|| {
            let ty = root;
            let mut summary = Summary::default();
            let relevant = |ty| {
                crate_data.types.has_regions(ty)
                    || (!self.usage.runtime() && crate_data.types.has_parameters(ty))
            };
            if !relevant(ty) {
                return summary;
            }
            let SummaryWork {
                stack,
                visited: seen,
                binder_scope,
                async_blocks,
            } = self.summary_work.get_or_insert_with(Box::default).as_mut();
            // The frontier and visit keys are temporary. Retain their
            // storage for the next uncached summary in this walk.
            stack.clear();
            seen.clear();
            stack.push((ty, 0, None));
            let mut free_seen = crate::fasthash::HashSet::default();
            let mut bounds_seen = crate::fasthash::HashSet::default();
            let mut parameters_seen = crate::fasthash::HashSet::default();
            let mut parameter_bounds_seen = crate::fasthash::HashSet::default();
            let mut result_bounds_seen = None;
            let mut needs_outlives_view = false;
            let mut expanded_fields = false;
            while let Some((ty, depth, parent)) = stack.pop() {
                if !relevant(ty) || !seen.insert((ty, depth, parent)) {
                    continue;
                }
                if seen.len() > LIMIT {
                    self.exhausted = true;
                    break;
                }
                match crate_data.types.get(ty) {
                    Shape::Reference(_, region, referent) => {
                        let region = outside(region, depth);
                        if let Some(region) = region {
                            if free_seen.insert(region) {
                                summary.free.push(region);
                            }
                            if let Some(parent) = parent
                                && bounds_seen.insert((region, parent))
                            {
                                summary.well_formed.push((region, parent));
                            }
                        }
                        stack.push((referent, depth, parent));
                        if let Some(region) = region
                            && Some(region) != parent
                            && self.usage != RegionUse::ClosureDeclaration
                        {
                            // A callable's local parameter can constrain its own
                            // well-formedness. Such a reference cannot contribute
                            // outlives assumptions to the enclosing signature.
                            let captures = if depth == 0 || !crate_data.types.has_regions(referent)
                            {
                                Some(false)
                            } else {
                                binder_scope.get_or_insert_with(Box::default).captures(
                                    &crate_data.types,
                                    referent,
                                    depth,
                                )
                            };
                            match captures {
                                Some(false) => stack.push((referent, depth, Some(region))),
                                Some(true) => {}
                                None => {
                                    self.exhausted = true;
                                    break;
                                }
                            }
                        }
                    }
                    Shape::Tuple(list) => {
                        for &element in crate_data.types.lists.get(list).iter().rev() {
                            stack.push((element, depth, parent));
                        }
                    }
                    Shape::Object(region, bounds) => {
                        let object_region = outside(region, depth);
                        if let Some(region) = object_region {
                            if free_seen.insert(region) {
                                summary.free.push(region);
                            }
                            if let Some(parent) = parent
                                && bounds_seen.insert((region, parent))
                            {
                                summary.well_formed.push((region, parent));
                            }
                        }
                        if self.prove_outlives {
                            continue;
                        }
                        let bounds = crate_data.types.object_bound_list(bounds);
                        if !bounds.is_empty() {
                            needs_outlives_view = true;
                        }
                        for &bound in bounds {
                            if let crate::names::types::store::ObjectBound::SelfOutlives(promise) =
                                bound
                                && let Some((from, to)) = object_region.zip(outside(promise, depth))
                                && bounds_seen.insert((from, to))
                            {
                                summary.well_formed.push((from, to));
                            }
                            let Some(inputs) = bound.inputs() else {
                                continue;
                            };
                            let nesting = depth + u32::from(inputs.binders != 0);
                            for &region in crate_data.types.region_lists.get(inputs.lifetimes) {
                                if let Some(region) = outside(region, nesting) {
                                    if free_seen.insert(region) {
                                        summary.free.push(region);
                                    }
                                    if let Some(parent) = parent
                                        && bounds_seen.insert((region, parent))
                                    {
                                        summary.well_formed.push((region, parent));
                                    }
                                }
                            }
                            for &argument in crate_data.types.arguments.get(inputs.arguments) {
                                if let super::super::declarations::generics::Argument::Type(ty) =
                                    argument
                                {
                                    stack.push((ty.canonical_type(), nesting, None));
                                }
                            }
                            if let Some(result) = bound.result() {
                                stack.push((result, nesting, None));
                            }
                        }
                    }
                    Shape::Array(_, [0, 0]) if self.usage == RegionUse::Runtime => {}
                    Shape::Generator(_, item, arguments) => {
                        stack.push((item, depth, parent));
                        push_argument_types(crate_data, stack, arguments, (depth, parent));
                    }
                    Shape::Coroutine(_, arguments) => {
                        push_argument_types(crate_data, stack, arguments, (depth, parent));
                    }
                    Shape::Pointer(_, t)
                    | Shape::Array(t, _)
                    | Shape::DependentArray(t, _)
                    | Shape::Pattern(t, _)
                    | Shape::Slice(t) => stack.push((t, depth, parent)),
                    Shape::Function {
                        parameters, result, ..
                    } => {
                        stack.push((result, depth + 1, parent));
                        for &parameter in crate_data.types.lists.get(parameters).iter().rev() {
                            stack.push((parameter, depth + 1, parent));
                        }
                    }
                    Shape::Aggregate(def, nominal, arguments, generics) => {
                        use super::super::declarations::generics::Argument;
                        for arg in crate_data.types.arguments.get(generics).iter().rev() {
                            if let Argument::Type(ty) = arg {
                                stack.push((ty.canonical_type(), depth, parent));
                            }
                        }
                        if self.include.applied_fields
                            && crate_data.types.has_parameters(ty)
                            && crate_data.aggregates.has_applied_fields(ty)
                        {
                            let mut pending = crate_data.aggregates.application_fields(nominal);
                            for variant in crate_data.aggregates.variants(nominal) {
                                let end =
                                    pending.partition_point(|&field| field < variant.fields.end);
                                let fields;
                                (fields, pending) = pending.split_at(end);
                                for &field in fields.iter().rev() {
                                    let declaration =
                                        crate_data.aggregates.fields[field as usize].ty;
                                    if super::super::aggregates::has_independent_reference_region(
                                        &crate_data.types,
                                        declaration,
                                    ) {
                                        continue;
                                    }
                                    if let Some(applied) =
                                        crate_data.aggregates.applied_field(ty, field).resolved()
                                    {
                                        expanded_fields = true;
                                        stack.push((applied, depth, parent));
                                    } else if let Some((referent, region)) = deferred_field_bound(
                                        &crate_data.types,
                                        declaration,
                                        arguments,
                                        generics,
                                        depth,
                                    ) {
                                        stack.push((referent, depth, Some(region)));
                                    }
                                }
                            }
                        }
                        let arguments = crate_data.types.region_lists.get(arguments);
                        for &argument in arguments {
                            if let Some(region) = outside(argument, depth) {
                                if free_seen.insert(region) {
                                    summary.free.push(region);
                                }
                                if let Some(parent) = parent
                                    && bounds_seen.insert((region, parent))
                                {
                                    summary.well_formed.push((region, parent));
                                }
                            }
                        }
                        self.usage.nominal_bounds(
                            crate_data,
                            (def, arguments, generics),
                            depth,
                            &mut summary.well_formed,
                            &mut bounds_seen,
                            stack,
                        );
                    }
                    Shape::Parameter(def, _) => {
                        let rigid = summary.rigid.get_or_insert_with(Box::default);
                        if parameters_seen.insert(def) {
                            rigid.parameters.push(def);
                        }
                        if let Some(parent) = parent
                            && parameter_bounds_seen.insert((def, parent))
                        {
                            rigid.bounds.push((def, parent));
                        }
                    }
                    Shape::Projection(..) | Shape::Opaque(..)
                        if self.usage == RegionUse::Constraining => {}
                    shape @ (Shape::Projection(_, _, lifetimes, arguments, ..)
                    | Shape::Opaque(_, _, lifetimes, arguments)
                    | Shape::Future(_, lifetimes, arguments)) => {
                        if self.include.opaque_results && matches!(shape, Shape::Projection(..)) {
                            let rigid = summary.rigid.get_or_insert_with(Box::default);
                            let projections = rigid.projections.get_or_insert_with(Box::default);
                            let (types, bounds) = result_bounds_seen.get_or_insert_with(|| {
                                (
                                    crate::fasthash::HashSet::default(),
                                    crate::fasthash::HashSet::default(),
                                )
                            });
                            if types.insert(ty) {
                                projections.types.push(ty);
                            }
                            if let Some(parent) = parent
                                && bounds.insert((ty, parent))
                            {
                                projections.bounds.push((ty, parent));
                            }
                            if !self.include.projection_inputs {
                                continue;
                            }
                        }
                        if (self.usage.runtime() || self.include.opaque_results)
                            && let Shape::Opaque(id, ..) = shape
                        {
                            let opaque = crate_data.opaque_by_id(id);
                            let guarantees = crate_data.types.region_lists.get(opaque.outlives);
                            if guarantees == [Region::Static] {
                                continue;
                            }
                            let single = matches!(guarantees, [Region::Bound { depth: 0, .. }]);
                            if self.include.opaque_results && !self.prove_outlives && single {
                                needs_outlives_view = true;
                            }
                            if (self.usage.runtime() && !guarantees.is_empty())
                                || (self.prove_outlives && single)
                            {
                                // A public guarantee bounds the value without
                                // requiring the rest of its captured inputs.
                                let captures = crate_data.types.region_lists.get(lifetimes);
                                for &slot in guarantees {
                                    let Region::Bound { depth: 0, index } = slot else {
                                        unreachable!()
                                    };
                                    let capture = opaque.captured_region(captures, index as usize);
                                    if let Some(region) = outside(capture, depth)
                                        && free_seen.insert(region)
                                    {
                                        summary.free.push(region);
                                    }
                                }
                                continue;
                            }
                        }
                        if let Shape::Future(id, ..) = shape
                            && !self.usage.includes_signatures()
                            && collect_async_block_summary(
                                crate_data,
                                async_blocks,
                                (ty, id, lifetimes, depth),
                                (
                                    self.usage == RegionUse::Constraining,
                                    self.include.opaque_results,
                                    self.include.projection_inputs,
                                    self.prove_outlives,
                                ),
                                (
                                    &mut summary,
                                    &mut free_seen,
                                    &mut parameters_seen,
                                    &mut result_bounds_seen,
                                ),
                                &mut self.exhausted,
                            )
                        {
                            continue;
                        }
                        // The inputs remain relevant to formation even when a
                        // selected associated definition erases them.
                        let (family_regions, family_arguments) = match shape {
                            Shape::Projection(_, subject, _, inputs) => {
                                stack.push((subject, depth, None));
                                crate_data.types.arguments.family_arguments(inputs)
                            }
                            _ => (List::EMPTY, List::EMPTY),
                        };
                        push_argument_types(crate_data, stack, family_arguments, (depth, None));
                        push_argument_types(crate_data, stack, arguments, (depth, None));
                        for &argument in crate_data
                            .types
                            .region_lists
                            .get(lifetimes)
                            .iter()
                            .chain(crate_data.types.region_lists.get(family_regions))
                        {
                            if let Some(region) = outside(argument, depth)
                                && free_seen.insert(region)
                            {
                                summary.free.push(region);
                            }
                        }
                    }
                    Shape::Closure(_, signature, _, env) => {
                        stack.push((env, depth, parent));
                        if self.usage.includes_signatures() {
                            // Signature export and value liveness both need
                            // the monomorphic slots, not each call's binders.
                            stack.push((signature, depth, parent));
                        }
                    }
                    Shape::Item(..) | Shape::Primitive(_) | Shape::Never | Shape::Foreign(_) => {}
                }
            }
            // Ordinary field types can only repeat the nominal inputs and
            // add static regions. A projection can introduce an independent
            // result requirement that belongs to field formation.
            if needs_outlives_view || expanded_fields && result_bounds_seen.is_some() {
                self.outlives
                    .get_or_insert_with(Box::default)
                    .roots
                    .insert(root);
            }
            // A wide root must not increase the cost of clearing the visit
            // table for each subsequent small root in this walk.
            if stack.capacity() > RETAINED_SUMMARY_VISITS {
                *stack = Vec::new();
            }
            if seen.capacity() > RETAINED_SUMMARY_VISITS {
                *seen = HashSet::default();
            }
            summary
        })
    }
}

fn push_argument_types(
    typed: &TypedCrate,
    stack: &mut Vec<SummaryVisit>,
    arguments: List,
    (depth, parent): (u32, Option<Region>),
) {
    use super::super::declarations::generics::Argument;
    for &argument in typed.types.arguments.get(arguments).iter().rev() {
        if let Argument::Type(ty) = argument {
            stack.push((ty.canonical_type(), depth, parent));
        }
    }
}

fn deferred_field_bound(
    types: &Types,
    field: TypeId,
    lifetimes: store::List,
    arguments: store::List,
    depth: u32,
) -> Option<(TypeId, Region)> {
    use super::super::declarations::generics::Argument;
    let Shape::Reference(_, Region::Bound { depth: 0, index }, referent) = types.get(field) else {
        return None;
    };
    let Shape::Parameter(parameter, _) = types.get(referent) else {
        unreachable!()
    };
    let lifetimes = types.region_lists.get(lifetimes);
    let slot = types.parameter_origins[&parameter].1 as usize;
    let Argument::Type(referent) = types.arguments.get(arguments)[slot] else {
        unreachable!()
    };
    // The aggregate supplies the reference region. Keep the field's
    // referent-outlives requirement without constructing the reference type.
    Some((
        referent.concrete()?,
        outside(lifetimes[index as usize], depth)?,
    ))
}

pub(in crate::names::types) fn outside(region: Region, depth: u32) -> Option<Region> {
    match region {
        Region::Bound {
            depth: binder,
            index,
        } => Some(Region::Bound {
            depth: binder.checked_sub(depth)?,
            index,
        }),
        region => Some(region),
    }
}

#[derive(Clone, Copy)]
struct Pair {
    left: TypeId,
    right: TypeId,
    variance: Variance,
    invariant_regions: bool,
    left_env: u32,
    right_env: u32,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Variance {
    Covariant,
    Contravariant,
    Invariant,
}

impl Variance {
    fn reverse(self) -> Self {
        match self {
            Self::Covariant => Self::Contravariant,
            Self::Contravariant => Self::Covariant,
            Self::Invariant => Self::Invariant,
        }
    }

    fn compose(self, inner: u8) -> Option<Self> {
        let outer = match self {
            Self::Covariant => 1,
            Self::Contravariant => 2,
            Self::Invariant => 3,
        };
        match super::nominals::compose(outer, inner) {
            1 => Some(Self::Covariant),
            2 => Some(Self::Contravariant),
            3 => Some(Self::Invariant),
            _ => None,
        }
    }
}

struct Frame {
    parent: u32,
    first: u32,
    count: u32,
    free: Option<NonZeroU32>,
}

#[derive(Default)]
pub(super) struct CompareScratch {
    frames: Vec<Frame>,
    stack: Vec<Pair>,
    work: usize,
}

impl CompareScratch {
    pub(super) fn start_body(&mut self) {
        self.work = LIMIT.saturating_mul(16);
    }
}

impl Proof {
    pub(in crate::names::types) fn forget_signature_summary(&mut self, signature: TypeId) {
        self.walk.summaries.remove(&signature);
    }

    pub(super) fn convert(
        &mut self,
        typed: &TypedCrate,
        actual: TypeId,
        expected: TypeId,
        kind: RegionCoercion,
        source: Site,
        body: Site,
    ) {
        if let RegionCoercion::RawElement(mutable) = kind {
            let variance = if mutable {
                Variance::Invariant
            } else {
                Variance::Covariant
            };
            self.compare_types(typed, actual, expected, source, (variance, None));
            return;
        }
        if matches!(kind, RegionCoercion::RawPointer) {
            let (
                Shape::Reference(_, _, from) | Shape::Pointer(_, from),
                Shape::Pointer(mutable, to),
            ) = (typed.types.get(actual), typed.types.get(expected))
            else {
                unreachable!();
            };
            let variance = if mutable {
                Variance::Invariant
            } else {
                Variance::Covariant
            };
            self.compare_types(typed, from, to, source, (variance, None));
            self.compare_unsized_storage(typed, from, to, source, variance);
            return;
        }
        if matches!(kind, RegionCoercion::CallInput) {
            // The operand owns the subtype requirement. Requiring the
            // reverse direction makes the enclosing contract invariant.
            self.compare_types_at(
                typed,
                actual,
                expected,
                (source, body),
                (Variance::Covariant, None),
            );
            return;
        }
        let source = if !matches!(kind, RegionCoercion::ProjectedArgument)
            && (matches!(typed.types.get(actual), Shape::Aggregate(..))
                || matches!(typed.types.get(expected), Shape::Aggregate(..))
                || matches!(
                    (typed.types.get(actual), typed.types.get(expected)),
                    (Shape::Item(..), Shape::Item(..))
                )) {
            body
        } else {
            source
        };
        if matches!(
            kind,
            RegionCoercion::Reborrow | RegionCoercion::ArrayToSlice
        ) && let (Shape::Reference(_, a, from), Shape::Reference(_, b, to)) =
            (typed.types.get(actual), typed.types.get(expected))
        {
            self.relate_regions(a, b, false, false, source);
            if from != to
                && let (Shape::Object(old, _), Shape::Object(new, _)) =
                    (typed.types.get(from), typed.types.get(to))
            {
                // The upcast already related the principal's arguments,
                // including any instantiated callable binder. Reopening
                // the signature as an invariant input would require the
                // destination lifetime to be universally quantified.
                self.relate_regions(old, new, false, false, source);
                return;
            }
            if from != to
                && matches!(typed.types.get(from), Shape::Aggregate(..))
                && let Some((old, new)) =
                    typed
                        .aggregates
                        .reborrowed_object_tail(&typed.types, from, to)
            {
                self.compare_types(typed, old, new, source, (Variance::Covariant, None));
                return;
            }
            if typed.types.sized(from) && !typed.types.sized(to) {
                self.well_formed(typed, expected, false, source);
                let variance = if matches!(typed.types.get(expected), Shape::Reference(true, ..)) {
                    Variance::Invariant
                } else {
                    Variance::Covariant
                };
                self.compare_unsized_storage(typed, from, to, source, variance);
            }
        }
        let swap = match (typed.types.get(actual), typed.types.get(expected)) {
            (Shape::Item(def, signature, ..), Shape::Item(other, ..)) if def == other => {
                let Shape::Function { parameters, .. } = typed.types.get(signature) else {
                    unreachable!()
                };
                let has_static = |ty| typed.contracts.static_item_arguments.contains(&(body, ty));
                has_static(actual)
                    || (!typed.types.lists.get(parameters).is_empty() && !has_static(expected))
            }
            _ => false,
        };
        if matches!(kind, RegionCoercion::FunctionCast) {
            // The cast target has already been opened by cast selection.
            self.universes += 1;
        }
        let (left, right) = if swap {
            (expected, actual)
        } else {
            (actual, expected)
        };
        let same_item = matches!((typed.types.get(left), typed.types.get(right)),
            (Shape::Item(a, ..), Shape::Item(b, ..)) if a == b);
        let first_node = self.nodes.len();
        let first_edge = self.requirements.len();
        let first_universe = self.universes;
        self.compare_with_free(typed, left, right, source, None);
        if same_item && left != right && self.nodes.len() > first_node {
            self.check_late_item_arguments(first_node, first_edge, first_universe, source);
        }
    }

    fn compare_unsized_storage(
        &mut self,
        crate_data: &TypedCrate,
        from: TypeId,
        to: TypeId,
        source: Site,
        variance: Variance,
    ) {
        let types = &crate_data.types;
        if !types.sized(from) || types.sized(to) || !matches!(types.get(from), Shape::Aggregate(..))
        {
            return;
        }
        let aggregates = &crate_data.aggregates;
        if let (
            Some(Shape::Array(from, _) | Shape::DependentArray(from, _)),
            Some(Shape::Slice(to)),
        ) = (
            aggregates.storage_tail(types, from),
            aggregates.storage_tail(types, to),
        ) && from != to
        {
            self.compare_types(crate_data, from, to, source, (variance, None));
        }
    }

    fn check_late_item_arguments(
        &mut self,
        first_node: usize,
        first_edge: usize,
        first_universe: u32,
        source: Site,
    ) {
        // Item substitutions check the late-bound signature in a second
        // environment. Its binder-local comparisons have the same shape,
        // so reuse the canonical traversal and remap only binder-local facts.
        let first_fresh_node = self.nodes.len();
        let universe_delta = self.universes - first_universe;
        for index in first_node..first_fresh_node {
            let fresh = match self.nodes[index] {
                Node::Universal(u) => Node::Universal(u + universe_delta),
                Node::Variable(u) => Node::Variable(u + universe_delta),
                _ => unreachable!(),
            };
            self.node(fresh);
        }
        self.universes += universe_delta;
        if self.overflow {
            return;
        }
        let delta = crate::arena_index::offset(first_fresh_node - first_node);
        let first_node = crate::arena_index::offset(first_node);
        for index in first_edge..self.requirements.len() {
            let Edge { longer, shorter } = self.requirements[index];
            if longer >= first_node && shorter >= first_node {
                self.require(longer + delta, shorter + delta, source);
            }
        }
    }

    pub(in crate::names::types) fn compare_with_free(
        &mut self,
        typed: &TypedCrate,
        actual: TypeId,
        expected: TypeId,
        source: Site,
        discarded: Option<NonZeroU32>,
    ) {
        self.compare_types(
            typed,
            actual,
            expected,
            source,
            (Variance::Covariant, discarded),
        );
    }

    pub(super) fn compare_types(
        &mut self,
        typed: &TypedCrate,
        actual: TypeId,
        expected: TypeId,
        source: Site,
        options: (Variance, Option<NonZeroU32>),
    ) {
        self.compare_types_at(typed, actual, expected, (source, source), options);
    }

    fn compare_types_at(
        &mut self,
        typed: &TypedCrate,
        actual: TypeId,
        expected: TypeId,
        sources: (Site, Site),
        (variance, discarded): (Variance, Option<NonZeroU32>),
    ) {
        if actual == expected || self.overflow {
            return;
        }
        if let Shape::Item(_, signature, ..) = typed.types.get(actual)
            && signature == expected
        {
            return;
        }
        let mut scratch = std::mem::take(&mut self.compare_scratch);
        scratch.frames.clear();
        scratch.stack.clear();
        let first = discarded.map(|slot| {
            let Some(first) = self
                .resolve(Region::Pending(slot))
                .and_then(NonZeroU32::new)
            else {
                unreachable!("freed binder must have a local region node");
            };
            first
        });
        scratch.frames.push(Frame {
            parent: 0,
            first: 2,
            count: self.universals,
            free: first,
        });
        if let Some(first) = first {
            scratch.frames.push(Frame {
                parent: 1,
                first: 2,
                count: self.universals,
                free: Some(crate::arena_index::advance(first, 1)),
            });
        }
        scratch.stack.push(Pair {
            left: actual,
            right: expected,
            variance,
            invariant_regions: false,
            left_env: 0,
            right_env: u32::from(first.is_some()),
        });
        self.drain_comparison(typed, sources, &mut scratch, false);
        self.compare_scratch = scratch;
    }

    /// Compares an implementation method's signature with the trait's
    /// signature instantiated for that implementation. As in rustc's method
    /// comparison, the trait signature's late-bound lifetimes become
    /// placeholders, and the well-formedness of its instantiated inputs and
    /// output is assumed for them. A receiver `&'r mut Cursor<'s>` thus
    /// implies `'s: 'r`, so the implementation may return `&'s u8` where
    /// the trait returns `&'r u8`.
    pub(in crate::names::types) fn compare_method_signature(
        &mut self,
        typed: &TypedCrate,
        actual: TypeId,
        expected: TypeId,
        source: Site,
    ) {
        let (
            Shape::Function {
                binders: left_binders,
                parameters: left_parameters,
                result: left_result,
                ..
            },
            Shape::Function {
                binders: right_binders,
                parameters: right_parameters,
                result: right_result,
                ..
            },
        ) = (typed.types.get(actual), typed.types.get(expected))
        else {
            self.compare_with_free(typed, actual, expected, source, None);
            return;
        };
        if actual == expected || self.overflow {
            return;
        }
        let mut scratch = std::mem::take(&mut self.compare_scratch);
        scratch.frames.clear();
        scratch.stack.clear();
        scratch.frames.push(Frame {
            parent: 0,
            first: 2,
            count: self.universals,
            free: None,
        });
        if scratch.work == 0 {
            self.overflow = true;
            self.compare_scratch = scratch;
            return;
        }
        scratch.work -= 1;
        // Open the binders as `compare_pair` does for a covariant pair:
        // placeholders for the trait, then variables for the implementation.
        self.universes += 1;
        let universe = self.universes;
        let right_env = self.frame(
            &mut scratch.frames,
            0,
            right_binders,
            Node::Universal(universe),
        );
        let left_env = self.frame(
            &mut scratch.frames,
            0,
            left_binders,
            Node::Variable(universe),
        );
        let inputs = typed.types.lists.get(right_parameters);
        for &ty in inputs.iter().chain([&right_result]) {
            self.assume_formation_in_frame(typed, ty, right_env, &scratch.frames, source);
        }
        let result = Pair {
            left: left_result,
            right: right_result,
            variance: Variance::Covariant,
            invariant_regions: false,
            left_env,
            right_env,
        };
        scratch.stack.push(result);
        for (&left, &right) in typed
            .types
            .lists
            .get(left_parameters)
            .iter()
            .zip(inputs)
            .rev()
        {
            scratch.stack.push(Pair {
                left,
                right,
                variance: Variance::Contravariant,
                ..result
            });
        }
        self.drain_comparison(typed, (source, source), &mut scratch, true);
        self.compare_scratch = scratch;
    }

    /// Assumes the well-formedness of `ty`, whose regions belong to `env`.
    fn assume_formation_in_frame(
        &mut self,
        typed: &TypedCrate,
        ty: TypeId,
        env: u32,
        frames: &[Frame],
        source: Site,
    ) {
        if !typed.types.has_regions(ty) && !typed.types.has_parameters(ty) {
            return;
        }
        let mut walk = std::mem::take(&mut self.walk);
        let summary = walk.summary(typed, ty);
        for &(longer, shorter) in &summary.well_formed {
            if let (Some(longer), Some(shorter)) = (
                self.in_frame(longer, env, frames),
                self.in_frame(shorter, env, frames),
            ) && longer != 0
                && longer != shorter
            {
                self.append(Edge { longer, shorter }, true, source);
            }
        }
        if let Some(rigid) = &summary.rigid {
            for &(parameter, shorter) in &rigid.bounds {
                if let Some(shorter) = self.in_frame(shorter, env, frames) {
                    let longer = self.parameter_node(parameter);
                    self.relate_rigid(longer, shorter, true, source);
                }
            }
        }
        self.overflow |= walk.exhausted;
        self.walk = walk;
    }

    fn drain_comparison(
        &mut self,
        typed: &TypedCrate,
        sources: (Site, Site),
        scratch: &mut CompareScratch,
        method: bool,
    ) {
        while let Some(pair) = scratch.stack.pop() {
            if scratch.work == 0 || self.overflow {
                self.overflow = true;
                break;
            }
            scratch.work -= 1;
            if pair.left == pair.right
                && (pair.left_env == pair.right_env || !typed.types.has_regions(pair.left))
            {
                continue;
            }
            self.compare_pair(
                typed,
                pair,
                sources,
                &mut scratch.frames,
                &mut scratch.stack,
                method,
            );
        }
    }

    fn compare_pair(
        &mut self,
        crate_data: &TypedCrate,
        mut pair: Pair,
        sources: (Site, Site),
        frames: &mut Vec<Frame>,
        stack: &mut Vec<Pair>,
        method: bool,
    ) {
        let types = &crate_data.types;
        let left = match types.get(pair.left) {
            Shape::Item(_, signature, ..) => types.get(signature),
            other => other,
        };
        let right = match types.get(pair.right) {
            Shape::Item(_, signature, ..) => types.get(signature),
            other => other,
        };
        if pair.variance == Variance::Invariant
            && !pair.invariant_regions
            && matches!(
                (left, right),
                (Shape::Function { .. }, Shape::Function { .. })
            )
        {
            // The two openings check the correspondence of bound regions
            // in both directions. Below them we already have both directions,
            // so another invariant callable needs only one opening per walk.
            stack.push(Pair {
                left: pair.right,
                right: pair.left,
                left_env: pair.right_env,
                right_env: pair.left_env,
                variance: Variance::Covariant,
                invariant_regions: true,
            });
            stack.push(Pair {
                variance: Variance::Covariant,
                invariant_regions: true,
                ..pair
            });
            return;
        }
        let region_variance = if pair.invariant_regions {
            Variance::Invariant
        } else {
            pair.variance
        };
        let mut descend = |left, right, variance| {
            stack.push(Pair {
                left,
                right,
                variance,
                ..pair
            });
        };
        match (left, right) {
            (Shape::Reference(_, a, ls), Shape::Reference(mutable, b, rs)) => {
                if let (Some(a), Some(b)) = (
                    self.in_frame(a, pair.left_env, frames),
                    self.in_frame(b, pair.right_env, frames),
                ) {
                    self.directed(a, b, region_variance, sources);
                }
                let variance = if mutable {
                    Variance::Invariant
                } else {
                    pair.variance
                };
                descend(ls, rs, variance);
            }
            (Shape::Pointer(mutable, ls), Shape::Pointer(_, rs)) => {
                descend(
                    ls,
                    rs,
                    if mutable {
                        Variance::Invariant
                    } else {
                        pair.variance
                    },
                );
            }
            (Shape::Object(a, left), Shape::Object(b, right)) => {
                use store::ObjectBound::Principal;
                if let (Some(a), Some(b)) = (
                    self.in_frame(a, pair.left_env, frames),
                    self.in_frame(b, pair.right_env, frames),
                ) {
                    self.directed(a, b, region_variance, sources);
                }
                // A coercion between function signatures also compares the
                // objects nested in their parameters. While the object's
                // own lifetime follows the position, matching principal
                // arguments must agree in both directions.
                if let (Some(&Principal(ld, l)), Some(&Principal(rd, r))) = (
                    types.object_bound_list(left).first(),
                    types.object_bound_list(right).first(),
                ) && ld == rd
                    && l.binders == 0
                    && r.binders == 0
                {
                    self.compare_invariant_inputs(
                        types,
                        pair,
                        [(l.lifetimes, l.arguments), (r.lifetimes, r.arguments)],
                        sources,
                        frames,
                        stack,
                    );
                }
            }
            (
                Shape::Array(ls, _) | Shape::DependentArray(ls, _) | Shape::Slice(ls),
                Shape::Array(rs, _) | Shape::DependentArray(rs, _) | Shape::Slice(rs),
            ) => {
                descend(ls, rs, pair.variance);
            }
            (Shape::Pattern(ls, left), Shape::Pattern(rs, right)) if left == right => {
                descend(ls, rs, pair.variance);
            }
            (Shape::Aggregate(def, _, l, la), Shape::Aggregate(_, _, r, ra)) => {
                use super::super::declarations::generics::Argument;
                let Some(nominal) = crate_data.contracts.nominals.get(&def) else {
                    return;
                };
                for ((&l, &r), &variance) in types
                    .arguments
                    .get(la)
                    .iter()
                    .zip(types.arguments.get(ra))
                    .zip(&nominal.argument_variance)
                {
                    if let (Argument::Type(l), Argument::Type(r), Some(variance)) =
                        (l, r, pair.variance.compose(variance))
                    {
                        descend(l.canonical_type(), r.canonical_type(), variance);
                    }
                }
                if l == r && pair.left_env == pair.right_env {
                    return;
                }
                for ((&l, &r), &v) in types
                    .region_lists
                    .get(l)
                    .iter()
                    .zip(types.region_lists.get(r))
                    .zip(&nominal.variance)
                {
                    if let (Some(a), Some(b), Some(variance)) = (
                        self.in_frame(l, pair.left_env, frames),
                        self.in_frame(r, pair.right_env, frames),
                        region_variance.compose(v),
                    ) {
                        self.directed(a, b, variance, sources);
                    }
                }
            }
            (Shape::Tuple(ls), Shape::Tuple(rs)) => {
                for (&l, &r) in types.lists.get(ls).iter().zip(types.lists.get(rs)).rev() {
                    descend(l, r, pair.variance);
                }
            }
            (
                Shape::Closure(left, signature, _, environment),
                Shape::Closure(right, target, _, storage),
            ) if left == right => {
                // Callable inference can shorten an enclosing reference
                // and must carry the same proof through the closure type.
                descend(environment, storage, pair.variance);
                descend(signature, target, pair.variance);
            }
            (Shape::Opaque(left, _, lr, la), Shape::Opaque(right, _, rr, ra))
            | (Shape::Future(left, lr, la), Shape::Future(right, rr, ra))
                if left == right =>
            {
                self.compare_invariant_inputs(
                    types,
                    pair,
                    [(lr, la), (rr, ra)],
                    sources,
                    frames,
                    stack,
                );
            }
            (Shape::Projection(left, ls, lr, la), Shape::Projection(right, rs, rr, ra))
                if left == right =>
            {
                use super::super::declarations::generics::Argument;
                let (lfr, lfa) = types.arguments.family_arguments(la);
                let (rfr, rfa) = types.arguments.family_arguments(ra);
                // An implementation must accept every lifetime chosen by
                // its trait caller, including lifetimes that only occur
                // in the parent trait of an associated type.
                if !method
                    && (lfr, lfa, rfr, rfa) == (List::EMPTY, List::EMPTY, List::EMPTY, List::EMPTY)
                {
                    return;
                }
                descend(ls, rs, Variance::Invariant);
                let arguments = types
                    .arguments
                    .get(la)
                    .iter()
                    .zip(types.arguments.get(ra))
                    .chain(
                        types
                            .arguments
                            .get(lfa)
                            .iter()
                            .zip(types.arguments.get(rfa)),
                    );
                for (&left, &right) in arguments {
                    if let (Argument::Type(left), Argument::Type(right)) = (left, right) {
                        descend(
                            left.canonical_type(),
                            right.canonical_type(),
                            Variance::Invariant,
                        );
                    }
                }
                let regions = types
                    .region_lists
                    .get(lr)
                    .iter()
                    .zip(types.region_lists.get(rr))
                    .chain(
                        types
                            .region_lists
                            .get(lfr)
                            .iter()
                            .zip(types.region_lists.get(rfr)),
                    );
                for (&left, &right) in regions {
                    if let (Some(left), Some(right)) = (
                        self.in_frame(left, pair.left_env, frames),
                        self.in_frame(right, pair.right_env, frames),
                    ) {
                        self.directed(left, right, Variance::Invariant, sources);
                    }
                }
            }
            (
                Shape::Function {
                    binders: l,
                    parameters: lp,
                    result: lr,
                    ..
                },
                Shape::Function {
                    binders: r,
                    parameters: rp,
                    result: rr,
                    ..
                },
            ) => {
                self.universes += 1;
                let universe = self.universes;
                let (left_node, right_node) = match pair.variance {
                    Variance::Contravariant => {
                        (Node::Universal(universe), Node::Variable(universe))
                    }
                    _ => (Node::Variable(universe), Node::Universal(universe)),
                };
                // Allocate placeholders before the variables instantiated against them.
                if matches!(right_node, Node::Universal(_)) {
                    pair.right_env = self.frame(frames, pair.right_env, r, right_node);
                    pair.left_env = self.frame(frames, pair.left_env, l, left_node);
                } else {
                    pair.left_env = self.frame(frames, pair.left_env, l, left_node);
                    pair.right_env = self.frame(frames, pair.right_env, r, right_node);
                }
                stack.push(Pair {
                    left: lr,
                    right: rr,
                    ..pair
                });
                for (&l, &r) in types.lists.get(lp).iter().zip(types.lists.get(rp)).rev() {
                    stack.push(Pair {
                        left: l,
                        right: r,
                        variance: pair.variance.reverse(),
                        ..pair
                    });
                }
            }
            _ => {}
        }
    }

    fn compare_invariant_inputs(
        &mut self,
        types: &Types,
        pair: Pair,
        [(lr, la), (rr, ra)]: [(List, List); 2],
        sources: (Site, Site),
        frames: &[Frame],
        stack: &mut Vec<Pair>,
    ) {
        use super::super::declarations::generics::Argument;
        for (&left, &right) in types.arguments.get(la).iter().zip(types.arguments.get(ra)) {
            if let (Argument::Type(left), Argument::Type(right)) = (left, right) {
                stack.push(Pair {
                    left: left.canonical_type(),
                    right: right.canonical_type(),
                    variance: Variance::Invariant,
                    ..pair
                });
            }
        }
        for (&left, &right) in types
            .region_lists
            .get(lr)
            .iter()
            .zip(types.region_lists.get(rr))
        {
            if let (Some(left), Some(right)) = (
                self.in_frame(left, pair.left_env, frames),
                self.in_frame(right, pair.right_env, frames),
            ) {
                self.directed(left, right, Variance::Invariant, sources);
            }
        }
    }

    fn directed(
        &mut self,
        left: u32,
        right: u32,
        variance: Variance,
        (source, invariant): (Site, Site),
    ) {
        if variance != Variance::Contravariant {
            self.require(left, right, source);
        }
        if variance != Variance::Covariant {
            let source = if variance == Variance::Invariant {
                invariant
            } else {
                source
            };
            self.require(right, left, source);
        }
    }

    fn frame(&mut self, frames: &mut Vec<Frame>, parent: u32, count: u32, node: Node) -> u32 {
        let index = crate::arena_index::offset(frames.len());
        frames.push(Frame {
            parent,
            first: crate::arena_index::offset(self.nodes.len()),
            count,
            free: frames[parent as usize].free,
        });
        for _ in 0..count {
            self.node(node);
        }
        index
    }

    fn in_frame(&self, region: Region, mut frame: u32, frames: &[Frame]) -> Option<u32> {
        let Region::Bound { depth, index } = region else {
            return frames[frame as usize]
                .free
                .map(NonZeroU32::get)
                .or_else(|| self.resolve(region));
        };
        for _ in 0..depth {
            let scope = &frames[frame as usize];
            if scope.parent == frame {
                return scope.free.map(NonZeroU32::get);
            }
            frame = scope.parent;
        }
        let scope = &frames[frame as usize];
        if scope.parent == frame
            && let Some(region) = scope.free
        {
            return Some(region.get());
        }
        (index < scope.count).then_some(scope.first + index)
    }
}

type ResultBoundsSeen = Option<(HashSet<TypeId>, HashSet<(TypeId, Region)>)>;

fn collect_async_block_summary(
    crate_data: &TypedCrate,
    async_blocks: &mut Option<Box<AsyncBlockIndex>>,
    (ty, id, lifetimes, depth): (TypeId, store::OpaqueId, List, u32),
    flags: (bool, bool, bool, bool),
    (summary, free_seen, parameters_seen, result_bounds_seen): (
        &mut Summary,
        &mut HashSet<Region>,
        &mut HashSet<DefId>,
        &mut ResultBoundsSeen,
    ),
    exhausted: &mut bool,
) -> bool {
    let Some(captures) = resumable_block_captures(crate_data, async_blocks, ty, id) else {
        return false;
    };
    if !crate_data.types.has_parameters(ty)
        && captures
            .iter()
            .any(|&capture| crate_data.types.has_parameters(capture))
    {
        return false;
    }
    if crate_data.types.has_parameters(ty) {
        collect_capture_rigids(
            crate_data,
            async_blocks,
            &captures,
            flags,
            (summary, parameters_seen, result_bounds_seen),
            exhausted,
        );
    }
    for &argument in crate_data.types.region_lists.get(lifetimes) {
        if let Some(region) = outside(argument, depth)
            && free_seen.insert(region)
        {
            summary.free.push(region);
        }
    }
    true
}

fn collect_capture_rigids(
    crate_data: &TypedCrate,
    async_blocks: &mut Option<Box<AsyncBlockIndex>>,
    captures: &[TypeId],
    (constraining, opaque_results, projection_inputs, prove_outlives): (bool, bool, bool, bool),
    (summary, parameters_seen, result_bounds_seen): (
        &mut Summary,
        &mut HashSet<DefId>,
        &mut ResultBoundsSeen,
    ),
    exhausted: &mut bool,
) {
    use super::super::declarations::generics::Argument;
    if !captures
        .iter()
        .any(|&ty| crate_data.types.has_parameters(ty))
    {
        return;
    }
    let mut stack: Vec<TypeId> = captures
        .iter()
        .copied()
        .filter(|&ty| crate_data.types.has_parameters(ty))
        .collect();
    let mut seen = HashSet::default();
    let push_args = |stack: &mut Vec<TypeId>, arguments: List| {
        for &arg in crate_data.types.arguments.get(arguments).iter().rev() {
            if let Argument::Type(ty) = arg {
                let ty = ty.canonical_type();
                if crate_data.types.has_parameters(ty) {
                    stack.push(ty);
                }
            }
        }
    };
    while let Some(ty) = stack.pop() {
        if !crate_data.types.has_parameters(ty) || !seen.insert(ty) {
            continue;
        }
        if seen.len() > LIMIT {
            *exhausted = true;
            break;
        }
        match crate_data.types.get(ty) {
            Shape::Parameter(def, _) => {
                let rigid = summary.rigid.get_or_insert_with(Box::default);
                if parameters_seen.insert(def) {
                    rigid.parameters.push(def);
                }
            }
            Shape::Projection(_, subject, _, inputs) => {
                if constraining {
                    continue;
                }
                if opaque_results && !crate_data.types.has_regions(ty) {
                    let rigid = summary.rigid.get_or_insert_with(Box::default);
                    let projections = rigid.projections.get_or_insert_with(Box::default);
                    let (types, _) = result_bounds_seen.get_or_insert_with(Default::default);
                    if types.insert(ty) {
                        projections.types.push(ty);
                    }
                    if !projection_inputs {
                        continue;
                    }
                }
                let (_, family_arguments) = crate_data.types.arguments.family_arguments(inputs);
                push_args(&mut stack, inputs);
                push_args(&mut stack, family_arguments);
                stack.push(subject);
            }
            Shape::Opaque(_, _, _, arguments) => {
                if !constraining {
                    push_args(&mut stack, arguments);
                }
            }
            Shape::Future(id, _, arguments) => {
                if let Some(nested) = resumable_block_captures(crate_data, async_blocks, ty, id) {
                    stack.extend(
                        nested
                            .into_iter()
                            .filter(|&inner| crate_data.types.has_parameters(inner)),
                    );
                } else {
                    push_args(&mut stack, arguments);
                }
            }
            Shape::Reference(_, _, child)
            | Shape::Pointer(_, child)
            | Shape::Array(child, _)
            | Shape::DependentArray(child, _)
            | Shape::Pattern(child, _)
            | Shape::Slice(child)
            | Shape::Closure(_, _, _, child) => stack.push(child),
            Shape::Tuple(list) => {
                stack.extend(crate_data.types.lists.get(list).iter().rev().copied());
            }
            Shape::Function {
                parameters, result, ..
            } => {
                stack.push(result);
                stack.extend(crate_data.types.lists.get(parameters).iter().rev().copied());
            }
            Shape::Aggregate(_, _, _, generics) | Shape::Coroutine(_, generics) => {
                push_args(&mut stack, generics);
            }
            Shape::Generator(_, item, arguments) => {
                stack.push(item);
                push_args(&mut stack, arguments);
            }
            Shape::Object(_, bounds) if !prove_outlives => {
                for &bound in crate_data.types.object_bound_list(bounds) {
                    if let Some(inputs) = bound.inputs() {
                        push_args(&mut stack, inputs.arguments);
                    }
                    if let Some(result) = bound.result() {
                        stack.push(result);
                    }
                }
            }
            Shape::Object(..)
            | Shape::Item(..)
            | Shape::Primitive(_)
            | Shape::Never
            | Shape::Foreign(_) => {}
        }
    }
}
