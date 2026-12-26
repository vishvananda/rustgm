use super::{
    Application, Argument, Assumptions, Candidate, Checker, Class, Conditions, DefId,
    DeferredProjection, Evidence, Failure, Goal, GoalOrigin, Implementation, List, Missing,
    Outcome, Predicate, Region, Relation, Result, Shape, Site, Term, Terms, TraitProof, TypeId,
    constraints, has_previewable_result, instantiate_with_projections, projections, regions, store,
    substitute_condition_type,
};

use crate::names::types::declarations::traits::ProofContext;

type CallableOutputInputs<'a> = (
    Application,
    (Option<DefId>, &'a [Region], &'a [Argument]),
    bool,
    bool,
);

enum ProjectionDeduction<'a> {
    Premise(&'a mut bool),
    Parameter,
    Preview,
    BeforeCallableMatch(&'a mut Vec<DeferredProjection>),
    AfterCallableMatch,
}

impl TraitProof {
    // An object binding names a type. When the object supplies a trait
    // implementation, check the declared bounds on that type in the
    // caller's environment. Using the result itself as a premise would
    // allow a generic caller to manufacture evidence such as T: Copy.
    pub(super) fn select_object(
        &mut self,
        (checker, source, terms): ProofContext<'_, '_>,
        assumptions: &Assumptions,
        key: Application,
    ) -> Result<Outcome> {
        let proven = Outcome::Proven(Evidence::Assumed(key));
        let types = &checker.typed.types;
        let Shape::Object(_, bounds) = types.get(key.subject) else {
            return Ok(proven);
        };
        let Some(results) = &checker.typed.traits.results else {
            return Ok(proven);
        };
        let mut selected = Vec::new();
        let mut requirements = Vec::new();
        for &bound in types.object_bound_list(bounds) {
            let store::ObjectBound::Equality(member, inputs, result) = bound else {
                continue;
            };
            if inputs.binders != 0 {
                continue;
            }
            // An equality can refer to a sibling declared by a supertrait.
            selected.push((member, Argument::Type(result.into())));
            if !results.written_contract(member).is_empty()
                && types.declaring_trait(member) == key.definition
                && inputs.lifetimes == key.lifetimes
                && inputs.arguments == key.arguments
            {
                requirements.extend_from_slice(results.written_contract(member));
            }
        }
        if requirements.is_empty() {
            return Ok(proven);
        }
        let schema = checker.typed.traits.schemas[&key.definition];
        let lifetimes = types.region_lists.get(key.lifetimes).to_vec();
        let arguments = types.arguments.get(key.arguments).to_vec();
        let mut env = super::TypeEnvironment::new(
            checker,
            source,
            (schema.self_def, key.subject),
            key.definition,
            &lifetimes,
            &arguments,
        );
        env.extra = &selected;
        env.replace_associated = true;
        let mut applied = Vec::with_capacity(requirements.len());
        for (_, requirement) in requirements {
            env.checker.spend_trait_work(source)?;
            applied.push(env.predicate(requirement)?);
        }
        if self.check_result_conditions(checker, source, terms, assumptions, applied)? {
            Ok(proven)
        } else {
            Ok(Outcome::Missing)
        }
    }

    // In an impl conditioned on P: Fn(&T), a caller's higher-ranked
    // bound on P can determine T. Supertraits can repeat an input tuple.
    // Distinct tuples need more information before we can select one.
    fn assumed_callback_inputs(
        checker: &Checker<'_>,
        assumptions: &Assumptions,
        subject: TypeId,
        binders: u32,
    ) -> Option<List> {
        let types = &checker.typed.types;
        let mut inputs = None;
        for (bound, count) in assumptions.quantified_receivers(types, subject) {
            if count != binders || !checker.graph.source_call_trait(bound.definition) {
                continue;
            }
            let [Argument::Type(tuple)] = types.arguments.get(bound.arguments) else {
                return None;
            };
            let Shape::Tuple(parameters) = types.get(tuple.concrete()?) else {
                return None;
            };
            if inputs
                .replace(parameters)
                .is_some_and(|prior| prior != parameters)
            {
                return None;
            }
        }
        inputs
    }

    // A generic item or closure can need the impl's inputs to settle
    // its signature. Relate the open signatures before requiring a
    // concrete result or capture environment.
    // The selected impl still has to prove the complete condition.
    pub(in crate::names::types) fn infer_callback_signature(
        (checker, source, terms): ProofContext<'_, '_>,
        (binders, projection, result): (u32, TypeId, TypeId),
        (owner, lifetimes, arguments): (DefId, &[Region], &[Argument]),
        assumptions: &Assumptions,
    ) -> Result<bool> {
        use crate::names::source_bindings::Role;

        let types = &checker.typed.types;
        let Shape::Projection(member, subject, List::EMPTY, inputs) = types.get(projection) else {
            return Ok(true);
        };
        if checker.graph.role(Role::FnOnceOutput) != Some(member) {
            return Ok(true);
        }
        let Shape::Parameter(parameter, _) = types.get(subject) else {
            return Ok(true);
        };
        let Some(Argument::Type(callback)) = checker.generics.argument(owner, arguments, parameter)
        else {
            return Ok(true);
        };
        let [Argument::Type(tuple)] = types.arguments.get(inputs) else {
            return Ok(true);
        };
        let tuple = tuple.resolved_type()?;
        let Shape::Tuple(parameters) = types.get(tuple) else {
            return Ok(true);
        };
        if types.contains_projection(tuple) || types.contains_projection(result) {
            return Ok(true);
        }
        let callback = terms.find_root(callback);
        let (signature, inputs_only) = match terms.shape(types, callback) {
            Some(Shape::Item(_, signature, ..) | Shape::Closure(_, signature, ..)) => {
                (signature, false)
            }
            Some(Shape::Function {
                unsafe_: false,
                abi: store::Abi::Rust,
                variadic: false,
                ..
            }) => (callback, false),
            Some(Shape::Parameter(..)) if binders != 0 => {
                let Some(inputs) = Self::assumed_callback_inputs(
                    checker,
                    assumptions,
                    callback.resolved_type()?,
                    binders,
                ) else {
                    return Ok(true);
                };
                // The quantified trait supplies only the inputs. Its Output
                // equation is checked separately by the complete proof.
                let signature = checker.typed.types.intern(Shape::Function {
                    binders,
                    parameters: inputs,
                    result: store::UNIT,
                    unsafe_: false,
                    abi: store::Abi::Rust,
                    variadic: false,
                });
                (signature.into(), true)
            }
            _ => return Ok(true),
        };
        // FnOnce's tuple and Output share the same binder. Keep that
        // binder around both sides so no bound region becomes an argument.
        let expected = checker.typed.types.intern(Shape::Function {
            binders,
            parameters,
            result,
            unsafe_: false,
            abi: store::Abi::Rust,
            variadic: false,
        });
        let expected = substitute_condition_type(
            checker,
            source,
            terms,
            expected,
            (Some(owner), lifetimes, arguments),
            None,
        )?;
        let checkpoint = terms.checkpoint();
        let result = (|| {
            if checker.for_lowir && !inputs_only {
                let is_closure = matches!(
                    terms.shape(&checker.typed.types, terms.find_root(callback)),
                    Some(Shape::Closure(..))
                );
                if is_closure {
                    // A nested closure can supply I in for<'a> FnMut(&'a mut I).
                    // Rebase the known referent into the caller of this bound
                    // in either direction.
                    Self::infer_item_referents(
                        &mut checker.typed.types,
                        terms,
                        expected,
                        signature,
                    )?;
                    Self::infer_item_referents(
                        &mut checker.typed.types,
                        terms,
                        signature,
                        expected,
                    )?;
                } else {
                    Self::infer_item_referents(
                        &mut checker.typed.types,
                        terms,
                        signature,
                        expected,
                    )?;
                    Self::open_dispatched_aggregate_referents(checker, terms, signature, expected)?;
                }
                if Self::infer_caller_result(&mut checker.typed.types, terms, signature, expected)?
                    || Self::infer_outer_item_result(
                        &mut checker.typed.types,
                        terms,
                        signature,
                        expected,
                    )?
                {
                    return Ok(());
                }
            }
            terms.relate(
                &checker.typed.types,
                signature,
                expected,
                Relation::CallableInference { inputs_only },
                true,
            )
        })();
        let result = result.and_then(|()| {
            if inputs_only {
                return Ok(());
            }
            terms.infer_callback_result(&mut checker.typed.types, signature, expected)
        });
        terms.resolve_checkpoint(checkpoint, result.is_ok());
        if matches!(result, Err(Failure::Budget)) {
            return Err(checker.error(source, Failure::Budget.message()));
        }
        Ok(inputs_only
            || result.is_ok()
            || !Self::conflicting_outputs(&checker.typed.types, terms, signature, expected))
    }

    // Matching a callback may leave one result argument unsolved. Two
    // different concrete types in another argument still disprove the
    // equality, even after rolling back tentative input bindings.
    fn conflicting_outputs(
        types: &store::Types,
        terms: &Terms,
        actual: Term,
        expected: Term,
    ) -> bool {
        let output = |signature| {
            let Shape::Function { result, .. } = terms.shape(types, terms.find_root(signature))?
            else {
                return None;
            };
            let result = terms.find_root(result);
            let Shape::Aggregate(def, _, _, arguments) = terms.shape(types, result)? else {
                return None;
            };
            Some((def, terms.item_arguments(types, result, arguments)))
        };
        let (Some((left, args)), Some((right, slots))) = (output(actual), output(expected)) else {
            return false;
        };
        left == right
            && args.iter().zip(slots).any(|(&a, &b)| {
                let (Argument::Type(a), Argument::Type(b)) = (a, b) else {
                    return false;
                };
                let shape = |t| terms.shape(types, terms.find_root(t));
                // A caller's generic parameter is rigid. An open impl
                // variable or a projection may still acquire either shape.
                match (shape(a), shape(b)) {
                    (Some(Shape::Primitive(x)), Some(Shape::Primitive(y))) => x != y,
                    (
                        Some(Shape::Tuple(_) | Shape::Primitive(_) | Shape::Aggregate(..)),
                        Some(Shape::Parameter(..)),
                    )
                    | (
                        Some(Shape::Parameter(..)),
                        Some(Shape::Tuple(_) | Shape::Primitive(_) | Shape::Aggregate(..)),
                    ) => true,
                    _ => false,
                }
            })
    }

    // In `for<'a> fn(&'a mut T)`, the item's T belongs to its caller.
    // If a late argument supplies `&'s U`, store it in T before shifting
    // it into the signature. A slot bound by the callback cannot escape.
    pub(super) fn infer_item_referents(
        types: &mut store::Types,
        terms: &mut Terms,
        actual: Term,
        expected: Term,
    ) -> std::result::Result<(), Failure> {
        use super::super::generics::rebase_callable_types;
        use regions::substitute::Substituter;

        let actual = terms.find_root(actual);
        if actual.concrete().is_some() {
            return Ok(());
        }
        let expected = terms.find_root(expected);
        let (
            Some(Shape::Function {
                parameters: inputs, ..
            }),
            Some(Shape::Function {
                parameters: required,
                ..
            }),
        ) = (terms.shape(types, actual), terms.shape(types, expected))
        else {
            return Ok(());
        };
        let count = terms.list_len(types, actual, inputs);
        if count != terms.list_len(types, expected, required) {
            return Ok(());
        }
        for index in 0..count {
            let parameter = terms.find_root(terms.list_child(types, actual, inputs, index));
            if !terms.has_caller_component(parameter) {
                continue;
            }
            let argument = terms.find_root(terms.list_child(types, expected, required, index));
            let (Some(Shape::Reference(_, _, target)), Some(Shape::Reference(_, _, provided))) =
                (terms.shape(types, parameter), terms.shape(types, argument))
            else {
                continue;
            };
            if let Some(ty) = terms.find_root(provided).concrete()
                && types.has_regions(ty)
                && let Some([caller]) =
                    rebase_callable_types(types, &mut Substituter::default(), [ty], 1)
            {
                terms.relate(types, target, caller.into(), Relation::TraitEqual, true)?;
                terms.finish_known(types, parameter)?;
            }
        }
        Ok(())
    }

    // When a deferred signature stores its open result in the caller's frame
    // (`ShapeWithCallerChild`), rebase a concrete expected result out of the
    // callback's binder before relating so finishing does not double-lift it.
    fn infer_caller_result(
        types: &mut store::Types,
        terms: &mut Terms,
        actual: Term,
        expected: Term,
    ) -> std::result::Result<bool, Failure> {
        use super::super::generics::rebase_callable_types;
        use regions::substitute::Substituter;

        let actual = terms.find_root(actual);
        if actual.concrete().is_some() || !terms.has_caller_child(actual) {
            return Ok(false);
        }
        let expected = terms.find_root(expected);
        let (
            Some(Shape::Function {
                binders, result, ..
            }),
            Some(Shape::Function {
                binders: required,
                result: output,
                ..
            }),
        ) = (terms.shape(types, actual), terms.shape(types, expected))
        else {
            return Ok(false);
        };
        if binders != required {
            return Ok(false);
        }
        let Some(ty) = terms.finish_known(types, output)? else {
            return Ok(false);
        };
        if !types.has_regions(ty) {
            return Ok(false);
        }
        let Some([caller]) = rebase_callable_types(types, &mut Substituter::default(), [ty], 1)
        else {
            return Ok(false);
        };
        if caller == ty {
            return Ok(false);
        }
        terms.relate(
            types,
            actual,
            expected,
            Relation::CallableInference { inputs_only: true },
            true,
        )?;
        terms.relate(types, result, caller.into(), Relation::TraitEqual, true)?;
        Ok(true)
    }

    // An associated result can already have been resolved under the
    // item's binder, for example `I::Tail` in an explicitly applied item.
    // Infer an open output parameter only when every lifetime in that
    // result has a name outside the binder. The complete proof follows.
    pub(super) fn infer_outer_item_result(
        types: &mut store::Types,
        terms: &mut Terms,
        signature: Term,
        expected: Term,
    ) -> std::result::Result<bool, Failure> {
        use super::super::generics::rebase_callable_types;
        use regions::substitute::Substituter;

        let Some(Shape::Function {
            binders, result, ..
        }) = terms.shape(types, terms.find_root(signature))
        else {
            return Ok(false);
        };
        let Some(Shape::Function {
            binders: required,
            result: output,
            ..
        }) = terms.shape(types, terms.find_root(expected))
        else {
            return Ok(false);
        };
        if binders == 0 || binders != required {
            return Ok(false);
        }
        let result = terms.find_root(result);
        let output = terms.find_root(output);
        // For a known Result<&'s [T], E> matched against Result<O, E>,
        // infer O in the caller. Comparing the original result again under
        // the callback binder would treat the rebased 's as a call lifetime.
        // Keep explicit bound regions on the required side in their scope.
        let open_arguments = match terms.shape(types, output) {
            Some(Shape::Aggregate(_, _, List::EMPTY, args)) if output.concrete().is_none() => {
                terms.item_arguments(types, output, args).iter().all(|arg| {
                    let Argument::Type(slot) = *arg else {
                        return true;
                    };
                    let slot = terms.find_root(slot);
                    terms.variable_class(slot).is_some()
                        || slot.concrete().is_some_and(|ty| !types.has_regions(ty))
                })
            }
            _ => false,
        };
        if (terms.variable_class(output).is_some() || open_arguments)
            && let Some(ty) = terms.finish_known(types, result)?
            && types.has_regions(ty)
            && let Some([caller]) =
                rebase_callable_types(types, &mut Substituter::default(), [ty], 1)
            && caller != ty
        {
            terms.relate(
                types,
                signature,
                expected,
                Relation::CallableInference { inputs_only: true },
                true,
            )?;
            terms.relate(types, output, caller.into(), Relation::TraitEqual, true)?;
            return Ok(true);
        }
        // A partially inferred Result<T, E> can already determine T
        // while E remains open. T has to leave the same binder as a
        // complete output would.
        if let (Some(Shape::Aggregate(a, _, _, left)), Some(Shape::Aggregate(b, _, _, right))) =
            (terms.shape(types, result), terms.shape(types, output))
            && a == b
            && output.concrete().is_none()
        {
            let args = terms.item_arguments(types, result, left);
            let slots = terms.item_arguments(types, output, right);
            let mut solutions = Vec::new();
            for (&actual, &expected) in args.iter().zip(slots) {
                if let (Argument::Type(item), Argument::Type(slot)) = (actual, expected)
                    && terms.variable_class(terms.find_root(slot)).is_some()
                    && let Some(ty) = terms.find_root(item).concrete()
                    && types.has_regions(ty)
                {
                    solutions.push((slot, ty));
                }
            }
            for (slot, ty) in solutions {
                if let Some([caller]) =
                    rebase_callable_types(types, &mut Substituter::default(), [ty], 1)
                    && caller != ty
                {
                    terms.relate(types, slot, caller.into(), Relation::TraitEqual, true)?;
                }
            }
        }
        Ok(false)
    }

    pub(in crate::names::types) fn infer_open_condition_equation(
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        assumptions: &Assumptions,
        [left, right]: [TypeId; 2],
        (owner, lifetimes, arguments): (DefId, &[Region], &[Argument]),
    ) -> Result<bool> {
        let checkpoint = terms.checkpoint();
        let types = checker.typed.types.checkpoint();
        let revision = checker.type_publication_revision();
        let result = (|| {
            let mut projections = Vec::new();
            let mut apply = |ty| {
                substitute_condition_type(
                    checker,
                    source,
                    terms,
                    ty,
                    (Some(owner), lifetimes, arguments),
                    Some(&mut projections),
                )
            };
            let (left, right) = (apply(left)?, apply(right)?);
            Self::equate_previewed_results(
                checker,
                source,
                terms,
                assumptions,
                (left, right),
                projections,
            )
        })();
        let retain = matches!(result, Ok(true));
        let progress = retain && !terms.preserves_bindings(&checkpoint);
        terms.resolve_checkpoint(checkpoint, retain);
        if !retain && revision == checker.type_publication_revision() {
            checker.typed.types.rewind(types);
        }
        // The ordinary condition check proves the selected parents and
        // retains their region obligations once inference has completed.
        result.map(|_| progress)
    }

    // Preview Deref::Target without turning a possible dereference into a
    // call or an obligation. Only an unresolved variable already belonging
    // to the receiver may escape this probe.
    pub(in crate::names::types) fn open_deref_endpoint(
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        assumptions: &Assumptions,
        mut subject: Term,
    ) -> Result<Option<Term>> {
        use crate::names::source_bindings::Role;
        let Some(member) = checker.graph.role(Role::DerefTarget) else {
            return Ok(None);
        };
        let checkpoint = terms.checkpoint();
        let types = checker.typed.types.checkpoint();
        let revision = checker.type_publication_revision();
        let result = (|| {
            let mut proof = Self::default();
            for _ in 0..128 {
                let root = terms.find_root(subject);
                match terms.shape(&checker.typed.types, root) {
                    Some(Shape::Reference(_, _, target) | Shape::Pointer(_, target)) => {
                        subject = target;
                    }
                    Some(Shape::Aggregate(..)) if root.concrete().is_none() => {
                        let result = terms.variable(Class::Any);
                        let request = Self::member_projection(
                            checker,
                            root,
                            result,
                            member,
                            List::EMPTY,
                            List::EMPTY,
                        )?;
                        if !projections::LocalProjections::preview_projection_shapes(
                            (&mut proof, false),
                            checker,
                            (source, 0),
                            terms,
                            Some(assumptions),
                            vec![request],
                        )? || terms.find_root(result) == root
                        {
                            return Ok(None);
                        }
                        subject = result;
                    }
                    _ => {
                        return Ok((checkpoint.predates(root)
                            && terms.preserves_bindings(&checkpoint))
                        .then_some(root));
                    }
                }
            }
            Err(checker.error(source, "dereference recursion limit exceeded"))
        })();
        terms.resolve_checkpoint(checkpoint, false);
        if revision == checker.type_publication_revision() {
            checker.typed.types.rewind(types);
        }
        result
    }

    fn member_projection(
        checker: &Checker<'_>,
        subject: Term,
        result: Term,
        member: DefId,
        regions: List,
        arguments: List,
    ) -> Result<DeferredProjection> {
        Ok(DeferredProjection {
            member,
            original: checker.typed.definition_type(member)?,
            depth: 0,
            subject,
            regions,
            arguments: checker.typed.types.arguments.get(arguments).to_vec(),
            result,
            family: None,
        })
    }

    pub(in crate::names::types) fn infer_open_member_equation(
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        assumptions: &Assumptions,
        subject: Term,
        (member, lifetimes, arguments, right): (DefId, List, List, TypeId),
    ) -> Result<()> {
        let checkpoint = terms.checkpoint();
        let types = checker.typed.types.checkpoint();
        let revision = checker.type_publication_revision();
        let left = terms.variable(Class::Any);
        let request =
            Self::member_projection(checker, subject, left, member, lifetimes, arguments)?;
        let result = Self::equate_previewed_results(
            checker,
            source,
            terms,
            assumptions,
            (left, right.into()),
            vec![request],
        );
        let retain = matches!(result, Ok(true));
        terms.resolve_checkpoint(checkpoint, retain);
        if !retain && revision == checker.type_publication_revision() {
            checker.typed.types.rewind(types);
        }
        result.map(|_| ())
    }

    pub(in crate::names::types) fn equate_previewed_results(
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        assumptions: &Assumptions,
        (left, right): (Term, Term),
        projections: Vec<DeferredProjection>,
    ) -> Result<bool> {
        let complete = projections::LocalProjections::preview_projection_shapes(
            (&mut Self::default(), false),
            checker,
            (source, 0),
            terms,
            Some(assumptions),
            projections,
        )?;
        if !complete {
            return Ok(false);
        }
        let mut operands = [left, right];
        for operand in &mut operands {
            if let Some(ty) = terms.find_root(*operand).concrete()
                && checker.typed.types.contains_projection(ty)
            {
                // Apply caller equalities before a preview can bind an open
                // argument to a reducible associated type.
                let mut root = [ty];
                assumptions.normalize_equations(checker, source, &mut root, 0)?;
                *operand = root[0].into();
            }
        }
        let [left, right] = operands;
        match terms.relate(
            &checker.typed.types,
            left,
            right,
            Relation::TraitEqual,
            true,
        ) {
            Ok(()) => Ok(true),
            Err(Failure::Budget) => Err(checker.error(source, Failure::Budget.message())),
            Err(_) => Ok(false),
        }
    }

    pub(super) fn instantiate_partial_premise(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        assumptions: &Assumptions,
        required: Application,
        (owner, lifetimes, arguments, complete): (DefId, &[Region], &[Argument], &mut bool),
    ) -> Result<(Goal, Option<bool>)> {
        let mut projections = Vec::new();
        let goal = instantiate_with_projections(
            checker,
            source,
            terms,
            required,
            Some(owner),
            (lifetimes, arguments),
            (None, Some(&mut projections)),
        )?;
        // Preview open projections in a premise (such as `R::Target: TryRng`
        // or `<I::Item as Pair>::Left: Read<E>`) so impossible candidates can
        // be ruled out and outer premises can infer open parameters. A preview
        // still owes a full proof after those inputs settle.
        let deduction = ProjectionDeduction::Premise(complete);
        let status = self.complete_deduction_projections(
            checker,
            source,
            terms,
            assumptions,
            &mut projections,
            deduction,
        )?;
        Ok((goal, status))
    }

    pub(in crate::names::types::declarations) fn legacy_receiver_target(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        (written, subject): (TypeId, TypeId),
        (terms, assumptions, regions): (&mut Terms, &Assumptions, &mut regions::Proof),
        mut views: Option<&mut super::super::ReceiverCandidateViews>,
    ) -> Result<Option<TypeId>> {
        use crate::names::source_bindings::Role;
        let (Some(legacy), Some(deref), Some(member)) = (
            checker.graph.role(Role::LegacyReceiver),
            checker.graph.role(Role::Deref),
            checker.graph.role(Role::DerefTarget),
        ) else {
            return Ok(None);
        };
        let application = |definition| Application {
            definition,
            subject,
            lifetimes: List::EMPTY,
            arguments: List::EMPTY,
        };
        let open = written != subject;
        if let Some(views) = views.as_deref_mut().filter(|_| open) {
            views.retain(checker, legacy, subject, regions.declaration_witness_base())?;
        }
        if self
            .check_declaration_application(
                (checker, source, terms),
                assumptions,
                application(legacy),
                regions,
                open,
            )?
            .is_none()
        {
            return Ok(None);
        }
        let goal = application(deref);
        if let Some(views) = views.as_deref_mut().filter(|_| open) {
            views.retain(checker, deref, subject, regions.declaration_witness_base())?;
        }
        let Some(evidence) = self.check_declaration_application(
            (checker, source, terms),
            assumptions,
            goal,
            regions,
            open,
        )?
        else {
            return Ok(None);
        };
        let evidence = if open {
            let types = &mut checker.typed.types;
            for receiver in [written, subject] {
                types.intern(Shape::Projection(
                    member,
                    receiver,
                    List::EMPTY,
                    List::EMPTY,
                ));
            }
            if let Evidence::Implemented {
                implementation,
                arguments,
                lifetimes,
            } = evidence
                && lifetimes != List::EMPTY
            {
                let base = regions.declaration_witness_base();
                if let Some(views) = views {
                    views.retain(checker, deref, subject, base)?;
                }
                // Apply the selected Target under local lifetime witnesses.
                // Reuse the selected implementation and its type arguments.
                let applied: Vec<_> = checker
                    .typed
                    .types
                    .region_lists
                    .get(lifetimes)
                    .iter()
                    .copied()
                    .map(|lifetime| {
                        regions.alias_declaration_region(&checker.typed, source, lifetime)
                    })
                    .collect();
                let lifetimes = checker.typed.types.region_lists.intern(&applied);
                // Publish the declaration's receiver view before applying
                // the selected type arguments to its associated result.
                regions::substitute::Substituter::default().apply(
                    &mut checker.typed.types,
                    implementation.application.subject,
                    0,
                    &regions::substitute::Substitution {
                        arguments: &applied,
                        captures: &[],
                        remove_binder: false,
                    },
                );
                Evidence::Implemented {
                    implementation,
                    arguments,
                    lifetimes,
                }
            } else {
                evidence
            }
        } else {
            evidence
        };
        let target =
            Self::legacy_receiver_result(checker, source, assumptions, member, goal, evidence)?;
        self.normalize_receiver_target(checker, source, target, (terms, assumptions, regions))
    }

    fn normalize_receiver_target(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        mut target: Option<TypeId>,
        (terms, assumptions, regions): (&mut Terms, &Assumptions, &mut regions::Proof),
    ) -> Result<Option<TypeId>> {
        // A forwarding Deref impl can name its pointer's associated
        // Target. Follow that equation in the same declaration scope.
        for _ in 0..128 {
            let Some(ty) = target else { return Ok(None) };
            if !matches!(checker.typed.types.get(ty), Shape::Projection(..)) {
                return Ok(target);
            }
            let (member, parent) = checker.projection_goal(ty);
            let Some(evidence) =
                self.check_application(checker, source, terms, assumptions, parent, regions)?
            else {
                return Ok(None);
            };
            target = Self::legacy_receiver_result(
                checker,
                source,
                assumptions,
                member,
                parent,
                evidence,
            )?;
            if target == Some(ty) {
                return Ok(None);
            }
        }
        Ok(None)
    }

    pub(in crate::names::types::declarations) fn legacy_receiver_result(
        checker: &mut Checker<'_>,
        source: Site,
        assumptions: &Assumptions,
        member: DefId,
        goal: Application,
        evidence: Evidence,
    ) -> Result<Option<TypeId>> {
        if let Evidence::Implemented { implementation, .. } = evidence
            && !checker.closed_trait(goal)
            && !checker.final_associated_type(member, implementation.owner)
        {
            return Ok(None);
        }
        Self::result_from_evidence(checker, source, assumptions, member, evidence, None)
    }

    pub(in crate::names::types::declarations::traits) fn projection_candidate_viable(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        assumptions: &Assumptions,
        goal: &Goal,
        implementation: Implementation,
    ) -> Result<bool> {
        let outcome = self.try_candidate(
            (checker, source, terms),
            assumptions,
            goal,
            Candidate::Implementation(implementation),
            false,
        )?;
        Ok(!matches!(outcome, Outcome::Missing))
    }

    pub(super) fn infer_associated_lifetimes(
        &mut self,
        (checker, source, terms): ProofContext<'_, '_>,
        assumptions: &Assumptions,
        owner: DefId,
        arguments: &[Argument],
        preview: bool,
        lifetimes: &mut [Option<Region>],
    ) -> Result<()> {
        let select = checker.graph.has_source_sysroot();
        if !(select || assumptions.source_body && assumptions.has_equations()) {
            return Ok(());
        }
        // An associated reference can determine a lifetime absent from
        // the inputs. The full premise still checks the pointee and the
        // equality of the lifetimes in the caller's scope.
        for index in 0..checker.owner_predicates(owner).len() {
            let (_, Predicate::ProjectionEq(left, right)) = checker.owner_predicates(owner)[index]
            else {
                continue;
            };
            let types = &checker.typed.types;
            let Shape::Reference(mutable, Region::Bound { depth: 0, index }, _) = types.get(right)
            else {
                continue;
            };
            let Some(slot @ None) = lifetimes.get_mut(index as usize) else {
                continue;
            };
            let Shape::Projection(member, subject, List::EMPTY, List::EMPTY) = types.get(left)
            else {
                continue;
            };
            let Shape::Parameter(parameter, _) = types.get(subject) else {
                continue;
            };
            let Some(Argument::Type(subject)) =
                checker.generics.argument(owner, arguments, parameter)
            else {
                continue;
            };
            let Some(subject) = terms
                .finish_known(&mut checker.typed.types, subject)
                .map_err(|failure| checker.error(source, failure.message()))?
            else {
                if preview
                    && select
                    && terms
                        .shape(&checker.typed.types, terms.find_root(subject))
                        .is_some()
                {
                    *slot = Self::preview_reference_region(
                        (checker, source, terms),
                        assumptions,
                        left,
                        member,
                        subject,
                        mutable,
                    )?;
                }
                continue;
            };
            let types = &mut checker.typed.types;
            let left = types.intern(Shape::Projection(member, subject, List::EMPTY, List::EMPTY));
            let result = match assumptions.equation_result(types, left) {
                Some(result) => Some(result),
                None if select => self.probe_lifetime_result(checker, source, assumptions, left)?,
                None => None,
            };
            if let Some(result) = result
                && let Shape::Reference(actual, region, _) = checker.typed.types.get(result)
                && mutable == actual
            {
                *slot = Some(region);
            }
        }
        Ok(())
    }

    // For Cloned<I> with I::Item = &'a T, the reference can already
    // identify 'a even while T is unknown. Only carry the region back
    // to the header. The full proof still owns the item equality.
    fn preview_reference_region(
        (checker, source, terms): ProofContext<'_, '_>,
        assumptions: &Assumptions,
        original: TypeId,
        member: DefId,
        subject: Term,
        mutable: bool,
    ) -> Result<Option<Region>> {
        let checkpoint = terms.checkpoint();
        let types = checker.typed.types.checkpoint();
        let revision = checker.type_publication_revision();
        let result = terms.variable(Class::Any);
        let request = DeferredProjection {
            member,
            original,
            depth: 0,
            subject,
            regions: List::EMPTY,
            arguments: Vec::new(),
            result,
            family: None,
        };
        let preview = projections::LocalProjections::preview_projection_shapes(
            (&mut Self::default(), false),
            checker,
            (source, 0),
            terms,
            Some(assumptions),
            vec![request],
        );
        let region = match terms.shape(&checker.typed.types, terms.find_root(result)) {
            Some(Shape::Reference(actual, region, _))
                if mutable == actual && terms.preserves_bindings(&checkpoint) =>
            {
                Some(region)
            }
            _ => None,
        };
        terms.resolve_checkpoint(checkpoint, false);
        if revision == checker.type_publication_revision() {
            checker.typed.types.rewind(types);
        }
        Ok(if preview? { region } else { None })
    }

    fn probe_lifetime_result(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        assumptions: &Assumptions,
        projection: TypeId,
    ) -> Result<Option<TypeId>> {
        let requirements = self.requirements.len();
        let equalities = self.equalities.len();
        let conditions = self.checkpoint_conditions();
        let mode = self.witness_mode;
        if conditions.is_some() {
            self.suspend_condition_capture()?;
        }
        let result = self.select_constraint_result(
            checker,
            source,
            assumptions,
            projection,
            (0, constraints::Normalization::RequiredProjection),
        );
        self.requirements.truncate(requirements);
        self.equalities.truncate(equalities);
        self.finish_condition_candidate(conditions, false)?;
        self.restore_witnesses(None);
        self.witness_mode = mode;
        result
    }

    pub(in crate::names::types) fn infer_associated_parameters(
        &mut self,
        (checker, source, terms): ProofContext<'_, '_>,
        assumptions: &Assumptions,
        owner: DefId,
        lifetimes: &[Region],
        arguments: &[Argument],
        proved: &mut Vec<u32>,
    ) -> Result<Option<bool>> {
        self.deduce_associated_parameters(
            (checker, source, terms),
            assumptions,
            owner,
            lifetimes,
            arguments,
            Some(proved),
        )
        .map(Conditions::status)
    }

    pub(super) fn match_projected_header(
        &mut self,
        (checker, source, terms): ProofContext<'_, '_>,
        inputs: super::HeaderInputs<'_>,
        origin: Option<GoalOrigin>,
        applied: super::HeaderMatch,
        projections: Vec<DeferredProjection>,
        deferred: Option<&mut Vec<DeferredProjection>>,
    ) -> Result<std::result::Result<super::HeaderMatch, Failure>> {
        // An open trait argument can delay matching a header such as
        // Read<I, (O, I::Part)> for Taken<F, I, O>. The receiver may
        // already fix I, in which case the projection still requires
        // I to implement its declaring trait.
        if matches!(origin, Some(GoalOrigin::MethodProbe))
            && let Some(assumptions) = inputs.assumptions
        {
            for projection in &projections {
                if projection.depth == 0
                    && projection.regions == List::EMPTY
                    && projection.arguments.is_empty()
                    && projection.family.is_none()
                    && let Some(ty) = terms.find_root(projection.subject).concrete()
                    && matches!(checker.typed.types.get(ty), Shape::Primitive(_))
                {
                    let required = Goal {
                        definition: checker.typed.types.declaring_trait(projection.member),
                        subject: ty.into(),
                        lifetimes: List::EMPTY,
                        arguments: Vec::new(),
                        assumption_only: false,
                        origin: None,
                    };
                    if self
                        .check_premise(checker, source, terms, assumptions, &required)?
                        .is_none()
                    {
                        return Ok(Err(Failure::Mismatch));
                    }
                }
            }
        }
        // A projection in the self type can depend on a parameter fixed
        // by another equality. For example, in C::Value where C: Sink<U>
        // and F: Transform<T, Output = U>, match F and T first, then infer
        // U before looking up the Sink application. The selected candidate
        // still has to establish all its premises.
        if let Some((owner, assumptions)) = inputs.owner.zip(inputs.assumptions)
            && checker
                .typed
                .traits
                .inferred_impl_parameters
                .as_ref()
                .is_some_and(|plans| plans.contains_key(&owner))
            && applied.arguments.iter().any(
                |arg| matches!(*arg, Argument::Type(t) if terms.find_root(t).concrete().is_none()),
            )
        {
            let checkpoint = terms.checkpoint();
            let preview = Self::default().preview_associated_parameters(
                (checker, source, terms),
                assumptions,
                owner,
                &applied.lifetimes,
                &applied.arguments,
            );
            terms.resolve_checkpoint(checkpoint, matches!(preview, Ok(Some(true))));
            preview?;
        }
        self.match_header_projections(
            (checker, source, terms),
            inputs.assumptions.unwrap_or(&Assumptions::default()),
            projections,
            inputs.mode == super::HeaderMode::OpenDeref,
            deferred,
        )
        .map(|result| result.map(|()| applied))
    }

    pub(super) fn check_implementation_conditions(
        &mut self,
        (checker, source, terms): ProofContext<'_, '_>,
        assumptions: &Assumptions,
        (goal, owner, commit): (&Goal, DefId, bool),
        (input, header): (super::HeaderInputs<'_>, Application),
        (lifetimes, arguments, deferred): (
            &[Region],
            &mut [Argument],
            &mut Vec<DeferredProjection>,
        ),
    ) -> Result<std::result::Result<Conditions, Outcome>> {
        let grouped = commit
            && self.body_condition_mode.is_some()
            && (self.depth == 1
                || self
                    .implementation_conditions
                    .as_ref()
                    .is_some_and(|work| work.in_scope()));
        let site = || {
            (
                owner,
                super::ConditionSite::Implementation {
                    goal,
                    probing: !commit,
                    grouped,
                },
            )
        };
        let mut conditions = self.check_conditions(
            (checker, source, terms),
            assumptions,
            site(),
            lifetimes,
            arguments,
        )?;
        if !deferred.is_empty() && matches!(conditions, Conditions::Complete | Conditions::Pending)
        {
            let mut remaining = Vec::new();
            let pending = std::mem::take(deferred);
            let resolved = self.match_header_projections(
                (checker, source, terms),
                assumptions,
                pending,
                false,
                matches!(conditions, Conditions::Pending).then_some(&mut remaining),
            )?;
            match resolved {
                Ok(()) if matches!(conditions, Conditions::Pending) && remaining.is_empty() => {
                    conditions = self.check_conditions(
                        (checker, source, terms),
                        assumptions,
                        site(),
                        lifetimes,
                        arguments,
                    )?;
                }
                Ok(()) => {
                    if commit
                        && matches!(conditions, Conditions::Pending)
                        && !remaining.is_empty()
                        && self.premise_binders == 0
                        && (input.universals == 0 || self.next_witness.is_none())
                        && self
                            .quantified_witnesses
                            .as_ref()
                            .is_none_or(|witnesses| witnesses.depth == 0)
                    {
                        Self::preview_deferred_header_projections(
                            checker,
                            source,
                            terms,
                            assumptions,
                            &remaining,
                        )?;
                    }
                }
                Err(Failure::Unresolved) if input.infers_argument(checker, terms, goal, header) => {
                    return Ok(Err(Outcome::Partial));
                }
                Err(failure) => return Ok(Err(Self::header_outcome(failure))),
            }
            *deferred = remaining;
        }
        Ok(Ok(conditions))
    }

    // A uniquely selected impl whose header projects an argument with open
    // inference variables, such as `From<(A, B)> for Zip<(A::IntoIter, B::IntoIter)>`,
    // can still expose those projected shapes so downstream consumers and
    // numeric fallback see the real inputs while the full proof stays pending.
    fn preview_deferred_header_projections(
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        assumptions: &Assumptions,
        deferred: &[DeferredProjection],
    ) -> Result<()> {
        if !checker.for_lowir
            || checker.inspect_traits
            || deferred
                .iter()
                .any(|request| request.depth != 0 || request.family.is_some())
        {
            return Ok(());
        }
        let checkpoint = terms.checkpoint();
        let types = checker.typed.types.checkpoint();
        let revision = checker.type_publication_revision();
        let projections = deferred
            .iter()
            .map(|request| DeferredProjection {
                member: request.member,
                original: request.original,
                depth: request.depth,
                subject: request.subject,
                regions: request.regions,
                arguments: request.arguments.clone(),
                result: request.result,
                family: None,
            })
            .collect();
        let preview = projections::LocalProjections::preview_projection_shapes(
            (&mut Self::default(), false),
            checker,
            (source, 0),
            terms,
            Some(assumptions),
            projections,
        );
        let bound = if matches!(preview, Ok(true)) {
            deferred.iter().try_fold(false, |escaped, request| {
                if escaped {
                    Ok(true)
                } else {
                    terms.has_free_bound_regions(&checker.typed.types, request.result)
                }
            })
        } else {
            Ok(false)
        };
        let retain = matches!(preview, Ok(true)) && matches!(bound, Ok(false));
        terms.resolve_checkpoint(checkpoint, retain);
        if !retain && revision == checker.type_publication_revision() {
            checker.typed.types.rewind(types);
        }
        bound.map_err(|failure| checker.error(source, failure.message()))?;
        preview.map(|_| ())
    }

    pub(in crate::names::types::declarations::traits) fn preview_associated_parameters(
        &mut self,
        (checker, source, terms): ProofContext<'_, '_>,
        assumptions: &Assumptions,
        owner: DefId,
        lifetimes: &[Region],
        arguments: &[Argument],
    ) -> Result<Option<bool>> {
        self.deduce_associated_parameters(
            (checker, source, terms),
            assumptions,
            owner,
            lifetimes,
            arguments,
            None,
        )
        .map(Conditions::status)
    }

    fn open_opaque_operand(checker: &Checker<'_>, terms: &Terms, ty: Term) -> bool {
        let root = terms.find_root(ty);
        root.concrete().is_none()
            && matches!(
                terms.shape(&checker.typed.types, root),
                Some(Shape::Opaque(..))
            )
    }

    // In an adapter with A: Parse<I, Output=T> and B: Parse<I, Output=T>,
    // the first premise can determine T. A generic opaque B may still need
    // that equality to infer its own arguments. Preview that extra equation
    // without repeating the projections already used for deduction. The
    // complete check still proves both bounds and their region obligations.
    pub(in crate::names::types::declarations::traits) fn infer_forwarded_results(
        (checker, source, terms): ProofContext<'_, '_>,
        assumptions: &Assumptions,
        (owner, lifetimes, arguments): (DefId, &[Region], &[Argument]),
    ) -> Result<()> {
        if !checker.for_lowir
            || checker.inspect_traits
            || !arguments.iter().any(|&arg| match arg {
                Argument::Type(ty) => Self::open_opaque_operand(checker, terms, ty),
                Argument::Const(_) => false,
            })
        {
            return Ok(());
        }
        for index in 0..checker.owner_predicates(owner).len() {
            let (_, Predicate::ProjectionEq(left, right)) = checker.owner_predicates(owner)[index]
            else {
                continue;
            };
            let types = &checker.typed.types;
            if matches!(types.get(right), Shape::Parameter(..))
                && let Shape::Projection(_, subject, List::EMPTY, _) = types.get(left)
                && let Shape::Parameter(parameter, _) = types.get(subject)
                && let Some(Argument::Type(operand)) =
                    checker.generics.argument(owner, arguments, parameter)
                && Self::open_opaque_operand(checker, terms, operand)
                && let Some(plan) = checker
                    .typed
                    .traits
                    .inferred_impl_parameters
                    .as_ref()
                    .and_then(|plans| plans.get(&owner))
                && !plan.contains(&u32::try_from(index)?)
            {
                Self::infer_open_condition_equation(
                    checker,
                    source,
                    terms,
                    assumptions,
                    [left, right],
                    (owner, lifetimes, arguments),
                )?;
            }
        }
        Ok(())
    }

    pub(super) fn deduce_associated_parameters(
        &mut self,
        (checker, source, terms): ProofContext<'_, '_>,
        assumptions: &Assumptions,
        owner: DefId,
        lifetimes: &[Region],
        arguments: &[Argument],
        mut proved: Option<&mut Vec<u32>>,
    ) -> Result<Conditions> {
        let Some(count) = checker
            .typed
            .traits
            .inferred_impl_parameters
            .as_ref()
            .and_then(|plans| plans.get(&owner))
            .map(|plan| plan.len())
        else {
            return Ok(Conditions::Complete);
        };
        let mut projections = Vec::new();
        let mut binders = None;
        let mut pending = false;
        for entry in 0..count {
            let index = checker
                .typed
                .traits
                .inferred_impl_parameters
                .as_ref()
                .ok_or(Missing("inferred impl parameters"))?[&owner][entry];
            let mut env = (Some(owner), lifetimes, arguments);
            let written = checker.owner_predicates(owner)[index as usize].1;
            let predicate = match written {
                Predicate::ForAll(id) => {
                    let clause = checker.typed.quantified(id);
                    env.1 = &[];
                    // A fixed instance supplies a candidate output for inference.
                    // The original predicate still has to hold for every input.
                    clause.static_instance(
                        &mut checker.typed.types,
                        binders.get_or_insert_with(Default::default),
                        lifetimes,
                    )
                }
                predicate => predicate,
            };
            let Predicate::ProjectionEq(left, right) = predicate else {
                let Predicate::Trait(callable) = predicate else {
                    unreachable!()
                };
                let quantified = matches!(written, Predicate::ForAll(_));
                let outcome = self.infer_callable_output(
                    checker,
                    source,
                    terms,
                    assumptions,
                    (callable, env, quantified, proved.is_none()),
                    &mut projections,
                )?;
                if !matches!(outcome, Conditions::Complete) {
                    return Ok(outcome);
                }
                if !quantified && let Some(proved) = &mut proved {
                    proved.push(index);
                }
                continue;
            };
            let left = substitute_condition_type(
                checker,
                source,
                terms,
                left,
                env,
                Some(&mut projections),
            )?;
            if checker.graph.has_source_sysroot()
                && !checker.inspect_traits
                && !checker.typed.types.contains_projection(right)
                && let Some(output) =
                    Self::early_callable_result(checker, source, terms, left, projections.last())?
            {
                let right = substitute_condition_type(checker, source, terms, right, env, None)?;
                match terms.relate(
                    &checker.typed.types,
                    output,
                    right,
                    Relation::TraitEqual,
                    true,
                ) {
                    Ok(()) => {}
                    Err(Failure::Budget) => {
                        return Err(checker.error(source, Failure::Budget.message()));
                    }
                    Err(Failure::Unresolved) => return Ok(Conditions::Pending),
                    Err(_) => return Ok(Conditions::Rejected(None)),
                }
            }
            let status = self.complete_deduction_projections(
                checker,
                source,
                terms,
                assumptions,
                &mut projections,
                if proved.is_none() {
                    ProjectionDeduction::Preview
                } else {
                    ProjectionDeduction::Parameter
                },
            )?;
            if status != Some(true) {
                return Ok(Conditions::from_status(status));
            }
            let known = terms
                .finish_known(&mut checker.typed.types, left)
                .map_err(|failure| checker.error(source, failure.message()))?;
            // A preview still links the parameter to an open normal form, so
            // `B` in `impl<B, P: Out<Value = B>>` names the caller's `?T` for
            // `P = (?T,)`. The deduction stays pending.
            let open =
                known.is_none() && !has_previewable_result(&checker.typed.types, terms, left);
            if open && proved.is_some() {
                return Ok(Conditions::Pending);
            }
            let left = match known {
                Some(ty) => self
                    .normalize_constraint_type(checker, source, assumptions, ty)?
                    .into(),
                None => left,
            };
            let written_result = right;
            let right = substitute_condition_type(
                checker,
                source,
                terms,
                right,
                env,
                Some(&mut projections),
            )?;
            projections.clear();
            let right = if !checker.typed.types.contains_projection(written_result)
                && let Some(actual) = terms.find_root(right).concrete()
                && checker.typed.types.contains_projection(actual)
            {
                // A result argument fixed by the caller can itself be a
                // projection. Check its value without inferring its inputs.
                self.normalize_constraint_type(checker, source, assumptions, actual)?
                    .into()
            } else {
                right
            };
            // Written result-side projections still owe the complete
            // equality after the inferred arguments have settled.
            match terms.relate(
                &checker.typed.types,
                left,
                right,
                Relation::TraitEqual,
                true,
            ) {
                Ok(()) => {}
                Err(Failure::Budget) => {
                    return Err(checker.error(source, Failure::Budget.message()));
                }
                Err(Failure::Unresolved) => return Ok(Conditions::Pending),
                Err(_) => return Ok(Conditions::Rejected(None)),
            }
            // A caller may already have supplied the right side, as in
            // P: Parser<I, Error = E> with E fixed by the return type.
            // Retain that deduction. If both sides are still open, keep
            // matching later equations against their shared argument.
            pending |= open && !has_previewable_result(&checker.typed.types, terms, left);
        }
        Ok(if pending {
            Conditions::Pending
        } else {
            Conditions::Complete
        })
    }

    fn early_callable_result(
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        result: Term,
        projection: Option<&DeferredProjection>,
    ) -> Result<Option<Term>> {
        use crate::names::source_bindings::Role;

        let Some(projection) = projection.filter(|projection| {
            projection.result == result
                && projection.depth == 0
                && projection.family.is_none()
                && projection.regions == List::EMPTY
                && checker.graph.role(Role::FnOnceOutput) == Some(projection.member)
        }) else {
            return Ok(None);
        };
        let types = &checker.typed.types;
        let signature = match terms.shape(types, terms.find_root(projection.subject)) {
            Some(Shape::Closure(_, signature, ..) | Shape::Item(_, signature, ..)) => signature,
            // Borrowing the same closure in multiple calls shares its
            // output variables. The eventual proof checks that it can
            // actually be called through this reference.
            Some(Shape::Reference(_, _, referent)) => {
                let Some(Shape::Closure(_, signature, ..)) =
                    terms.shape(types, terms.find_root(referent))
                else {
                    return Ok(None);
                };
                signature
            }
            _ => return Ok(None),
        };
        let Some(Shape::Function { result, .. }) = terms.shape(types, terms.find_root(signature))
        else {
            return Ok(None);
        };
        if terms.find_root(result).concrete().is_some() {
            return Ok(None);
        }
        // A caller can constrain a result that is independent of the
        // callable's bound inputs, even when those inputs are quantified.
        // The full FnOnce proof checks the binder and all its premises.
        let captures_binder = terms
            .has_free_bound_regions(types, result)
            .map_err(|failure| checker.error(source, failure.message()))?;
        if !captures_binder {
            return Ok(Some(result));
        }
        // An open nominal result may borrow the closure's environment.
        // Move those outer regions out of the signature's frame. A region
        // owned by the call itself cannot escape in this deduction.
        let root = terms.find_root(result);
        let Some(Shape::Aggregate(def, index, regions, arguments)) = terms.shape(types, root)
        else {
            return Ok(None);
        };
        let mut outer = types.region_lists.get(regions).to_vec();
        for region in &mut outer {
            if let Region::Bound { depth, .. } = region {
                let Some(decremented) = depth.checked_sub(1) else {
                    return Ok(None);
                };
                *depth = decremented;
            }
        }
        let arguments = terms.item_arguments(types, root, arguments).to_vec();
        for argument in &arguments {
            if let Argument::Type(child) = *argument
                && terms
                    .has_free_bound_regions(types, child)
                    .map_err(|failure| checker.error(source, failure.message()))?
            {
                return Ok(None);
            }
        }
        let regions = checker.typed.types.region_lists.intern(&outer);
        Ok(Some(terms.defer_nominal(def, index, regions, &arguments)))
    }

    fn infer_callable_output(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        assumptions: &Assumptions,
        (application, env, quantified, preview): CallableOutputInputs<'_>,
        projections: &mut Vec<DeferredProjection>,
    ) -> Result<Conditions> {
        let [Argument::Type(signature)] = checker.typed.types.arguments.get(application.arguments)
        else {
            unreachable!();
        };
        let signature = substitute_condition_type(
            checker,
            source,
            terms,
            signature.resolved_type()?,
            env,
            Some(projections),
        )?;
        let subject = substitute_condition_type(
            checker,
            source,
            terms,
            application.subject,
            env,
            Some(projections),
        )?;
        let mut waiting = Vec::new();
        let status = self.complete_deduction_projections(
            checker,
            source,
            terms,
            assumptions,
            projections,
            ProjectionDeduction::BeforeCallableMatch(&mut waiting),
        )?;
        if status != Some(true) {
            return Ok(Conditions::from_status(status));
        }
        let signature = terms.root(signature);
        let Some(Shape::Function {
            binders,
            parameters,
            ..
        }) = terms.shape(&checker.typed.types, signature)
        else {
            unreachable!();
        };
        if preview
            && !quantified
            && waiting.is_empty()
            && Self::preview_open_callback(checker, source, terms, subject, signature)?
        {
            return Ok(Conditions::Complete);
        }
        let graph = checker.graph;
        let types = &mut checker.typed.types;
        for index in 0..terms.list_len(types, signature, parameters) {
            let input = terms.list_child(types, signature, parameters, index);
            if terms
                .finish_known(types, input)
                .map_err(|failure| graph.type_diagnostic(source, failure.message()))?
                .is_none()
            {
                return Ok(Conditions::Pending);
            }
        }
        let goal = Goal {
            definition: application.definition,
            subject,
            lifetimes: List::EMPTY,
            arguments: vec![Argument::Type(signature)],
            assumption_only: false,
            origin: None,
        };
        // Match the checked input types before using the output. A function
        // item may still have parameters that those input types can settle.
        // Its declaration's own obligations stay with the item use.
        let prior_mismatch = std::mem::take(&mut self.callable_lifetime_mismatch);
        let status = self.check_premise(checker, source, terms, assumptions, &goal)?;
        let lifetime = self.callable_lifetime_mismatch;
        self.callable_lifetime_mismatch |= prior_mismatch;
        if (quantified || binders != 0)
            && status.is_none()
            && let Some(Shape::Closure(closure, ..)) =
                terms.shape(&checker.typed.types, terms.find_root(subject))
        {
            return Ok(Conditions::RejectedClosure { closure, lifetime });
        }
        if status != Some(true) || waiting.is_empty() {
            return Ok(Conditions::from_status(status));
        }
        // Matching the callable can determine a parameter in a direct
        // output position. Its other occurrences under projections still
        // owe the selection and equality checks.
        self.complete_deduction_projections(
            checker,
            source,
            terms,
            assumptions,
            &mut waiting,
            ProjectionDeduction::AfterCallableMatch,
        )
        .map(Conditions::from_status)
    }

    fn complete_deduction_projections(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        assumptions: &Assumptions,
        projections: &mut Vec<DeferredProjection>,
        mut deduction: ProjectionDeduction<'_>,
    ) -> Result<Option<bool>> {
        let mut substitute = regions::substitute::Substituter::default();
        for request in projections.drain(..) {
            let goal = Goal {
                definition: checker.typed.types.declaring_trait(request.member),
                subject: request.subject,
                lifetimes: request.regions,
                arguments: request.arguments,
                assumption_only: false,
                origin: None,
            };
            let Some(application) = goal
                .resolve(&mut checker.typed.types, terms)
                .map_err(|failure| checker.error(source, failure.message()))?
            else {
                if matches!(deduction, ProjectionDeduction::Preview)
                    && request.depth == 0
                    && request.family.is_none()
                    && request.regions == List::EMPTY
                    && checker
                        .graph
                        .role(crate::names::source_bindings::Role::FnOnceOutput)
                        == Some(request.member)
                    && let [Argument::Type(inputs)] = goal.arguments.as_slice()
                    && let Some(output) = self.preview_call_output(
                        checker,
                        source,
                        terms,
                        assumptions,
                        goal.subject,
                        *inputs,
                    )?
                {
                    match terms.relate(
                        &checker.typed.types,
                        request.result,
                        output,
                        Relation::TraitEqual,
                        true,
                    ) {
                        Ok(()) => continue,
                        Err(Failure::Budget) => {
                            return Err(checker.error(source, Failure::Budget.message()));
                        }
                        Err(Failure::Unresolved) => return Ok(Some(false)),
                        Err(_) => return Ok(None),
                    }
                }
                if let ProjectionDeduction::BeforeCallableMatch(waiting) = &mut deduction {
                    waiting.push(DeferredProjection {
                        arguments: goal.arguments,
                        ..request
                    });
                    continue;
                }
                if matches!(
                    deduction,
                    ProjectionDeduction::Parameter
                        | ProjectionDeduction::Preview
                        | ProjectionDeduction::Premise(_)
                ) && Self::preview_deferred_deduction(
                    checker,
                    source,
                    terms,
                    assumptions,
                    DeferredProjection {
                        arguments: goal.arguments,
                        ..request
                    },
                )? {
                    if let ProjectionDeduction::Premise(complete) = &mut deduction {
                        **complete = false;
                    }
                    continue;
                }
                return Ok(Some(false));
            };
            let family = if let Some(family) = request.family.as_deref() {
                let Some(family) = family
                    .resolve(&mut checker.typed.types, terms)
                    .map_err(|failure| checker.error(source, failure.message()))?
                else {
                    if let ProjectionDeduction::BeforeCallableMatch(waiting) = &mut deduction {
                        waiting.push(DeferredProjection {
                            arguments: goal.arguments,
                            ..request
                        });
                        continue;
                    }
                    return Ok(Some(false));
                };
                Some(family)
            } else {
                None
            };
            let applied_family =
                family.map(|family| checker.family_projection(request.member, application, family));
            let nested = request.depth != 0
                && applied_family.map_or_else(
                    || application.has_regions(&checker.typed.types),
                    |ty| checker.typed.types.has_regions(ty),
                );
            let outer = if !nested {
                Some(application)
            } else if family.is_some() {
                // Preserve the application in the callable binder. A later
                // scoped proof owns any captures on the family inputs.
                None
            } else if !matches!(
                deduction,
                ProjectionDeduction::Premise(_)
                    | ProjectionDeduction::Parameter
                    | ProjectionDeduction::Preview
            ) {
                super::super::super::generics::rebase_callable_goal(
                    &mut checker.typed.types,
                    &mut substitute,
                    application,
                    request.depth,
                )
            } else {
                None
            };
            let request_depth = request.depth;
            let request_result = request.result;
            let ty = if let Some(outer) = outer {
                let (ty, assumed) = match self.complete_outer_deduction(
                    (checker, source, terms),
                    assumptions,
                    (
                        DeferredProjection {
                            arguments: goal.arguments,
                            ..request
                        },
                        application,
                        outer,
                        family,
                    ),
                    matches!(deduction, ProjectionDeduction::Preview),
                )? {
                    OuterDeduction::Resolved { ty, assumed } => (ty, assumed),
                    OuterDeduction::Previewed => continue,
                    OuterDeduction::Deferred => return Ok(Some(false)),
                    OuterDeduction::Missing => return Ok(None),
                };
                // An assumed output is in the caller's frame, also when its
                // application names no region. Its free slots stay outside
                // the premise's binders and the projection's own binders.
                let binders = if assumed {
                    request_depth + self.premise_binders
                } else {
                    request_depth
                };
                if binders != 0 && checker.typed.types.has_regions(ty) {
                    substitute.reset();
                    substitute.rewrite(&mut checker.typed.types, ty, 0, &|region, inner| {
                        match region {
                            Region::Bound { depth, .. } if depth >= inner => {
                                regions::substitute::shift(region, binders)
                            }
                            _ => region,
                        }
                    })
                } else {
                    ty
                }
            } else {
                applied_family.unwrap_or_else(|| {
                    checker
                        .typed
                        .types
                        .intern(application.projection(request.member))
                })
            };
            match terms.relate(
                &checker.typed.types,
                request_result,
                ty.into(),
                Relation::TraitEqual,
                true,
            ) {
                Ok(()) => self.equalities.extend(terms.region_pairs.iter().copied()),
                Err(Failure::Budget) => {
                    return Err(checker.error(source, Failure::Budget.message()));
                }
                Err(Failure::Unresolved) => return Ok(Some(false)),
                Err(_) => return Ok(None),
            }
        }
        Ok(Some(true))
    }

    fn complete_outer_deduction(
        &mut self,
        (checker, source, terms): ProofContext<'_, '_>,
        assumptions: &Assumptions,
        (mut request, application, outer, family): (
            DeferredProjection,
            Application,
            Application,
            Option<(List, List)>,
        ),
        preview: bool,
    ) -> Result<OuterDeduction> {
        let async_closure = checker.async_closure_projection(request.member, outer);
        if async_closure || checker.source_builtin_output(request.member, outer.subject) {
            let outer = if outer.contains_projection(&checker.typed.types) {
                self.normalize_application(checker, source, assumptions, outer)?
            } else {
                outer
            };
            let output = if async_closure {
                self.async_closure_result(
                    (checker, source, terms),
                    assumptions,
                    request.member,
                    outer,
                    family.map_or(List::EMPTY, |family| family.0),
                )?
            } else {
                // Callable proof also supplies the output for this
                // concrete closure, item, or function pointer.
                self.project_call_output(checker, source, terms, assumptions, outer)?
            };
            return Ok(
                output.map_or(OuterDeduction::Missing, |ty| OuterDeduction::Resolved {
                    ty,
                    assumed: false,
                }),
            );
        }
        let goal = if outer == application {
            Goal {
                definition: checker.typed.types.declaring_trait(request.member),
                subject: request.subject,
                lifetimes: request.regions,
                arguments: std::mem::take(&mut request.arguments),
                assumption_only: false,
                origin: None,
            }
        } else {
            Goal::from_application(&checker.typed.types, outer)
        };
        let outcome = self.select_key(checker, source, terms, assumptions, &goal, Some(outer))?;
        let evidence = match outcome {
            Outcome::Proven(evidence) => evidence,
            Outcome::Missing => return Ok(OuterDeduction::Missing),
            Outcome::Partial | Outcome::Deferred => {
                if outer == application {
                    request.arguments = goal.arguments;
                }
                if preview
                    && Self::preview_deferred_deduction(
                        checker,
                        source,
                        terms,
                        assumptions,
                        request,
                    )?
                {
                    return Ok(OuterDeduction::Previewed);
                }
                return Ok(OuterDeduction::Deferred);
            }
        };
        let assumed = matches!(evidence, Evidence::Assumed(_));
        let mut output = Self::result_from_evidence(
            checker,
            source,
            assumptions,
            request.member,
            evidence,
            family,
        )?;
        if (assumed || checker.for_lowir)
            && let Some(ty) = output
            && checker.typed.types.contains_projection(ty)
        {
            output = Some(self.normalize_constraint_type(checker, source, assumptions, ty)?);
        }
        Ok(
            output.map_or(OuterDeduction::Missing, |ty| OuterDeduction::Resolved {
                ty,
                assumed,
            }),
        )
    }

    fn preview_deferred_deduction(
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        assumptions: &Assumptions,
        request: DeferredProjection,
    ) -> Result<bool> {
        if !checker.for_lowir || checker.inspect_traits {
            return Ok(false);
        }
        projections::LocalProjections::preview_projection_shapes(
            (&mut Self::default(), false),
            checker,
            (source, request.depth),
            terms,
            Some(assumptions),
            vec![request],
        )
    }

    pub(super) fn result_from_evidence(
        checker: &mut Checker<'_>,
        source: Site,
        assumptions: &Assumptions,
        member: DefId,
        evidence: Evidence,
        family: Option<(List, List)>,
    ) -> Result<Option<TypeId>> {
        match evidence {
            Evidence::Assumed(parent) => {
                let projection = checker.family_projection(
                    member,
                    parent,
                    family.unwrap_or((List::EMPTY, List::EMPTY)),
                );
                let result = assumptions.equation_result(&checker.typed.types, projection);
                // Selection can use an exact opaque application's public
                // bounds without adding them to the caller's assumptions.
                let result = match result {
                    Some(result) => result,
                    None => assumptions
                        .opaque_projection_equation(checker, source, projection, parent.subject, 0)?
                        .unwrap_or(projection),
                };
                Ok(Some(result))
            }
            Evidence::Implemented {
                implementation,
                arguments,
                lifetimes,
            } => {
                if let Some(family) = family {
                    let inputs = checker
                        .typed
                        .types
                        .arguments
                        .with_family(List::EMPTY, family);
                    return checker
                        .instantiate_selected_family(
                            source,
                            member,
                            (implementation.owner, arguments, lifetimes),
                            inputs,
                        )
                        .map(Some);
                }
                checker
                    .selected_associated_result(
                        source,
                        member,
                        implementation.owner,
                        arguments,
                        lifetimes,
                    )
                    .map(Some)
            }
            Evidence::Builtin => Ok(None),
            Evidence::BuiltinOperator(result) => Ok(Some(result)),
            Evidence::BuiltinIterator { item, cursor } => {
                Ok(checker.builtin_iteration_member(member, item, cursor))
            }
        }
    }
}

enum OuterDeduction {
    Resolved { ty: TypeId, assumed: bool },
    Previewed,
    Deferred,
    Missing,
}
