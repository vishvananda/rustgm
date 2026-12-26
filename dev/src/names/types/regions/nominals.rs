use crate::fasthash::HashSet;
use std::collections::VecDeque;

use super::super::declarations::generics::Argument;
use super::types::Walk;
use super::{
    BUDGET, Checker, DefId, HashMap, LIMIT, Missing, Predicate, Proof, Region, Result, Shape, Site,
    TypeId, TypedCrate, Types, declarations, store,
};

mod variance;
use variance::GenericVariance;

const COVARIANT: u8 = 1;
const CONTRAVARIANT: u8 = 2;
pub(in crate::names::types) const INVARIANT: u8 = COVARIANT | CONTRAVARIANT;

pub(in crate::names::types) struct Nominal {
    pub(in crate::names::types) declared: Vec<(Site, Predicate)>,
    pub(in crate::names::types) variance: Vec<u8>,
    pub(in crate::names::types) argument_variance: Vec<u8>,
    pub(in crate::names::types) bounds: Vec<(Region, Region)>,
    pub(in crate::names::types) parameter_bounds: Box<[(u32, Region)]>,
}

impl Nominal {
    pub(in crate::names::types) fn new(arity: u32, declared: Vec<(Site, Predicate)>) -> Self {
        Self {
            declared,
            variance: vec![0; arity as usize],
            argument_variance: Vec::new(),
            bounds: Vec::new(),
            parameter_bounds: Box::default(),
        }
    }

    pub(in crate::names::types) fn has_covariant_lifetime(&self) -> bool {
        self.variance.contains(&COVARIANT)
    }

    pub(in crate::names::types) fn covariant_lifetime(&self, index: usize) -> bool {
        self.variance[index] == COVARIANT
    }

    pub(in crate::names::types) fn covariant_argument(&self, index: usize) -> bool {
        self.argument_variance.get(index) == Some(&COVARIANT)
    }
}

struct Equation {
    owner: DefId,
    aggregate: u32,
    terms: Vec<Term>,
}

struct Term {
    parameter: u32,
    variance: u8,
    dependency: Option<(DefId, usize)>,
}

