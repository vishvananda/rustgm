//! Bounded component walks distinguish symbolic result bounds from runtime inputs.
#[cfg(test)]
#[path = "../../../tests/invariants/caller_component_work.rs"]
mod tests;
use super::{
    Argument, BoundParts, Budget, ComponentLists, HashMap, HashSet, Kind, ParameterId, Parts,
    Projection, RegionId, Store, TypeId, children, free,
};
#[derive(Default)]
pub(super) struct Components {
    cache: HashMap<(TypeId, u16, ComponentKind), Vec<RegionId>>,
    parameters: HashMap<(TypeId, u16, ComponentKind), Vec<ParameterId>>,
    projections: HashMap<(TypeId, u16, ComponentKind), Vec<Projection>>,
    captures: HashMap<u16, crate::types::bound_uses::captures::Captures>,
    walk: Walk,
}
/// Incremental component traversal for roots with one target and component policy.
#[derive(Default)]
pub(super) struct Walk {
    work: Vec<(TypeId, u16)>,
    seen: HashSet<(TypeId, u16)>,
    regions: HashSet<RegionId>,
    parameter_seen: HashSet<ParameterId>,
}
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum ComponentKind {
    /// Minimal components, under separately required reference well-formedness.
    Outlives,
    /// Explicit type bounds include every referent component, even in assumptions.
    TypeBound,
    LiveValue,
    /// Ordinary uses require the type's free regions even for empty storage.
    Use,
    /// Custom destruction retains all type arguments, including zero-length arrays.
    DropInputs,
    ScopedDropInputs,
    ProjectionInputs,
}
impl ComponentKind {
    fn expands_result(self, result: Kind) -> bool {
        matches!(self, Self::LiveValue | Self::Use | Self::ScopedDropInputs)
            || self == Self::DropInputs && matches!(result, Kind::Opaque(..))
    }
}
/// All components a type bound can constrain, including nested referents and
/// zero-length element types. Unlike owned-drop queries, Copy removes nothing.
#[derive(Default)]
pub(crate) struct TypeComponents {
    components: Components,
    budget: Budget<'static>,
}
impl TypeComponents {
    /// Collect independent parts of several already-normalized clause subjects.
    /// Shared tails are visited once for this common target, without constructing
    /// a synthetic type or caching a flattened component vector for every prefix.
    pub(crate) fn clause_roots(
        &mut self,
        types: &Store,
        roots: &[TypeId],
    ) -> Result<(Vec<RegionId>, Vec<ParameterId>), &'static str> {
        self.budget.work(roots.len())?;
        for &root in roots {
            if types.contains_projections(root) != Some(false) {
                return Err("concrete caller premise retains an associated projection");
            }
        }
        let (regions, parameters, projections) = self.components.collect_roots(
            types,
            roots,
            1,
            ComponentKind::TypeBound,
            &mut self.budget,
        )?;
        if !projections.is_empty() {
            return Err("concrete caller premise retains an associated projection");
        }
        Ok((regions, parameters))
    }

    /// Every input remaining live is sufficient for an opaque result's cleanup.
    /// This gives no reverse bound on inputs from a bound on the result.
    pub(crate) fn live_value(
        &mut self,
        types: &Store,
        ty: TypeId,
    ) -> Result<Parts<'_>, &'static str> {
        self.components
            .get(types, ty, 0, ComponentKind::LiveValue, &mut self.budget)?
            .scalar_only()
    }
    pub(crate) const fn steps(&self) -> usize {
        self.budget.0
    }
    pub(crate) fn captures(
        &mut self,
        types: &Store,
        projection: Projection,
    ) -> Result<bool, &'static str> {
        self.components
            .captures(types, projection.ty, projection.depth, &mut self.budget)
    }

    pub(crate) fn projection_inputs(
        &mut self,
        types: &Store,
        projection: Projection,
    ) -> Result<BoundParts<'_>, &'static str> {
        self.components.get(
            types,
            projection.ty,
            projection.depth,
            ComponentKind::ProjectionInputs,
            &mut self.budget,
        )
    }

    pub(crate) fn get(&mut self, types: &Store, ty: TypeId) -> Result<Parts<'_>, &'static str> {
        self.components
            .get(types, ty, 0, ComponentKind::TypeBound, &mut self.budget)?
            .scalar_only()
    }
    pub(crate) fn drop_inputs(
        &mut self,
        types: &Store,
        ty: TypeId,
        scoped: bool,
    ) -> Result<Parts<'_>, &'static str> {
        let kind = if scoped {
            ComponentKind::ScopedDropInputs
        } else {
            ComponentKind::DropInputs
        };
        self.components
            .get(types, ty, 0, kind, &mut self.budget)?
            .scalar_only()
    }
}
/// Cached runtime components, including nested referents and opaque type parameters.
/// Zero-length arrays contain no runtime reference values. Type well-formedness
/// still checks their element types independently through `Queries`.
#[derive(Default)]
pub struct LiveRegions {
    components: Components,
    budget: Budget<'static>,
}
impl LiveRegions {
    /// Queries belong to one immutable canonical type store.
    ///
    /// # Errors
    /// Rejects malformed types, binder overflow and bounded traversal exhaustion.
    pub fn get(&mut self, types: &Store, ty: TypeId) -> Result<&[RegionId], &'static str> {
        if types.contains_parameters(ty) == Some(true)
            || types.contains_projections(ty) == Some(true)
        {
            return Err("generic live-region checking requires instantiated value facts");
        }
        self.symbolic(types, ty).map(|parts| parts.regions)
    }
    /// Retain opaque type-parameter components alongside named lifetimes. The
    /// caller must resolve both kinds in the current body's rigid environment.
    /// This structural cache depends only on the immutable canonical type store.
    /// # Errors
    /// Rejects malformed types, binder overflow and bounded traversal exhaustion.
    pub fn symbolic(&mut self, types: &Store, ty: TypeId) -> Result<Parts<'_>, &'static str> {
        self.components
            .get(types, ty, 0, ComponentKind::LiveValue, &mut self.budget)?
            .scalar_only()
    }
    /// A later use can constrain a closure's inferred signature or an empty
    /// array's element type even when no reference is stored in the value.
    pub(crate) fn use_requirements(
        &mut self,
        types: &Store,
        ty: TypeId,
    ) -> Result<Parts<'_>, &'static str> {
        self.components
            .get(types, ty, 0, ComponentKind::Use, &mut self.budget)?
            .scalar_only()
    }
    #[must_use]
    pub const fn steps(&self) -> usize {
        self.budget.0
    }
}
impl Components {
    pub(super) fn get(
        &mut self,
        types: &Store,
        root: TypeId,
        depth: u16,
        kind: ComponentKind,
        budget: &mut Budget<'_>,
    ) -> Result<BoundParts<'_>, &'static str> {
        if types.contains_regions(root) == Some(false)
            && types.contains_parameters(root) == Some(false)
            && types.contains_projections(root) == Some(false)
        {
            return Ok(BoundParts {
                scalars: Parts {
                    regions: &[],
                    parameters: &[],
                },
                projections: &[],
            });
        }
        let key = (root, depth, kind);
        if !self.cache.contains_key(&key) {
            let (values, parameters, projections) =
                self.collect(types, root, depth, kind, budget)?;
            if !projections.is_empty() {
                budget.map(&mut self.projections, 1)?;
                self.projections.insert(key, projections);
            }
            budget.map(&mut self.cache, 1)?;
            self.cache.insert(key, values);
            if !parameters.is_empty() {
                budget.map(&mut self.parameters, 1)?;
                self.parameters.insert(key, parameters);
            }
        }
        let regions = self
            .cache
            .get(&key)
            .map(Vec::as_slice)
            .ok_or("missing outlives component cache")?;
        Ok(BoundParts {
            scalars: Parts {
                regions,
                parameters: self.parameters.get(&key).map_or(&[], Vec::as_slice),
            },
            projections: self.projections.get(&key).map_or(&[], Vec::as_slice),
        })
    }
    fn collect(
        &mut self,
        types: &Store,
        root: TypeId,
        depth: u16,
        kind: ComponentKind,
        budget: &mut Budget<'_>,
    ) -> Result<ComponentLists, &'static str> {
        self.collect_roots(types, &[root], depth, kind, budget)
    }
    pub(super) fn collect_roots(
        &mut self,
        types: &Store,
        roots: &[TypeId],
        depth: u16,
        kind: ComponentKind,
        budget: &mut Budget<'_>,
    ) -> Result<ComponentLists, &'static str> {
        self.walk.work.clear();
        budget.clear_set(&mut self.walk.seen)?;
        budget.clear_set(&mut self.walk.regions)?;
        budget.clear_set(&mut self.walk.parameter_seen)?;
        self.walk.extend(types, roots, depth, kind, budget)
    }
    pub(super) fn captures(
        &mut self,
        types: &Store,
        ty: TypeId,
        depth: u16,
        budget: &mut Budget<'_>,
    ) -> Result<bool, &'static str> {
        if depth == 0 {
            return Ok(false);
        }
        let query = self
            .captures
            .entry(depth)
            .or_insert_with(|| crate::types::bound_uses::captures::Captures::new(depth));
        let before = query.steps;
        let result = query.collect(types, ty)?;
        let work = query.steps.saturating_sub(before);
        budget.pending(work)?;
        budget.0 += work;
        Ok(result)
    }
}
impl Walk {
    pub(super) fn extend(
        &mut self,
        types: &Store,
        roots: &[TypeId],
        depth: u16,
        kind: ComponentKind,
        budget: &mut Budget<'_>,
    ) -> Result<ComponentLists, &'static str> {
        let expanded = self.prepare_roots(roots, depth, kind, budget)?;
        let mut values = Vec::new();
        let mut parameters = Vec::new();
        let mut projections = Vec::new();
        while let Some((ty, depth)) = self.work.pop() {
            budget.charge()?;
            if !budget.insert(&mut self.seen, (ty, depth))? {
                continue;
            }
            match types.kind(ty).ok_or("invalid outlives component type")? {
                Kind::Parameter(id) => {
                    if budget.insert(&mut self.parameter_seen, id)? {
                        budget.push(&mut parameters, id)?;
                    }
                }
                Kind::Reference {
                    region, referent, ..
                } => {
                    self.record_region(region, depth, &mut values, budget)?;
                    // Only minimal outlives queries rely on separately proved
                    // reference well-formedness. Projection inputs retain the
                    // referent even when this region is bound by a callable.
                    if kind != ComponentKind::Outlives {
                        budget.push(&mut self.work, (referent, depth))?;
                    }
                }
                Kind::Dynamic {
                    region, arguments, ..
                } => {
                    self.record_region(region, depth, &mut values, budget)?;
                    let nested = depth
                        .checked_add(1)
                        .ok_or("object component binder depth overflow")?;
                    self.arguments(
                        types
                            .arguments(arguments)
                            .ok_or("missing object lifetime inputs")?,
                        nested,
                        &mut values,
                        budget,
                    )?;
                }
                Kind::Closure {
                    environment,
                    signature,
                    ..
                } => {
                    budget.push(&mut self.work, (environment, depth))?;
                    // The function binder shields late-bound inputs.
                    if kind == ComponentKind::Use {
                        budget.push(&mut self.work, (signature, depth))?;
                    }
                }
                Kind::Array { length: 0, .. } if kind == ComponentKind::LiveValue => {}
                Kind::Future {
                    identity,
                    arguments,
                } => self.fields(
                    types,
                    types.future_application(identity, arguments)?.captures,
                    depth,
                    budget,
                )?,
                result_kind @ (Kind::Opaque(..) | Kind::Projection(_)) => {
                    let result = Projection { ty, depth };
                    let expand = kind.expands_result(result_kind);
                    if expand || expanded == Some(ty) {
                        self.result_inputs(types, result_kind, depth, expand, &mut values, budget)?;
                    } else {
                        budget.push(&mut projections, result)?;
                    }
                }
                Kind::Adt(_, args)
                | Kind::FunctionItem {
                    arguments: args, ..
                } => {
                    self.arguments(
                        types.arguments(args).ok_or("missing outlives arguments")?,
                        depth,
                        &mut values,
                        budget,
                    )?;
                }
                _ => children(types, ty, depth, &mut self.work, budget)?,
            }
        }
        Ok((values, parameters, projections))
    }
    fn result_inputs(
        &mut self,
        types: &Store,
        kind: Kind,
        depth: u16,
        use_bounds: bool,
        values: &mut Vec<RegionId>,
        budget: &mut Budget<'_>,
    ) -> Result<(), &'static str> {
        match kind {
            Kind::Opaque(id, args) => {
                if use_bounds {
                    let mut cost = 0;
                    let bound = types.opaque_live_bound(id, args, depth, &mut cost)?;
                    budget.work(cost)?;
                    if let Some(bound) = bound {
                        return self.record_region(bound, 0, values, budget);
                    }
                }
                let arguments = types.arguments(args).ok_or("missing live-value captures")?;
                self.arguments(arguments, depth, values, budget)
            }
            Kind::Projection(application) => {
                if use_bounds {
                    for bound in types.projection_outlives(application, depth)? {
                        budget.work(1)?;
                        if bound? == Some(RegionId::STATIC) {
                            return Ok(());
                        }
                    }
                }
                // Keeping every input live is sufficient to keep its result
                // live. The reverse relationship requires separate evidence.
                self.arguments(types.projection_inputs(application)?, depth, values, budget)
            }
            _ => Err("lifetime result inputs require an associated or opaque type"),
        }
    }
    fn fields(
        &mut self,
        types: &Store,
        fields: crate::types::ListId,
        depth: u16,
        budget: &mut Budget<'_>,
    ) -> Result<(), &'static str> {
        let fields = types
            .list(fields)
            .ok_or("missing future liveness captures")?;
        budget.pending(self.work.len().saturating_add(fields.len()))?;
        budget.vector(&mut self.work, fields.len())?;
        self.work
            .extend(fields.iter().rev().map(|&field| (field, depth)));
        Ok(())
    }
    fn prepare_roots(
        &mut self,
        roots: &[TypeId],
        depth: u16,
        kind: ComponentKind,
        budget: &mut Budget<'_>,
    ) -> Result<Option<TypeId>, &'static str> {
        budget.pending(roots.len())?;
        let expanded = if kind == ComponentKind::ProjectionInputs {
            let [root] = roots else {
                return Err("projection input components require one root");
            };
            Some(*root)
        } else {
            None
        };
        self.work.clear();
        budget.vector(&mut self.work, roots.len())?;
        self.work.extend(roots.iter().map(|&root| (root, depth)));
        Ok(expanded)
    }
    fn record_region(
        &mut self,
        region: RegionId,
        depth: u16,
        values: &mut Vec<RegionId>,
        budget: &mut Budget<'_>,
    ) -> Result<(), &'static str> {
        if let Some(region) = free(region, depth)?
            && region != RegionId::STATIC
            && budget.insert(&mut self.regions, region)?
        {
            budget.push(values, region)?;
        }
        Ok(())
    }
    fn arguments(
        &mut self,
        arguments: impl Iterator<Item = Argument>,
        depth: u16,
        values: &mut Vec<RegionId>,
        budget: &mut Budget<'_>,
    ) -> Result<(), &'static str> {
        for argument in arguments {
            budget.charge()?;
            match argument {
                Argument::Lifetime(region) => self.record_region(region, depth, values, budget)?,
                Argument::Type(ty) => {
                    budget.pending(self.work.len().saturating_add(1))?;
                    budget.push(&mut self.work, (ty, depth))?;
                }
                Argument::Const(_) => {}
            }
        }
        Ok(())
    }
}
