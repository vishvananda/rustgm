use super::{
    Application, Argument, Checker, Conformance, DefId, Dispatch, HashSet, Implementation, List,
    Missing, NonZeroU32, Region, Result, Shape, Site, Terms, TypeEnvironment, TypeId, Types,
    regions, retain_comparison_types, signature_arguments,
};

type ExplicitFamilyResult = ([Shape<TypeId>; 2], Option<TypeId>);

#[derive(Default)]
pub(super) struct Results {
    pending: Vec<(TypeId, TypeId)>,
    seen: HashSet<(TypeId, TypeId)>,
}

pub(super) fn prepare_explicit_family_result(
    environment: &mut TypeEnvironment<'_, '_, '_>,
    (owner, source): (DefId, Site),
    (expected, actual): (TypeId, TypeId),
    (universals, regions): (u32, &[Region]),
    scratch: &mut super::super::super::generics::substitute::Scratch,
) -> Result<Option<ExplicitFamilyResult>> {
    let checker = &environment.checker;
    let Some((parameters, result)) = explicit_family_output(checker, [expected, actual]) else {
        return Ok(None);
    };
    let original = if let Some(written) = written_projected_override(checker, source) {
        if universals != 0 {
            return Ok(None);
        }
        let Some(projection) = closed_override_result(checker, written, result) else {
            return Ok(None);
        };
        Some(projection)
    } else {
        None
    };
    // Early slots can be flattened for a family whose structural type
    // erases them. The method predicates still use the proof's universals.
    let written = if universals == 0 {
        environment
            .type_substitution()
            .function_shape(expected, scratch)?
    } else if erased_early_result(checker, (owner, result), actual, parameters, regions) {
        let ty = environment
            .type_substitution()
            .reuse(scratch, |substitute| {
                substitute.apply_signature(expected, 0, regions, true)
            })?;
        environment.checker.typed.types.get(ty.resolved_type()?)
    } else {
        return Ok(None);
    };
    let checker = &mut *environment.checker;
    let Shape::Function {
        binders,
        parameters,
        result,
        unsafe_,
        abi,
        variadic,
    } = written
    else {
        unreachable!()
    };
    let depth = u32::from(universals == 0);
    let Some(result) = checker.normalize_owned_family(source, owner, result, depth)? else {
        return Ok(None);
    };
    if checker.typed.types.contains_projection(result) {
        return Ok(None);
    }
    Ok(Some((
        [
            written,
            Shape::Function {
                binders,
                parameters,
                result,
                unsafe_,
                abi,
                variadic,
            },
        ],
        original,
    )))
}

fn explicit_family_output(
    checker: &Checker<'_>,
    [expected, actual]: [TypeId; 2],
) -> Option<(List, TypeId)> {
    let output = family_signature_output(checker, expected)?;
    (!checker.typed.types.contains_projection(actual)).then_some(output)
}

fn family_signature_output(checker: &Checker<'_>, expected: TypeId) -> Option<(List, TypeId)> {
    let types = &checker.typed.types;
    let Shape::Function {
        binders: 1..,
        parameters,
        result,
        ..
    } = types.get(expected)
    else {
        return None;
    };
    (checker.borrowed_family_projection(result)
        && !types
            .lists
            .get(parameters)
            .iter()
            .any(|&ty| types.contains_projection(ty)))
    .then_some((parameters, result))
}

fn written_projected_override(checker: &Checker<'_>, source: Site) -> Option<TypeId> {
    let (written, _) = checker.typed.normalized_node(source)?;
    checker
        .typed
        .types
        .contains_projection(written)
        .then_some(written)
}

fn closed_override_result(
    checker: &Checker<'_>,
    written: TypeId,
    expected: TypeId,
) -> Option<TypeId> {
    let types = &checker.typed.types;
    let Shape::Item(_, signature, ..) = types.get(written) else {
        return None;
    };
    let Shape::Function {
        parameters, result, ..
    } = types.get(signature)
    else {
        return None;
    };
    let Shape::Projection(member, _, _, arguments) = types.get(result) else {
        return None;
    };
    let (expected, _) = checker.projection_goal(expected);
    if member != expected
        || types
            .lists
            .get(parameters)
            .iter()
            .any(|&ty| types.contains_projection(ty))
    {
        return None;
    }
    let (_, goal) = checker.projection_goal(result);
    checker
        .closed_family_application(goal, types.arguments.family_arguments(arguments))
        .then_some(result)
}

