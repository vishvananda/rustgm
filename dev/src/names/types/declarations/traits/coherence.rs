use super::super::generics::{ConstraintParameter as Parameter, ParameterConstraints};
use super::selection::Head;
use super::{
    Application, Argument, Checker, CoherenceCandidates, ConstArgument, DefId, HashSet,
    HeaderChecks, Implementation, List, Missing, OVERLAP, Predicate, Region, Result, Shape, Site,
    TypeId, TypedCrate, regions, selection,
};

impl Checker<'_> {
    /// Rebuild an imported impl's plan for parameters that only its
    /// premises determine. `application` is the implemented trait, or none
    /// for an inherent impl of `target`. Only an associated equality or a
    /// callable bound can determine a parameter, so other impls need no plan.
    pub(in crate::names::types) fn restore_impl_parameter_plan(
        &mut self,
        owner: DefId,
        source: Site,
        (target, application): (TypeId, Option<Application>),
        predicates: &[(Site, Predicate)],
    ) -> Result<()> {
        if !self.generics.range(owner).is_empty()
            && predicates.iter().any(|&(_, predicate)| {
                let predicate = match predicate {
                    Predicate::ForAll(id) => self.typed.quantified(id).predicate,
                    predicate => predicate,
                };
                match predicate {
                    Predicate::ProjectionEq(..) => true,
                    Predicate::Trait(application) => {
                        self.graph.call_trait(application.definition).is_some()
                    }
                    _ => false,
                }
            })
        {
            self.check_impl_parameter_coverage(owner, source, target, application, predicates)?;
        }
        Ok(())
    }

    pub(in crate::names::types::declarations) fn check_trait_parameter_coverage(
        &mut self,
        owner: DefId,
        source: Site,
        goal: Application,
        predicates: &[(Site, Predicate)],
    ) -> Result<()> {
        self.check_impl_parameter_coverage(owner, source, goal.subject, Some(goal), predicates)
    }

    pub(in crate::names::types::declarations) fn check_impl_parameter_coverage(
        &mut self,
        owner: DefId,
        source: Site,
        target: TypeId,
        application: Option<Application>,
        predicates: &[(Site, Predicate)],
    ) -> Result<()> {
        let range = self.generics.range(owner);
        if range.is_empty() {
            return Ok(());
        }
        let types = &self.typed.types;
        let mut known = types.constraining_inputs(target);
        for &argument in application
            .into_iter()
            .flat_map(|goal| types.arguments.get(goal.arguments))
        {
            match argument {
                Argument::Type(ty) => {
                    known.extend(types.constraining_inputs(ty.resolved_type()?));
                }
                Argument::Const(ConstArgument::Parameter(def)) => {
                    known.insert(def);
                }
                Argument::Const(_) => {}
            }
        }
        let mut missing: HashSet<_> = self.generics.parameters[range]
            .iter()
            .map(|parameter| parameter.def)
            .filter(|def| !known.contains(def))
            .map(Parameter::Generic)
            .collect();
        if missing.is_empty() {
            return Ok(());
        }
        let plan = self.associated_parameter_plan(target, application, predicates, &mut missing)?;
        if missing.iter().any(|p| matches!(p, Parameter::Generic(_))) {
            let message = if application.is_none_or(|goal| self.is_auto_trait(goal.definition)) {
                "impl type and const parameters must constrain its target"
            } else {
                "impl type and const parameters must constrain Self or the trait application"
            };
            return Err(self.error(source, message));
        }
        self.typed
            .traits
            .inferred_impl_parameters
            .get_or_insert_with(Box::default)
            .insert(owner, plan.into_boxed_slice());
        Ok(())
    }

    fn associated_parameter_plan(
        &mut self,
        target: TypeId,
        implemented: Option<Application>,
        predicates: &[(Site, Predicate)],
        missing: &mut HashSet<Parameter>,
    ) -> Result<Vec<u32>> {
        let mut equations = ParameterConstraints::default();
        let mut binders = regions::substitute::Substituter::default();
        let mut lifetime_inputs = None;
        let mut lifetime_walk = regions::types::Walk::default();
        let mut output_walk = regions::types::Walk::constraining();
        for (index, &(site, predicate)) in predicates.iter().enumerate() {
            if self.has_erased_binder(site) {
                continue;
            }
            let quantified = match predicate {
                Predicate::ForAll(id) => Some(self.typed.quantified(id)),
                _ => None,
            };
            let predicate = quantified.map_or(predicate, |clause| clause.predicate);
            let (subject, parameters, right, result_depth) = match predicate {
                Predicate::ProjectionEq(left, right) => {
                    let (_, parent) = self.projection_goal(left);
                    if let Some(implemented) =
                        implemented.filter(|goal| parent.definition == goal.definition)
                    {
                        let same = if let Some(mut clause) = quantified {
                            // Compare in the impl scope. An unused binder
                            // alone cannot make this impl determine itself.
                            clause.predicate = Predicate::Trait(parent);
                            let types = &mut self.typed.types;
                            let checkpoint = types.checkpoint();
                            let same = clause.independent(types, &mut binders)
                                == Some(Predicate::Trait(implemented));
                            types.rewind(checkpoint);
                            same
                        } else {
                            parent == implemented
                        };
                        if same {
                            continue;
                        }
                    }
                    (left, &[][..], right, 0)
                }
                Predicate::Trait(goal) if self.graph.call_trait(goal.definition).is_some() => {
                    let types = &self.typed.types;
                    let [Argument::Type(signature)] = types.arguments.get(goal.arguments) else {
                        unreachable!();
                    };
                    let (parameters, result) = match types.get(signature.resolved_type()?) {
                        Shape::Function {
                            parameters, result, ..
                        } => (parameters, result),
                        Shape::Tuple(_) => continue,
                        _ => unreachable!(),
                    };
                    (goal.subject, types.lists.get(parameters), result, 1)
                }
                _ => continue,
            };
            let types = &self.typed.types;
            let depth = u32::from(quantified.is_some());
            let mut outputs: Vec<_> = types
                .constraining_inputs(right)
                .into_iter()
                .filter(|&def| missing.contains(&Parameter::Generic(def)))
                .collect();
            outputs.sort_unstable_by_key(|def| def.index());
            let outputs: Vec<_> = outputs
                .into_iter()
                .map(Parameter::Generic)
                .chain(Parameter::lifetimes(
                    &self.typed,
                    &mut output_walk,
                    right,
                    depth + result_depth,
                ))
                .collect();
            if outputs.is_empty() {
                continue;
            }
            // A lifetime in a projection key must come from the impl header
            // or from an earlier equality. Keep lifetime-only outputs in the
            // worklist so they can unlock dependent type and const results.
            let mut inputs_used = Vec::new();
            for (ty, binder) in std::iter::once((subject, depth))
                .chain(parameters.iter().map(|&ty| (ty, depth + 1)))
            {
                inputs_used.extend(types.generic_inputs(ty).into_iter().map(Parameter::Generic));
                for lifetime in Parameter::lifetimes(&self.typed, &mut lifetime_walk, ty, binder) {
                    let known = lifetime_inputs.get_or_insert_with(|| {
                        impl_lifetime_inputs(&self.typed, &mut output_walk, target, implemented)
                    });
                    if let Parameter::Lifetime(id) = lifetime
                        && !known.contains(&id)
                    {
                        missing.insert(lifetime);
                        inputs_used.push(lifetime);
                    }
                }
            }
            equations.add(u32::try_from(index)?, inputs_used, outputs, missing);
        }
        let mut plan = Vec::new();
        equations.resolve(missing, |index| plan.push(index));
        Ok(plan)
    }
}

