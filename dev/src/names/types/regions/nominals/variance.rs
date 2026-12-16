use super::super::super::declarations::generics::{
    Argument, ConstraintParameter as Parameter, ParameterConstraints,
};
use super::{
    CONTRAVARIANT, COVARIANT, Checker, DefId, Equation, HashSet, INVARIANT, Predicate, Region,
    Result, Shape, Site, TypeId, TypedCrate, Types, Walk, compose, object_variance_inputs,
    referent,
};

impl Checker<'_> {
    pub(super) fn validate_nominal_parameter_use(&self, equation: &Equation) -> Result<()> {
        let crate_data = &self.typed;
        let nominal = &crate_data.contracts.nominals[&equation.owner];
        let aggregate = &crate_data.aggregates.nominals[equation.aggregate as usize];
        let types = &crate_data.types;
        let Shape::Aggregate(_, _, _, args) = types.get(aggregate.ty) else {
            unreachable!()
        };
        let mut missing = HashSet::default();
        for (&argument, &variance) in types
            .arguments
            .get(args)
            .iter()
            .zip(&nominal.argument_variance)
        {
            if let Argument::Type(ty) = argument
                && variance == 0
            {
                let Shape::Parameter(def, _) = types.get(ty.resolved_type()?) else {
                    return Err(super::Missing("nominal type parameter").into());
                };
                missing.insert(Parameter::Generic(def));
            }
        }
        for (index, &variance) in nominal.variance.iter().enumerate() {
            if variance == 0 {
                missing.insert(Parameter::Lifetime(u32::try_from(index)?));
            }
        }
        if missing.is_empty() {
            return Ok(());
        }
        // An associated result can determine a bivariant parameter from
        // parameters used by the fields. This does not change its variance.
        cover_projection_outputs(crate_data, &nominal.declared, &mut missing)?;
        if missing.is_empty() {
            return Ok(());
        }
        let category = if missing
            .iter()
            .any(|param| matches!(param, Parameter::Lifetime(_)))
        {
            "nominal lifetime parameter is unused or only used recursively"
        } else {
            "nominal type parameter is unused or only used recursively"
        };
        Err(self.error(aggregate.source, category))
    }
}

fn cover_projection_outputs(
    typed: &TypedCrate,
    predicates: &[(Site, Predicate)],
    missing: &mut HashSet<Parameter>,
) -> Result<()> {
    let lifetimes = missing
        .iter()
        .any(|param| matches!(param, Parameter::Lifetime(_)));
    let mut left_walk = Walk::default();
    let mut right_walk = Walk::constraining();
    let mut equations = ParameterConstraints::default();
    for (index, &(_, predicate)) in predicates.iter().enumerate() {
        let (predicate, depth) = match predicate {
            Predicate::ForAll(id) => (typed.quantified(id).predicate, 1),
            predicate => (predicate, 0),
        };
        let Predicate::ProjectionEq(left, right) = predicate else {
            continue;
        };
        let region_parameters = |walk: &mut Walk, ty| {
            if lifetimes {
                Parameter::lifetimes(typed, walk, ty, depth)
            } else {
                Vec::new()
            }
        };
        let outputs: Vec<_> = typed
            .types
            .constraining_inputs(right)
            .into_iter()
            .map(Parameter::Generic)
            .chain(region_parameters(&mut right_walk, right))
            .filter(|parameter| missing.contains(parameter))
            .collect();
        if outputs.is_empty() {
            continue;
        }
        let inputs = typed
            .types
            .generic_inputs(left)
            .into_iter()
            .map(Parameter::Generic)
            .chain(region_parameters(&mut left_walk, left));
        equations.add(u32::try_from(index)?, inputs, outputs, missing);
    }
    equations.resolve(missing, |_| {});
    Ok(())
}

#[derive(Default)]
pub(super) struct GenericVariance {
    stack: Vec<(TypeId, u32, u8)>,
    seen: HashSet<(TypeId, u32, u8)>,
    lifetimes: Vec<u8>,
    arguments: Vec<u8>,
}

impl GenericVariance {
    pub(super) fn dependencies(
        &mut self,
        types: &Types,
        fields: impl Iterator<Item = TypeId>,
        dependencies: &mut HashSet<DefId>,
        work: &mut usize,
    ) -> Option<()> {
        self.start(fields);
        while let Some((ty, depth, variance)) = self.stack.pop() {
            *work = work.checked_sub(1)?;
            if !self.seen.insert((ty, depth, variance)) {
                continue;
            }
            if let Shape::Aggregate(def, _, _, fields) = types.get(ty) {
                dependencies.insert(def);
                self.stack.extend(
                    types
                        .arguments
                        .get(fields)
                        .iter()
                        .filter_map(|arg| match arg {
                            Argument::Type(ty) => Some((ty.concrete().unwrap(), depth, variance)),
                            Argument::Const(_) => None,
                        }),
                );
            } else {
                self.children(types, ty, depth, variance);
            }
        }
        Some(())
    }