fn erased_early_result(
    checker: &Checker<'_>,
    (owner, projection): (DefId, TypeId),
    actual: TypeId,
    parameters: List,
    regions: &[Region],
) -> bool {
    let types = &checker.typed.types;
    if types.has_regions(actual)
        || regions.contains(&Region::Erased)
        || types
            .lists
            .get(parameters)
            .iter()
            .any(|&ty| types.has_regions(ty) || types.has_parameters(ty))
    {
        return false;
    }
    let (member, _) = checker.projection_goal(projection);
    checker
        .typed
        .traits
        .results
        .as_ref()
        .and_then(|results| results.find_definition(owner, member))
        .and_then(|def| checker.typed.definitions[def.index()])
        .is_some_and(|ty| {
            !types.has_regions(ty) && !types.has_parameters(ty) && !types.contains_projection(ty)
        })
}

pub(super) fn retain_erased_family_input(
    checker: &mut Checker<'_>,
    source: Site,
    [expected, actual]: [TypeId; 2],
    substitute: &mut regions::substitute::Substituter,
) {
    let types = &checker.typed.types;
    if types.has_regions(expected)
        || types.has_regions(actual)
        || !checker.has_associated_families()
    {
        return;
    }
    let Some((written, _)) = checker.typed.normalized_node(source) else {
        return;
    };
    let Shape::Item(_, signature, ..) = types.get(written) else {
        return;
    };
    let shape = types.get(signature);
    let Shape::Function {
        binders: 1..,
        parameters,
        ..
    } = shape
    else {
        return;
    };
    if types
        .lists
        .get(parameters)
        .iter()
        .any(|&ty| checker.borrowed_family_projection(ty))
    {
        use regions::substitute::SignatureOrder;
        substitute.map_signature(
            &mut checker.typed.types,
            shape,
            0,
            &|region, _| region,
            SignatureOrder::Inputs,
        );
    }
}

pub(super) fn specialize_signature(
    environment: &mut TypeEnvironment<'_, '_, '_>,
    signature: TypeId,
    regions: Option<(u32, &[Region])>,
    scratch: &mut super::super::super::generics::substitute::Scratch,
) -> Result<TypeId> {
    let checker = &environment.checker;
    let types = &checker.typed.types;
    let reverse = checker.inspect_generics
        && matches!(types.get(signature), Shape::Function { result, .. }
            if matches!(types.get(result), Shape::Tuple(fields)
                if types.lists.get(fields).iter().any(|&field|
                    matches!(types.get(field), Shape::Projection(member, ..) if checker.family(member).is_some()))));
    let substitution = environment
        .type_substitution()
        .with_reversed_tuples(reverse);
    let term = match regions {
        Some((binders, arguments)) => substitution.reuse(scratch, |substitute| {
            substitute.apply_signature(signature, binders, arguments, false)
        })?,
        None => substitution.apply_reusing(signature, scratch)?,
    };
    Ok(term.resolved_type()?)
}

pub(super) struct CapturedResult {
    structural: Shape<TypeId>,
    late: u32,
    forwarded: Option<TypeId>,
}