impl Checker<'_> {
    pub(in crate::names::types) fn complete_nominal_regions(&mut self) -> Result<()> {
        if self.typed.contracts.nominals.is_empty() {
            return Ok(());
        }
        let mut equations = Vec::new();
        let mut users = HashMap::<DefId, Vec<usize>>::default();
        let mut work = LIMIT.saturating_mul(16);
        let generics = self.typed.aggregates.nominals.iter().any(|nominal| {
            matches!(self.typed.types.get(nominal.ty), Shape::Aggregate(_, _, _, args)
                if args != store::List::EMPTY)
        });
        let mut generic_variance = GenericVariance::default();
        let phantom = self
            .graph
            .role(crate::names::source_bindings::Role::PhantomData);
        let unsafe_cell = self
            .graph
            .role(crate::names::source_bindings::Role::UnsafeCell);
        for nominal in &self.typed.aggregates.nominals {
            let Shape::Aggregate(def, index, _, args) = self.typed.types.get(nominal.ty) else {
                unreachable!()
            };
            if self
                .graph
                .metadata
                .as_ref()
                .is_some_and(|metadata| metadata.locate(def).is_some())
                || !self.typed.contracts.nominals.contains_key(&def)
            {
                continue;
            }
            if phantom == Some(def) {
                self.typed
                    .contracts
                    .nominals
                    .get_mut(&def)
                    .ok_or(Missing("nominal type contract"))?
                    .argument_variance
                    .push(COVARIANT);
                continue;
            }
            if unsafe_cell == Some(def) {
                // The contained value is writable through a shared reference.
                // Publish invariance before solving the dependent records.
                let count = self.typed.types.arguments.get(args).len();
                self.typed
                    .contracts
                    .nominals
                    .get_mut(&def)
                    .ok_or(Missing("nominal type contract"))?
                    .argument_variance
                    .resize(count, INVARIANT);
                continue;
            }
            let fields = self
                .typed
                .aggregates
                .variants(index)
                .iter()
                .flat_map(|variant| self.typed.aggregates.fields(variant))
                .map(|field| field.ty);
            let mut dependencies = HashSet::default();
            let terms = if generics {
                let argument_count = self.typed.types.arguments.get(args).len();
                self.typed
                    .contracts
                    .nominals
                    .get_mut(&def)
                    .ok_or(Missing("nominal type contract"))?
                    .argument_variance
                    .resize(argument_count, 0);
                generic_variance
                    .dependencies(&self.typed.types, fields, &mut dependencies, &mut work)
                    .ok_or_else(|| self.error(nominal.source, BUDGET))?;
                Vec::new()
            } else {
                variance_terms(&self.typed.types, fields, &mut dependencies, &mut work)
                    .ok_or_else(|| self.error(nominal.source, BUDGET))?
            };
            for dependency in dependencies {
                users.entry(dependency).or_default().push(equations.len());
            }
            equations.push(Equation {
                owner: def,
                aggregate: index,
                terms,
            });
        }
        let mut static_checks = vec![false; equations.len()];
        self.propagate_nominal_regions(
            &equations,
            &users,
            &mut work,
            &mut static_checks,
            generics.then_some(&mut generic_variance),
        )?;
        let mut proof = Proof::default();
        for (equation, check_static) in equations.iter().zip(static_checks) {
            self.validate_nominal_parameter_use(equation)?;
            if check_static {
                self.check_nominal_static_bounds(equation, &mut proof)?;
            }
        }
        Ok(())
    }

    fn propagate_nominal_regions(
        &mut self,
        equations: &[Equation],
        users: &HashMap<DefId, Vec<usize>>,
        work: &mut usize,
        static_checks: &mut [bool],
        mut generic_variance: Option<&mut GenericVariance>,
    ) -> Result<()> {
        let mut queue: VecDeque<_> = (0..equations.len()).collect();
        let mut queued = vec![true; equations.len()];
        while let Some(index) = queue.pop_front() {
            queued[index] = false;
            let equation = &equations[index];
            let owner = equation.owner;
            let site = self.typed.aggregates.nominals[equation.aggregate as usize].source;
            let mut changed = false;
            if let Some(variance) = generic_variance.as_deref_mut() {
                changed = variance
                    .update(&mut self.typed, equation, work)
                    .ok_or_else(|| self.error(site, BUDGET))?;
            }
            for term in &equation.terms {
                *work = work
                    .checked_sub(1)
                    .ok_or_else(|| self.error(site, BUDGET))?;
                let variance = term.dependency.map_or(term.variance, |(def, index)| {
                    compose(
                        term.variance,
                        self.typed.contracts.nominals[&def].variance[index],
                    )
                });
                let nominal = self
                    .typed
                    .contracts
                    .nominals
                    .get_mut(&owner)
                    .ok_or(Missing("nominal type contract"))?;
                let slot = &mut nominal.variance[term.parameter as usize];
                changed |= *slot | variance != *slot;
                *slot |= variance;
            }
            let nominal = &self.typed.contracts.nominals[&owner];
            let mut walk = Walk::default();
            let mut bounds = Vec::new();
            let mut parameter_bounds = Vec::new();
            let mut field_work = 0;
            for variant in self.typed.aggregates.variants(equation.aggregate) {
                for field in self.typed.aggregates.fields(variant) {
                    let summary = walk.summary(&self.typed, field.ty);
                    field_work += 1 + summary.well_formed.len();
                    for &(longer, shorter) in &summary.well_formed {
                        // Field well-formedness can infer relationships between
                        // parameters. Outliving 'static needs a declared bound.
                        if shorter == Region::Static {
                            static_checks[index] |= longer != Region::Static;
                        } else {
                            bounds.push((longer, shorter));
                        }
                    }
                    if let Some(rigid) = &summary.rigid {
                        field_work += rigid.bounds.len();
                        for &(parameter, shorter) in &rigid.bounds {
                            if let Some(&(definition, index)) =
                                self.typed.types.parameter_origins.get(&parameter)
                                && definition == owner
                                && matches!(shorter, Region::Bound { depth: 0, .. })
                            {
                                parameter_bounds.push((index, shorter));
                            }
                        }
                    }
                }
            }
            let mut predicate_work = 0;
            let mut declared_parameter_bounds = Vec::new();
            for &(_, predicate) in &nominal.declared {
                match predicate {
                    Predicate::Region(longer, shorter) => {
                        bounds.push((longer, shorter));
                        predicate_work += 1;
                    }
                    Predicate::Capability(..)
                    | Predicate::Trait(_)
                    | Predicate::ForAll(_)
                    | Predicate::ProjectionEq(..) => {}
                    Predicate::WellFormed(_) => unreachable!(),
                    Predicate::Type(ty, shorter) => {
                        static_checks[index] = true;
                        if !parameter_bounds.is_empty()
                            && let Shape::Parameter(parameter, _) = self.typed.types.get(ty)
                            && let Some(&(definition, index)) =
                                self.typed.types.parameter_origins.get(&parameter)
                            && definition == owner
                        {
                            declared_parameter_bounds.push((index, shorter));
                        }
                        let free = &walk.summary(&self.typed, ty).free;
                        bounds.extend(free.iter().map(|&longer| (longer, shorter)));
                        predicate_work += free.len();
                    }
                }
            }
            *work = work
                .checked_sub(field_work + predicate_work + 1)
                .ok_or_else(|| self.error(site, BUDGET))?;
            if walk.exhausted {
                return Err(self.error(site, BUDGET));
            }
            let nominal = self
                .typed
                .contracts
                .nominals
                .get_mut(&owner)
                .ok_or(Missing("nominal type contract"))?;
            let mut known: HashSet<_> = nominal.bounds.iter().copied().collect();
            for (longer, shorter) in bounds {
                if longer != shorter && longer != Region::Static && known.insert((longer, shorter))
                {
                    nominal.bounds.push((longer, shorter));
                    changed = true;
                }
            }
            if !parameter_bounds.is_empty() {
                let mut known = HashSet::with_capacity_and_hasher(
                    parameter_bounds.len(),
                    crate::fasthash::Build,
                );
                known.extend(declared_parameter_bounds);
                parameter_bounds.retain(|&bound| known.insert(bound));
                if nominal.parameter_bounds.as_ref() != parameter_bounds.as_slice() {
                    nominal.parameter_bounds = parameter_bounds.into_boxed_slice();
                    changed = true;
                }
            }
            if changed {
                for &user in users.get(&owner).into_iter().flatten() {
                    if !std::mem::replace(&mut queued[user], true) {
                        queue.push_back(user);
                    }
                }
            }
        }
        Ok(())
    }

    fn check_nominal_static_bounds(&self, equation: &Equation, proof: &mut Proof) -> Result<()> {
        let nominal = &self.typed.contracts.nominals[&equation.owner];
        let source = self.typed.aggregates.nominals[equation.aggregate as usize].source;
        let mut walk = std::mem::take(&mut proof.walk);
        proof.start(u32::try_from(nominal.variance.len())?, 0, &[]);
        for variant in self.typed.aggregates.variants(equation.aggregate) {
            for field in self.typed.aggregates.fields(variant) {
                for &(longer, shorter) in &walk.summary(&self.typed, field.ty).well_formed {
                    if shorter == Region::Static {
                        proof.relate_regions(longer, shorter, false, false, variant.source);
                    }
                }
            }
        }
        for &(site, predicate) in &nominal.declared {
            if let Predicate::Type(ty, _) = predicate {
                for &(longer, shorter) in &walk.summary(&self.typed, ty).well_formed {
                    if shorter == Region::Static {
                        proof.relate_regions(longer, shorter, false, false, site);
                    }
                }
            }
        }
        if !proof.requirements.is_empty() {
            for &(longer, shorter) in &nominal.bounds {
                proof.relate_regions(longer, shorter, true, false, source);
            }
        }
        proof.overflow |= walk.exhausted;
        proof.walk = walk;
        proof.check(self.graph, source)
    }
}