fn impl_lifetime_inputs(
    crate_data: &TypedCrate,
    walk: &mut regions::types::Walk,
    target: TypeId,
    application: Option<Application>,
) -> HashSet<u32> {
    let mut regions = HashSet::default();
    let mut add = |region| {
        if let Region::Bound { depth: 0, index } = region {
            regions.insert(index);
        }
    };
    let types = &crate_data.types;
    for ty in std::iter::once(target).chain(application.into_iter().flat_map(|goal| {
        types
            .arguments
            .get(goal.arguments)
            .iter()
            .filter_map(|argument| match *argument {
                Argument::Type(ty) => ty.concrete(),
                Argument::Const(_) => None,
            })
    })) {
        for &region in &walk.summary(crate_data, ty).free {
            add(region);
        }
    }
    if let Some(goal) = application {
        types
            .region_lists
            .get(goal.lifetimes)
            .iter()
            .copied()
            .for_each(add);
    }
    regions
}

impl HeaderChecks {
    pub(super) fn check_comparison_overlap(
        &mut self,
        checker: &mut Checker<'_>,
        implementation: Implementation,
        source: Site,
        candidates: &mut CoherenceCandidates,
    ) -> Result<()> {
        use super::comparison::{ComparisonForward, comparison_application, forwarded_comparison};
        let goal = implementation.application;
        let Some((kind, mut rhs)) = comparison_application(checker, goal) else {
            return Ok(());
        };
        let mut subject = goal.subject;
        loop {
            if let Some(nominal) = checker.derived_equality(kind, subject, Some(subject)) {
                let head = checker.typed.aggregates.nominals[nominal as usize].ty;
                let actual = super::equality::comparison_goal(
                    &mut checker.typed.types,
                    goal.definition,
                    kind,
                    subject,
                );
                let actual = Application {
                    arguments: rhs.map_or(List::EMPTY, |rhs| {
                        checker.typed.types.arguments.intern(&[rhs.into()])
                    }),
                    ..actual
                };
                let derived = super::equality::comparison_goal(
                    &mut checker.typed.types,
                    goal.definition,
                    kind,
                    head,
                );
                if self.overlaps_derived_comparison(
                    checker,
                    source,
                    Implementation {
                        application: actual,
                        ..implementation
                    },
                    derived,
                )? {
                    return Err(checker.error(source, OVERLAP));
                }
            }
            let types = &checker.typed.types;
            let Some((ComparisonForward::Reference, left, right)) = forwarded_comparison(
                kind,
                types.get(subject),
                rhs.map(|ty| types.get(ty)),
                |ty| Some(types.get(ty)),
            ) else {
                return Ok(());
            };
            subject = left;
            rhs = right;
            let arguments = rhs.map_or(List::EMPTY, |rhs| {
                checker.typed.types.arguments.intern(&[rhs.into()])
            });
            let application = Application {
                subject,
                arguments,
                ..goal
            };
            let inner = Implementation {
                application,
                ..implementation
            };
            if checker.builtin_comparison_scalar(goal.definition, subject, rhs)
                || self.has_overlapping_candidate(checker, inner, source, candidates)?
            {
                return Err(checker.error(source, "source implementation overlaps the canonical reference comparison implementation"));
            }
        }
    }