pub(super) fn prepare_captured_family_result(
    environment: &mut TypeEnvironment<'_, '_, '_>,
    (implementation, source): (Implementation, Site),
    [expected, actual]: [TypeId; 2],
    (expected_regions, actual_regions, opened): (&[Region], &[Region], &mut Vec<Region>),
    scratch: &mut super::super::super::generics::substitute::Scratch,
) -> Result<Option<CapturedResult>> {
    let checker = &environment.checker;
    let captures = implementation.universals;
    // Late method slots occupy the suffix of the symbolic comparison.
    // The structural check below restores the independent method binder.
    let Some((_, result)) = family_signature_output(checker, expected) else {
        return Ok(None);
    };
    let types = &checker.typed.types;
    let Shape::Function {
        result: actual_result,
        ..
    } = types.get(actual)
    else {
        unreachable!()
    };
    let forwarded = if let Some(written) = written_projected_override(checker, source) {
        let Shape::Item(_, signature, ..) = types.get(written) else {
            return Ok(None);
        };
        let Some((_, written)) = family_signature_output(checker, signature) else {
            return Ok(None);
        };
        if checker
            .reference_forwarded_family(written, actual_result)
            .is_none()
        {
            return Ok(None);
        }
        Some(written)
    } else {
        if types.contains_projection(actual) {
            return Ok(None);
        }
        None
    };
    let (member, _) = checker.projection_goal(result);
    if checker.typed.types.declaring_trait(member) != implementation.application.definition {
        return Ok(None);
    }
    let mut next = captures;
    opened.clear();
    opened.extend(expected_regions.iter().map(|&region| {
        if region == Region::Erased {
            let index = next;
            next += 1;
            Region::Bound { depth: 0, index }
        } else {
            region
        }
    }));
    let late = next - captures;
    if late == 0 || actual_regions.len() != next as usize {
        return Ok(None);
    }
    if forwarded.is_some()
        && let Shape::Projection(_, _, _, inputs) = types.get(actual_result)
        && checker.has_regional_family_arguments(types.arguments.family_arguments(inputs).1)?
        && let Some(definition) = checker
            .typed
            .traits
            .results()?
            .find_definition(implementation.owner, member)
        && let Some(family) = checker.family(definition)
        && let Some(template) = checker.typed.definitions[definition.index()]
    {
        // The method comparison consumes the alias at the lifetime slots
        // of its own declaration before opening the method's inputs.
        let binders = family.regions;
        environment
            .checker
            .retain_scoped_family_body_type(template, binders)?;
    }
    let written = environment
        .type_substitution()
        .reuse(scratch, |walk| {
            walk.apply_signature(expected, 0, opened, true)
        })?
        .resolved_type()?;
    let checker = &mut *environment.checker;
    let Shape::Function {
        parameters,
        result,
        unsafe_,
        abi,
        variadic,
        ..
    } = checker.typed.types.get(written)
    else {
        unreachable!();
    };
    let Some(result) = checker.normalize_owned_family(source, implementation.owner, result, 0)?
    else {
        return Ok(None);
    };
    if checker.typed.types.contains_projection(result)
        && (forwarded.is_none() || result != actual_result)
    {
        return Ok(None);
    }
    let structural = Shape::Function {
        binders: 0,
        parameters,
        result,
        unsafe_,
        abi,
        variadic,
    };
    Ok(Some(CapturedResult {
        structural,
        late,
        forwarded,
    }))
}

impl Conformance {
    pub(super) fn check_captured_family_result(
        &mut self,
        checker: &mut Checker<'_>,
        (implementation, method, source): (Implementation, Dispatch, Site),
        actual: TypeId,
        CapturedResult {
            structural,
            late,
            forwarded,
        }: CapturedResult,
        (terms, proof): (&mut Terms, &mut regions::Proof),
    ) -> Result<()> {
        let captures = implementation.universals;
        let selected =
            Self::selected_type_substitution(&self.selected_arguments, checker, terms, source)
                .function_shape(actual, &mut self.signature_substitution)?;
        self.family_results.retain_captured_override(
            &mut checker.typed.types,
            &mut self.substitutions,
            implementation.application,
            (selected, forwarded),
            (captures, late),
        );
        let types = &mut checker.typed.types;
        types.intern(structural);
        if forwarded.is_some() {
            self.family_results.retain_forwarded_comparison(
                types,
                &mut self.substitutions,
                implementation.application.subject,
                structural,
                (captures, late),
            );
        }
        let (binders, arguments) =
            signature_arguments(&self.actual_regions, &mut self.opened_regions)
                .ok_or(Missing("signature arguments"))?;
        let arguments = regions::substitute::Substitution {
            arguments,
            captures: &[],
            remove_binder: false,
        };
        let [actual, expected] = [selected, structural].map(|shape| {
            self.substitutions.signature_shape(
                types,
                shape,
                binders,
                &arguments,
                regions::substitute::SignatureOrder::Inputs,
            )
        });
        Self::compare_shape(checker, terms, actual, expected).map_err(|failure| {
            Self::signature_error(checker, source, failure, forwarded.is_some())
        })?;
        self.start_proof(checker, implementation, method, source, proof, captures)?;
        Self::compare_regions(checker, source, proof, actual, expected);
        Ok(())
    }