fn variance_terms(
    types: &Types,
    fields: impl Iterator<Item = TypeId>,
    dependencies: &mut HashSet<DefId>,
    work: &mut usize,
) -> Option<Vec<Term>> {
    let mut pending: Vec<_> = fields.map(|ty| (ty, 0, COVARIANT)).collect();
    let mut seen = HashSet::default();
    let mut result = Vec::new();
    while let Some((ty, depth, variance)) = pending.pop() {
        *work = work.checked_sub(1)?;
        if !types.has_regions(ty) || !seen.insert((ty, depth, variance)) {
            continue;
        }
        let mut add = |region, dependency| {
            if let Region::Bound {
                depth: binder,
                index,
            } = region
                && binder == depth
            {
                result.push(Term {
                    parameter: index,
                    variance,
                    dependency,
                });
            }
        };
        match types.get(ty) {
            Shape::Reference(mutable, region, child) => {
                add(region, None);
                pending.push((child, depth, referent(variance, mutable)));
            }
            Shape::Pointer(mutable, child) => {
                pending.push((child, depth, referent(variance, mutable)));
            }
            Shape::Slice(child)
            | Shape::Array(child, _)
            | Shape::DependentArray(child, _)
            | Shape::Pattern(child, _) => pending.push((child, depth, variance)),
            Shape::Tuple(list) => pending.extend(
                types
                    .lists
                    .get(list)
                    .iter()
                    .map(|&ty| (ty, depth, variance)),
            ),
            Shape::Function {
                parameters, result, ..
            } => {
                pending.push((result, depth + 1, variance));
                pending.extend(
                    types
                        .lists
                        .get(parameters)
                        .iter()
                        .map(|&ty| (ty, depth + 1, compose(variance, CONTRAVARIANT))),
                );
            }
            Shape::Object(region, bounds) => {
                add(region, None);
                object_variance_inputs(types, bounds, depth, &mut pending, |region, nesting| {
                    if let Region::Bound {
                        depth: binder,
                        index,
                    } = region
                        && binder == nesting
                    {
                        result.push(Term {
                            parameter: index,
                            variance: INVARIANT,
                            dependency: None,
                        });
                    }
                });
            }
            Shape::Aggregate(def, _, regions, _) => {
                dependencies.insert(def);
                for (index, &region) in types.region_lists.get(regions).iter().enumerate() {
                    add(region, Some((def, index)));
                }
            }
            Shape::Projection(_, subject, regions, arguments) => {
                let (family_regions, family_args) = types.arguments.family_arguments(arguments);
                for &region in types
                    .region_lists
                    .get(regions)
                    .iter()
                    .chain(types.region_lists.get(family_regions))
                {
                    if let Region::Bound {
                        depth: binder,
                        index,
                    } = region
                        && binder == depth
                    {
                        result.push(Term {
                            parameter: index,
                            variance: INVARIANT,
                            dependency: None,
                        });
                    }
                }
                pending.push((subject, depth, INVARIANT));
                for argument in types
                    .arguments
                    .get(arguments)
                    .iter()
                    .chain(types.arguments.get(family_args))
                {
                    if let declarations::generics::Argument::Type(ty) = argument {
                        pending.push((ty.concrete()?, depth, INVARIANT));
                    }
                }
            }
            _ => {}
        }
    }
    Some(result)
}

