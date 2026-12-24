use super::super::super::generics::substitute::Scratch;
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
    instantiate_with_scratch(
        checker,
        source,
        terms,
        header,
        owner,
        (regions, arguments),
        (scratch, None, None),
    )
}

pub(in crate::names::types::declarations::traits) fn instantiate_with_projections(
    checker: &mut Checker<'_>,
    source: Site,
    terms: &mut Terms,
    header: Application,
    owner: Option<DefId>,
    (regions, arguments): (&[Region], &[Argument]),
    (scratch, projections): (
        Option<&mut regions::substitute::Substituter>,
        Option<&mut Vec<DeferredProjection>>,
    ),
) -> Result<Goal> {
    instantiate_with_scratch(
        checker,
        source,
        terms,
        header,
        owner,
        (regions, arguments),
        (scratch, projections, None),
    )
}

pub(in crate::names::types::declarations::traits) fn instantiate_with_scratch(
    checker: &mut Checker<'_>,
    source: Site,
    terms: &mut Terms,
    header: Application,
    owner: Option<DefId>,
    (regions, arguments): (&[Region], &[Argument]),
    (scratch, projections, sub_scratch): (
        Option<&mut regions::substitute::Substituter>,
        Option<&mut Vec<DeferredProjection>>,
        Option<&mut Scratch>,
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
    let mut subject_ty = header.subject;
    if !regions.is_empty() {
        let mut local = regions::substitute::Substituter::default();
        let scratch = scratch.unwrap_or(&mut local);
        scratch.reset();
        let environment = regions::substitute::Substitution {
            arguments: regions,
            captures: &[],
            remove_binder: false,
        };
        for actual in &mut actuals {
            if let Argument::Type(term) = *actual {
                let ty = scratch.apply(
                    &mut checker.typed.types,
                    term.resolved_type()?,
                    0,
                    &environment,
                );
                *actual = Argument::Type(ty.into());
            }
        }
        subject_ty = scratch.apply(&mut checker.typed.types, subject_ty, 0, &environment);
    }
    let range = owner.map(|owner| checker.generics.range(owner));
    let mut needs_substitution = checker.typed.types.has_parameters(subject_ty);
    for actual in &mut actuals {
        match *actual {
            Argument::Type(term) => {
                needs_substitution |= checker.typed.types.has_parameters(term.resolved_type()?);
            }
            Argument::Const(ConstArgument::Parameter(def)) => {
                if let Some(value) = range
                    .clone()
                    .and_then(|range| checker.generics.argument_in_range(range, arguments, def))
                {
                    *actual = value;
                }
            }
            Argument::Const(_) => {}
        }
    }
    let subject = if needs_substitution {
        let mut local_scratch = Scratch::default();
        let sub_scratch = sub_scratch.unwrap_or(&mut local_scratch);
        let generics = &checker.generics;
        let mut substitute = Substitute::new(
            &mut checker.typed.types,
            terms,
            checker.graph,
            source,
            |def| {
                range
                    .clone()
                    .and_then(|range| generics.argument_in_range(range, arguments, def))
            },
        );
        if let Some(projections) = projections {
            substitute = substitute.collect_projections(projections);
        }
        substitute.reuse(sub_scratch, |substitute| {
            for actual in &mut actuals {
                if let Argument::Type(term) = *actual {
                    let ty = term.resolved_type()?;
                    *actual = Argument::Type(substitute.apply(ty)?);
                }
            }
            substitute.apply(subject_ty)
        })?
    } else {
        subject_ty.into()
    };
    Ok(Goal {
        definition: header.definition,
        assumption_only: false,
        origin: None,
        subject,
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
    let range = owner.map(|owner| generics.range(owner));
    let mut substitute = Substitute::new(types, terms, checker.graph, source, |def| {
        range
            .clone()
            .and_then(|range| generics.argument_in_range(range, arguments, def))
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