    pub(super) fn check_explicit_family_result(
        &mut self,
        checker: &mut Checker<'_>,
        (implementation, method, source): (Implementation, Dispatch, Site),
        (actual, universals): (TypeId, u32),
        ([written, normalized], projected_override): ([Shape<TypeId>; 2], Option<TypeId>),
        (terms, proof): (&mut Terms, &mut regions::Proof),
    ) -> Result<()> {
        let Shape::Function { binders, .. } = written else {
            unreachable!()
        };
        let mut actual =
            Self::selected_type_substitution(&self.selected_arguments, checker, terms, source)
                .function_shape(actual, &mut self.signature_substitution)?;
        let types = &mut checker.typed.types;
        if universals == 0 {
            // A closed projection can retain its written arguments through
            // the comparison before the selected shapes establish equality.
            let viewed = match (projected_override, actual) {
                (
                    Some(result),
                    Shape::Function {
                        binders,
                        parameters,
                        unsafe_,
                        abi,
                        variadic,
                        ..
                    },
                ) => Shape::Function {
                    binders,
                    parameters,
                    result,
                    unsafe_,
                    abi,
                    variadic,
                },
                _ => actual,
            };
            retain_comparison_types(
                &mut self.substitutions,
                &mut self.opened_regions,
                types,
                [written, viewed],
                0,
            );
            if let Shape::Function {
                binders: local,
                result,
                ..
            } = actual
            {
                retain_opened_result(&mut self.substitutions, types, result, local, binders);
            }
            retain_comparison_types(
                &mut self.substitutions,
                &mut self.opened_regions,
                types,
                [
                    normalized,
                    if projected_override.is_some() {
                        actual
                    } else {
                        normalized
                    },
                ],
                0,
            );
        } else if let Shape::Function { binders, .. } = &mut actual {
            *binders = 0;
        }
        self.start_proof(checker, implementation, method, source, proof, universals)?;
        Self::compare_local_shapes(checker, source, terms, proof, [actual, normalized])?;
        Ok(())
    }
}

impl Results {
    fn retain_captured_override(
        &mut self,
        types: &mut Types,
        substitute: &mut regions::substitute::Substituter,
        parent: Application,
        (selected, written): (Shape<TypeId>, Option<TypeId>),
        (captures, late): (u32, u32),
    ) {
        use regions::substitute::SignatureOrder;
        let Shape::Function {
            binders,
            parameters,
            result,
            unsafe_,
            abi,
            variadic,
        } = selected
        else {
            unreachable!()
        };
        let pending = |slot| Region::Pending(NonZeroU32::new(slot + 1).unwrap());
        substitute.with_reversed_tuples(|substitute| {
            let compared = Shape::Function {
                binders,
                parameters,
                result: written.unwrap_or(result),
                unsafe_,
                abi,
                variadic,
            };
            substitute.map_signature(
                types,
                compared,
                0,
                &|region, nesting| match region {
                    Region::Bound { depth, index } if depth == nesting && index >= captures => {
                        pending(index - captures)
                    }
                    _ => region,
                },
                SignatureOrder::Inputs,
            );
            let replay_parent =
                |work: &mut regions::substitute::Substituter, types: &mut Types, first| {
                    work.reset();
                    work.application(types, parent, &|region, nesting| match region {
                        Region::Bound { depth, index } if depth == nesting && index < captures => {
                            pending(first + index)
                        }
                        _ => region,
                    });
                };
            let apply_result = |region, nesting| match region {
                Region::Bound { depth, index } if depth == nesting => {
                    if index < captures {
                        pending(late + captures + late + index)
                    } else {
                        pending(late + index)
                    }
                }
                _ => region,
            };
            let regional_arguments =
                match types.get(result) {
                    Shape::Projection(_, _, _, inputs) if written.is_some() => {
                        let (_, arguments) = types.arguments.family_arguments(inputs);
                        types.arguments.get(arguments).iter().any(|&arg| {
                        matches!(arg, Argument::Type(ty) if ty.may_have_regions(types))
                    }).then_some(arguments)
                    }
                    _ => None,
                };
            // Parent lookup and result formation open separate captures.
            replay_parent(substitute, types, late);
            if let Some(arguments) = regional_arguments {
                substitute.reset();
                substitute.arguments(types, arguments, 0, &apply_result);
                // The result arguments still belong to the active substitution.
                replay_parent(
                    &mut regions::substitute::Substituter::default(),
                    types,
                    late + captures + late,
                );
            } else {
                replay_parent(substitute, types, late + captures + late);
                substitute.reset();
            }
            substitute.rewrite(types, result, 0, &apply_result);
            if let Some(arguments) = regional_arguments {
                substitute.reset();
                substitute.arguments(types, arguments, 0, &|region, depth| {
                    super::super::families::open_family_slot_after(
                        region,
                        depth,
                        captures + late,
                        captures + 2 * late,
                    )
                });
            }
        });
    }