fn object_variance_inputs(
    types: &Types,
    bounds: store::List,
    depth: u32,
    pending: &mut Vec<(TypeId, u32, u8)>,
    mut region: impl FnMut(Region, u32),
) {
    // A trait object's lifetime bound follows its surrounding variance.
    // Its trait arguments and associated bindings require identity.
    for &bound in types.object_bound_list(bounds) {
        let Some(inputs) = bound.inputs() else {
            continue;
        };
        let nesting = depth + u32::from(inputs.binders != 0);
        for &input in types.region_lists.get(inputs.lifetimes) {
            region(input, nesting);
        }
        pending.extend(
            types
                .arguments
                .get(inputs.arguments)
                .iter()
                .filter_map(|argument| match *argument {
                    Argument::Type(ty) => Some((ty.canonical_type(), nesting, INVARIANT)),
                    Argument::Const(_) => None,
                }),
        );
        pending.extend(bound.result().map(|result| (result, nesting, INVARIANT)));
    }
}

fn referent(outer: u8, mutable: bool) -> u8 {
    if mutable {
        compose(outer, INVARIANT)
    } else {
        outer
    }
}

pub(super) fn compose(outer: u8, inner: u8) -> u8 {
    // Match rustc's variance transformation (RFC 738): an invariant outer
    // context forces invariance even when the inner parameter starts
    // bivariant (e.g. recursive Self inside a projection or *mut Self),
    // while a bivariant outer context stays bivariant.
    match outer {
        0 => 0,
        COVARIANT => inner,
        CONTRAVARIANT => ((inner & COVARIANT) << 1) | ((inner & CONTRAVARIANT) >> 1),
        _ => INVARIANT,
    }
}
