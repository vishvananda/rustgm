use super::{
    Application, Argument, Checker, ConstArgument, DefId, DeferredProjection, Goal, Region, Result,
    Site, Substitute, Term, Terms, TypeId, regions,
};

pub(in crate::names::types::declarations::traits) fn instantiate(
    checker: &mut Checker<'_>,
    source: Site,
    terms: &mut Terms,
    header: Application,
    owner: Option<DefId>,
    (regions, arguments): (&[Region], &[Argument]),
    scratch: Option<&mut regions::substitute::Substituter>,
) -> Result<Goal> {
    instantiate_with_projections(
        checker,
        source,
        terms,
        header,
        owner,
        (regions, arguments),
        (scratch, None),
    )
}

pub(in crate::names::types::declarations::traits) fn instantiate_with_projections(
    checker: &mut Checker<'_>,
    source: Site,
    terms: &mut Terms,
    header: Application,
    owner: Option<DefId>,
    (regions, arguments): (&[Region], &[Argument]),
    (scratch, mut projections): (
        Option<&mut regions::substitute::Substituter>,
        Option<&mut Vec<DeferredProjection>>,
    ),
) -> Result<Goal> {
    let types = &checker.typed.types;
    if owner.is_none() && regions.is_empty() && projections.is_none() {
        return Ok(Goal::from_application(types, header));
    }
    let lifetimes: Vec<_> = types
        .region_lists
        .get(header.lifetimes)
        .iter()
        .map(|&region| replace_region(region, regions))
        .collect();
    let mut actuals = types.arguments.get(header.arguments).to_vec();
    let mut local = regions::substitute::Substituter::default();
    let mut scratch = (!regions.is_empty()).then(|| {
        let scratch = scratch.unwrap_or(&mut local);
        scratch.reset();
        scratch
    });
    let environment = regions::substitute::Substitution {
        arguments: regions,
        captures: &[],
        remove_binder: false,
    };
    let mut substitute = |checker: &mut Checker<'_>, ty| {
        let ty = match &mut scratch {
            Some(scratch) => scratch.apply(&mut checker.typed.types, ty, 0, &environment),
            None => ty,
        };
        substitute_condition_type(
            checker,
            source,
            terms,
            ty,
            (owner, &[], arguments),
            projections.as_deref_mut(),
        )
    };
    for actual in &mut actuals {
        *actual = match *actual {
            Argument::Type(term) => Argument::Type(substitute(checker, term.resolved_type()?)?),
            Argument::Const(ConstArgument::Parameter(def)) => owner
                .and_then(|owner| checker.generics.argument(owner, arguments, def))
                .unwrap_or(*actual),
            Argument::Const(_) => *actual,
        };
    }
    Ok(Goal {
        definition: header.definition,
        assumption_only: false,
        origin: None,
        subject: substitute(checker, header.subject)?,
        lifetimes: checker.typed.types.region_lists.intern(&lifetimes),
        arguments: actuals,
    })
}

pub(in crate::names::types::declarations::traits) fn replace_region(
    region: Region,
    regions: &[Region],
) -> Region {
    match region {
        Region::Bound { depth: 0, index } => regions.get(index as usize).copied().unwrap_or(region),
        _ => region,
    }
}

pub(in crate::names::types::declarations::traits) fn substitute_type(
    checker: &mut Checker<'_>,
    source: Site,
    terms: &mut Terms,
    ty: TypeId,
    owner: Option<DefId>,
    regions: &[Region],
    arguments: &[Argument],
) -> Result<Term> {
    substitute_condition_type(
        checker,
        source,
        terms,
        ty,
        (owner, regions, arguments),
        None,
    )
}

pub(in crate::names::types::declarations::traits) fn substitute_condition_type(
    checker: &mut Checker<'_>,
    source: Site,
    terms: &mut Terms,
    ty: TypeId,
    (owner, regions, arguments): (Option<DefId>, &[Region], &[Argument]),
    projections: Option<&mut Vec<DeferredProjection>>,
) -> Result<Term> {
    let types = &mut checker.typed.types;
    let ty = if regions.is_empty() {
        ty
    } else {
        let env = super::regions::substitute::Substitution {
            arguments: regions,
            captures: &[],
            remove_binder: false,
        };
        super::regions::substitute::Substituter::default().apply(types, ty, 0, &env)
    };
    if !types.has_parameters(ty) {
        return Ok(ty.into());
    }
    let generics = &checker.generics;
    let mut substitute = Substitute::new(types, terms, checker.graph, source, |def| {
        owner.and_then(|owner| generics.argument(owner, arguments, def))
    });
    if let Some(projections) = projections {
        substitute = substitute.collect_projections(projections);
    }
    substitute.apply_once(ty)
}

pub(in crate::names::types::declarations::traits) fn complete_projection_arguments(
    checker: &mut Checker<'_>,
    source: Site,
    terms: &mut Terms,
    arguments: &mut [Argument],
) -> Result<bool> {
    for argument in arguments {
        match argument {
            Argument::Type(term) => {
                let Some(ty) = terms
                    .finish_known(&mut checker.typed.types, *term)
                    .map_err(|failure| checker.error(source, failure.message()))?
                else {
                    return Ok(false);
                };
                *term = ty.into();
            }
            Argument::Const(value) => {
                *value = terms.const_root(*value);
                if matches!(*value, ConstArgument::Infer(_)) {
                    return Ok(false);
                }
            }
        }
    }
    Ok(true)
}