    fn retain_forwarded_comparison(
        &mut self,
        types: &mut Types,
        substitute: &mut regions::substitute::Substituter,
        parent: TypeId,
        structural: Shape<TypeId>,
        (captures, late): (u32, u32),
    ) {
        use regions::substitute::SignatureOrder;
        // Relate the normalized comparison to the forwarded invocation.
        // The invocation's reborrow slots precede the two parent witnesses.
        for first in [3 * late + 2 * captures, 3 * late + 3 * captures] {
            substitute.reset();
            substitute.rewrite(types, parent, 0, &|region, nesting| match region {
                Region::Bound { depth, index } if depth == nesting && index < captures => {
                    Region::Pending(NonZeroU32::new(first + index + 1).unwrap())
                }
                _ => region,
            });
        }
        substitute.map_signature(
            types,
            structural,
            0,
            &|region, nesting| match region {
                Region::Bound { depth, index } if depth == nesting && index >= captures => {
                    Region::Pending(NonZeroU32::new(index - captures + 1).unwrap())
                }
                _ => region,
            },
            SignatureOrder::Inputs,
        );
    }

    pub(super) fn retain_nested(
        &mut self,
        checker: &mut Checker<'_>,
        substitute: &mut regions::substitute::Substituter,
        written: TypeId,
        selected: TypeId,
    ) {
        if written == selected || !checker.typed.types.contains_projection(written) {
            return;
        }
        self.pending.push((written, selected));
        while let Some((written, selected)) = self.pending.pop() {
            let types = &mut checker.typed.types;
            if written == selected
                || !types.contains_projection(written)
                || !self.seen.insert((written, selected))
            {
                continue;
            }
            match (types.get(written), types.get(selected)) {
                (
                    Shape::Function {
                        result: written, ..
                    },
                    Shape::Function {
                        binders, result, ..
                    },
                ) => {
                    if binders != 0
                        && checker.borrowed_family_projection(written)
                        && !checker.typed.types.contains_projection(result)
                    {
                        retain_opened_result(
                            substitute,
                            &mut checker.typed.types,
                            result,
                            binders,
                            0,
                        );
                    } else {
                        self.pending.push((written, result));
                    }
                }
                (Shape::Tuple(written), Shape::Tuple(selected)) => {
                    self.pending.extend(
                        types
                            .lists
                            .get(written)
                            .iter()
                            .copied()
                            .zip(types.lists.get(selected).iter().copied()),
                    );
                }
                (Shape::Array(written, _), Shape::Array(selected, _)) => {
                    self.pending.push((written, selected));
                }
                _ => {}
            }
        }
        self.seen.clear();
    }
}

fn retain_opened_result(
    substitute: &mut regions::substitute::Substituter,
    types: &mut Types,
    result: TypeId,
    binders: u32,
    offset: u32,
) {
    substitute.reset();
    substitute.with_reversed_tuples(|substitute| {
        substitute.rewrite(types, result, 0, &|region, depth| match region {
            Region::Bound {
                depth: owner,
                index,
            } if owner == depth && index < binders => {
                Region::Pending(NonZeroU32::new(offset + index + 1).unwrap())
            }
            _ => region,
        })
    });
}