    pub(super) fn update(
        &mut self,
        crate_data: &mut TypedCrate,
        equation: &Equation,
        work: &mut usize,
    ) -> Option<bool> {
        let types = &crate_data.types;
        let owner = equation.owner;
        let nominal = &crate_data.contracts.nominals[&owner];
        self.lifetimes.clear();
        self.lifetimes.resize(nominal.variance.len(), 0);
        self.arguments.clear();
        self.arguments.resize(nominal.argument_variance.len(), 0);
        let aggregates = &crate_data.aggregates;
        let fields = aggregates
            .variants(equation.aggregate)
            .iter()
            .flat_map(|variant| aggregates.fields(variant))
            .map(|field| field.ty);
        self.start(fields);
        while let Some((ty, depth, variance)) = self.stack.pop() {
            *work = work.checked_sub(1)?;
            if variance == 0 || !self.seen.insert((ty, depth, variance)) {
                continue;
            }
            match types.get(ty) {
                Shape::Parameter(parameter, _) => {
                    let (declaration, index) = types.parameter_origins[&parameter];
                    if declaration == owner {
                        self.arguments[index as usize] |= variance;
                    }
                }
                Shape::Reference(_, region, _) => {
                    Self::region(&mut self.lifetimes, region, depth, variance);
                }
                Shape::Object(region, bounds) => {
                    let lifetimes = &mut self.lifetimes;
                    Self::region(lifetimes, region, depth, variance);
                    object_variance_inputs(
                        types,
                        bounds,
                        depth,
                        &mut self.stack,
                        |region, nesting| {
                            Self::region(lifetimes, region, nesting, INVARIANT);
                        },
                    );
                    continue;
                }
                Shape::Projection(_, _, lifetimes, arguments) => {
                    let (family_regions, _) = types.arguments.family_arguments(arguments);
                    for &region in types
                        .region_lists
                        .get(lifetimes)
                        .iter()
                        .chain(types.region_lists.get(family_regions))
                    {
                        Self::region(&mut self.lifetimes, region, depth, INVARIANT);
                    }
                }
                Shape::Aggregate(def, _, lifetimes, arguments) => {
                    if let Some(facts) = crate_data.contracts.nominals.get(&def) {
                        for (&region, &inner) in types
                            .region_lists
                            .get(lifetimes)
                            .iter()
                            .zip(&facts.variance)
                        {
                            Self::region(
                                &mut self.lifetimes,
                                region,
                                depth,
                                compose(variance, inner),
                            );
                        }
                        for (arg, &inner) in types
                            .arguments
                            .get(arguments)
                            .iter()
                            .zip(&facts.argument_variance)
                        {
                            if let Argument::Type(ty) = arg {
                                self.stack.push((
                                    ty.concrete().unwrap(),
                                    depth,
                                    compose(variance, inner),
                                ));
                            }
                        }
                    }
                }
                _ => {}
            }
            self.children(types, ty, depth, variance);
        }
        let nominal = crate_data.contracts.nominals.get_mut(&owner).unwrap();
        let mut changed = false;
        for (output, computed) in nominal
            .variance
            .iter_mut()
            .chain(&mut nominal.argument_variance)
            .zip(self.lifetimes.iter().chain(&self.arguments))
        {
            changed |= *output != *computed;
            *output = *computed;
        }
        Some(changed)
    }

    fn region(lifetimes: &mut [u8], region: Region, depth: u32, variance: u8) {
        if let Region::Bound {
            depth: binder,
            index,
        } = region
            && binder == depth
        {
            lifetimes[index as usize] |= variance;
        }
    }

    fn start(&mut self, fields: impl Iterator<Item = TypeId>) {
        self.seen.clear();
        self.stack.clear();
        self.stack.extend(fields.map(|ty| (ty, 0, COVARIANT)));
    }

    fn children(&mut self, types: &Types, ty: TypeId, depth: u32, variance: u8) {
        match types.get(ty) {
            Shape::Reference(mutable, _, child) | Shape::Pointer(mutable, child) => {
                self.stack.push((child, depth, referent(variance, mutable)));
            }
            Shape::Slice(child)
            | Shape::Array(child, _)
            | Shape::DependentArray(child, _)
            | Shape::Pattern(child, _) => {
                self.stack.push((child, depth, variance));
            }
            Shape::Tuple(list) => self.stack.extend(
                types
                    .lists
                    .get(list)
                    .iter()
                    .map(|&ty| (ty, depth, variance)),
            ),
            Shape::Function {
                parameters, result, ..
            } => {
                self.stack.push((result, depth + 1, variance));
                self.stack.extend(
                    types
                        .lists
                        .get(parameters)
                        .iter()
                        .map(|&ty| (ty, depth + 1, compose(variance, CONTRAVARIANT))),
                );
            }
            Shape::Object(_, bounds) => {
                object_variance_inputs(types, bounds, depth, &mut self.stack, |_, _| {});
            }
            Shape::Projection(_, subject, _, arguments) => {
                self.stack.push((subject, depth, INVARIANT));
                let (_, family_args) = types.arguments.family_arguments(arguments);
                self.stack.extend(
                    types
                        .arguments
                        .get(arguments)
                        .iter()
                        .chain(types.arguments.get(family_args))
                        .filter_map(|arg| match *arg {
                            Argument::Type(ty) => Some((ty.concrete().unwrap(), depth, INVARIANT)),
                            Argument::Const(_) => None,
                        }),
                );
            }
            _ => {}
        }
    }
}