    pub(super) fn check_iterator_overlap(
        &mut self,
        checker: &mut Checker<'_>,
        implementation: Implementation,
        source: Site,
        candidates: &mut CoherenceCandidates,
    ) -> Result<()> {
        let mut application = implementation.application;
        let Some(conversion) = checker.graph.iteration_trait(application.definition) else {
            return Ok(());
        };
        application.definition = checker
            .graph
            .iteration
            .as_ref()
            .ok_or(Missing("iteration protocol"))?
            .0
            .iterator
            .definition;
        let mut test = conversion;
        loop {
            if test
                && self.has_overlapping_candidate(
                    checker,
                    Implementation {
                        application,
                        ..implementation
                    },
                    source,
                    candidates,
                )?
            {
                return Err(checker.error(source, OVERLAP));
            }
            let Shape::Reference(true, _, referent) = checker.typed.types.get(application.subject)
            else {
                return Ok(());
            };
            application.subject = referent;
            test = true;
        }
    }

    fn has_overlapping_candidate(
        &mut self,
        checker: &mut Checker<'_>,
        impl_: Implementation,
        source: Site,
        candidates: &mut CoherenceCandidates,
    ) -> Result<bool> {
        let goal = impl_.application;
        let types = &checker.typed.types;
        let exact = selection::ArgumentKey::new(
            selection::exact_arguments(types, goal.arguments).then_some(goal.arguments),
            selection::nominal_arguments(types, goal.subject),
        );
        let head = Head::of(types, goal.subject);
        for head in [head, Head::Parameter] {
            let bucket = (goal.definition, Some(head));
            if let Some(mut groups) =
                candidates.matching(&checker.typed, bucket, false, goal.arguments, exact)
            {
                while let Some(other) = selection::next_candidate(&mut groups) {
                    if self.candidate_overlaps(checker, impl_, source, other)? {
                        return Ok(true);
                    }
                }
            } else {
                let count = checker
                    .typed
                    .traits
                    .candidates_for((goal.definition, head), false)
                    .len();
                for slot in 0..count {
                    let other = checker
                        .typed
                        .traits
                        .candidates_for((goal.definition, head), false)[slot];
                    if self.candidate_overlaps(checker, impl_, source, other)? {
                        return Ok(true);
                    }
                }
            }
        }
        Ok(false)
    }

    fn candidate_overlaps(
        &mut self,
        checker: &mut Checker<'_>,
        impl_: Implementation,
        source: Site,
        other: u32,
    ) -> Result<bool> {
        self.work += 1;
        if self.work > 1_000_000 {
            return Err(checker.error(
                source,
                "trait implementation candidate work budget exhausted",
            ));
        }
        let other = checker.typed.traits.implementations[other as usize];
        Ok(other.owner != impl_.owner && self.overlapping(checker, impl_, other, source)?)
    }
}

impl Checker<'_> {
    pub(super) fn check_library_orphan(&self, source: Site, goal: Application) -> Result<()> {
        if !self
            .typed
            .traits
            .library_methods
            .contains_key(&goal.definition)
        {
            return Ok(());
        }
        let types = &self.typed.types;
        let mut uncovered = false;
        let arguments = types
            .arguments
            .get(goal.arguments)
            .iter()
            .filter_map(|argument| match *argument {
                Argument::Type(ty) => ty.concrete(),
                Argument::Const(_) => None,
            });
        for mut input in std::iter::once(goal.subject).chain(arguments) {
            while let Shape::Reference(_, _, referent) = types.get(input) {
                input = referent;
            }
            let head = match types.get(input) {
                Shape::Aggregate(def, ..) => Some(def),
                Shape::Object(_, bounds) => types.object_principal(bounds),
                Shape::Parameter(..) => {
                    uncovered = true;
                    None
                }
                _ => None,
            };
            if head.is_some_and(|def| self.graph.def(def).site.is_some()) {
                return if uncovered {
                    Err(self.error(
                        source,
                        "uncovered parameter precedes the first local implementation type",
                    ))
                } else {
                    Ok(())
                };
            }
        }
        Err(self.error(source, "library trait implementation requires a local type"))
    }
}
