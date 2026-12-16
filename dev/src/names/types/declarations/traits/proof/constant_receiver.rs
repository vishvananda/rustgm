use super::{
    Application, Checker, ConstantReceiverScope, DefId, Failure, Goal, GoalOrigin, Implementation,
    List, Missing, Predicate, Region, RegionOrigin, RegionUnit, Relation, Result, Shape, Site,
    Terms, TraitProof, TypeId, Types, WitnessMode, regions, replace_region,
};

impl TraitProof {
    pub(in crate::names::types) fn retain_const_argument_scopes(
        &mut self,
        checker: &mut Checker<'_>,
        site: Site,
        goal: &Goal,
        unit: &mut RegionUnit,
        resumed: bool,
    ) -> Result<()> {
        let start = unit.next;
        let Some(end) = self.next_witness.filter(|end| *end > start) else {
            return Ok(());
        };
        let nominal = match self.constant_receiver {
            Some(ConstantReceiverScope::ClosedNominal(ty)) => Some(ty),
            Some(_) => return Ok(()),
            None => None,
        };
        if self.alias_equalities != 0
            || self.equalities.is_empty()
            || self.requirements.iter().any(|&requirement| {
                !matches!(requirement, Predicate::WellFormed(ty) if nominal.is_some() && Some(ty) == goal.subject.concrete())
            })
        {
            return Ok(());
        }
        let types = &checker.typed.types;
        let quantified = !resumed
            && checker.nested_header_const_argument()
            && goal.arguments.is_empty()
            && goal.lifetimes != List::EMPTY
            && goal
                .subject
                .concrete()
                .is_some_and(|ty| !types.has_regions(ty))
            && types
                .region_lists
                .get(goal.lifetimes)
                .iter()
                .all(|&r| r == Region::Static)
            && self.equalities.iter().all(|&(left, right)| {
                left == Region::Static
                    && matches!(right, Region::Pending(slot) if start <= slot && slot < end)
            });
        if !resumed && !quantified && nominal.is_none() {
            return Ok(());
        }
        let width = end.get() - start.get();
        let scopes = if nominal.is_some() { 3 } else { 2 };
        if end.get() as usize + width as usize * scopes > regions::LIMIT {
            return Err(checker.error(site, "region contract work budget exhausted"));
        }
        if quantified {
            checker.note_nested_header_const_argument();
        }
        let origin = if quantified {
            RegionOrigin::QuantifiedProof
        } else {
            RegionOrigin::Inference
        };
        self.publish_witness_facts(site, unit, &mut checker.typed.regions, origin);

        // Declaration formation and value use each retain the complete
        // header comparison. Rebase its local slots while keeping caller
        // captures unchanged, without rerunning candidate selection.
        let equations = self.equalities.len();
        for source in [unit.root, site] {
            let base = unit.next;
            for _ in 0..width {
                unit.fresh(&mut checker.typed.regions, source, RegionOrigin::Inference);
            }
            if let Some(nominal) = nominal {
                super::constants::open_constant_nominal_receiver(
                    &mut checker.typed.types,
                    nominal,
                    base,
                )?;
            }
            let rebase = |region| match region {
                Region::Pending(slot) if start <= slot && slot < end => base
                    .checked_add(slot.get() - start.get())
                    .map(Region::Pending)
                    .ok_or(Missing("rebased constant lifetime")),
                other => Ok(other),
            };
            let first = self.equalities.len();
            self.equalities.extend_from_within(..equations);
            for (left, right) in &mut self.equalities[first..] {
                (*left, *right) = (rebase(*left)?, rebase(*right)?);
            }
        }
        if quantified {
            self.equalities.drain(..equations);
        }
        if let Some(nominal) = nominal {
            checker.queue_scoped_constant_nominal(nominal, unit.next)?;
        }
        Ok(())
    }

    pub(super) fn prepare_constant_receiver(
        &mut self,
        checker: &mut Checker<'_>,
        site: Site,
        terms: &mut Terms,
        goal: &Goal,
        implementation: Implementation,
    ) -> Result<()> {
        let Some((member, referent)) = self
            .constant_request
            .filter(|_| matches!(goal.origin, Some(GoalOrigin::EarlyConstant)))
        else {
            return Ok(());
        };
        let Some(base) = self.next_witness.filter(|_| checker.inspect_traits) else {
            return Ok(());
        };
        let types = &checker.typed.types;
        let receiver = implementation.application.subject;
        let actual = terms.root(goal.subject);
        if let Some(subject) = actual.concrete() {
            if self.prepare_shorthand_constant_receiver(
                checker,
                site,
                member,
                goal,
                implementation,
                subject,
            )? {
                return Ok(());
            }
            return self.prepare_closed_constant_result(
                checker,
                site,
                (member, referent),
                goal,
                implementation,
                subject,
            );
        }
        if self.witness_mode != WitnessMode::Fresh
            || implementation.universals == 0
            || !checker.generics.range(implementation.owner).is_empty()
            || !goal.arguments.is_empty()
            || !matches!(terms.shape(types, actual), Some(Shape::Aggregate(..)))
            || !types.has_regions(receiver)
            || types.has_parameters(receiver)
            || types.contains_projection(receiver)
        {
            return Ok(());
        }
        let declared = checker.require_associated_constant_type(member, site)?;
        let types = &checker.typed.types;
        let Shape::Projection(output, _, _, List::EMPTY) = types.get(declared) else {
            return Ok(());
        };
        if !types.is_formal_projection_at(output, declared, 0)? {
            return Ok(());
        }

        let checkpoint = terms.checkpoint();
        let types = checker.typed.types.checkpoint();
        let lifetimes = (0..implementation.universals)
            .map(|_| self.witness_region(checker, site))
            .collect::<Result<Vec<_>>>()?;
        let subject =
            self.rebase_projection_subject(&mut checker.typed.types, receiver, &lifetimes);
        let matched = terms.relate(
            &checker.typed.types,
            subject.into(),
            actual,
            Relation::TraitEqual,
            true,
        );
        terms.resolve_checkpoint(checkpoint, matched.is_ok());
        if let Err(failure) = matched {
            checker.typed.types.rewind(types);
            self.next_witness = Some(base);
            return if matches!(failure, Failure::Budget) {
                Err(checker.error(site, failure.message()))
            } else {
                Ok(())
            };
        }
        // Only the committing candidate can supply the inferred receiver.
        // The applied declaration uses that receiver. The ordinary header
        // match still opens independent slots and checks every premise.
        checker.typed.types.intern(Shape::Projection(
            output,
            subject,
            goal.lifetimes,
            List::EMPTY,
        ));
        self.constant_receiver = self.next_witness.map(ConstantReceiverScope::Inferred);
        Ok(())
    }

    fn prepare_shorthand_constant_receiver(
        &mut self,
        checker: &mut Checker<'_>,
        site: Site,
        member: DefId,
        goal: &Goal,
        implementation: Implementation,
        subject: TypeId,
    ) -> Result<bool> {
        let receiver = implementation.application.subject;
        if checker.header_readiness.is_none()
            || self.witness_mode != WitnessMode::Fresh
            || !goal.arguments.is_empty()
            || implementation.application.arguments != List::EMPTY
            || !checker.generics.range(implementation.owner).is_empty()
            || !checker.owner_predicates(implementation.owner).is_empty()
        {
            return Ok(false);
        }
        let types = &checker.typed.types;
        let Shape::Aggregate(def, _, regions, List::EMPTY) = types.get(subject) else {
            return Ok(false);
        };
        let Shape::Aggregate(formal, _, receiver_regions, List::EMPTY) = types.get(receiver) else {
            return Ok(false);
        };
        let actual = types.region_lists.get(regions);
        if def != formal
            || actual.is_empty()
            || actual.iter().any(|&r| r != Region::Static)
            || !types
                .region_lists
                .get(receiver_regions)
                .iter()
                .any(|r| matches!(r, Region::Bound { depth: 0, .. }))
        {
            return Ok(false);
        }
        let trait_regions = types.region_lists.get(goal.lifetimes);
        let Some(&Region::Pending(first)) = trait_regions.first() else {
            return Ok(false);
        };
        let next = self.next_witness.ok_or(Missing("next witness index"))?;
        if trait_regions
            .iter()
            .any(|&r| !matches!(r, Region::Pending(id) if id < next))
        {
            return Ok(false);
        }
        let formals = types.region_lists.get(implementation.application.lifetimes);
        let direct = formals.len() == trait_regions.len()
            && formals.len() == implementation.universals as usize
            && regions::substitute::is_identity(formals)
            && trait_regions
                .iter()
                .copied()
                .eq(Region::pending_between(first, next).take(trait_regions.len()));
        let captured = if direct {
            None
        } else {
            let Some(lifetimes) = Self::projection_header_lifetimes(types, implementation, goal)
            else {
                return Ok(false);
            };
            Some(lifetimes)
        };
        let declared = checker.require_associated_constant_type(member, site)?;
        let types = &mut checker.typed.types;
        if types.has_regions(declared)
            || types.has_parameters(declared)
            || types.contains_projection(declared)
        {
            return Ok(false);
        }
        if let Some(lifetimes) = captured {
            self.rebase_projection_subject(types, receiver, &lifetimes);
        } else {
            super::constants::open_constant_nominal_receiver(types, receiver, first)?;
        }
        self.constant_receiver = Some(ConstantReceiverScope::ClosedNominal(receiver));
        Ok(true)
    }

    fn prepare_closed_constant_result(
        &mut self,
        checker: &mut Checker<'_>,
        site: Site,
        (member, referent): (DefId, Option<TypeId>),
        goal: &Goal,
        implementation: Implementation,
        subject: TypeId,
    ) -> Result<()> {
        let header = implementation.application;
        let application = Application {
            subject,
            lifetimes: goal.lifetimes,
            ..header
        };
        if self.witness_mode != WitnessMode::Fresh
            || checker.status.aggregate_properties_ready
            || implementation.universals == 0
            || goal.lifetimes == List::EMPTY
            || !goal.arguments.is_empty()
            || header.arguments != List::EMPTY
            || !checker.generics.range(implementation.owner).is_empty()
            || !checker.owner_predicates(implementation.owner).is_empty()
            || !matches_closed_constant_receiver(&checker.typed.types, application, implementation)
        {
            return Ok(());
        }
        if let Some(referent) = referent {
            // The committing candidate has established the closed inputs.
            // A field read can now complete the referent's declarations.
            if checker.require_const_referent_fields(site, referent)? {
                self.constant_receiver = Some(ConstantReceiverScope::Reference(referent));
            }
            return Ok(());
        }
        let declared = checker.require_associated_constant_type(member, site)?;
        let types = &checker.typed.types;
        let Shape::Projection(output, formal, _, List::EMPTY) = types.get(declared) else {
            return Ok(());
        };
        if !types.is_formal_projection_at(output, declared, 0)?
            || !checker.has_written_result_bounds(output)
        {
            return Ok(());
        }
        let Some(definition) = checker
            .typed
            .traits
            .results()?
            .find_definition(implementation.owner, output)
        else {
            return Ok(());
        };
        let ready = checker.typed.definitions[definition.index()].is_some();
        let header_retained = checker
            .typed
            .traits
            .constants()?
            .has_scoped_value(implementation.owner, member);
        let types = &mut checker.typed.types;
        types.intern(Shape::Projection(
            output,
            formal,
            application.lifetimes,
            List::EMPTY,
        ));
        types.intern(Shape::Projection(
            output,
            application.subject,
            application.lifetimes,
            List::EMPTY,
        ));
        // The receiver test already establishes this lifetime-only shape.
        // The declaration opens its slots here. Selection checks the header
        // with its own slots after the result is formed.
        let mut inline = [Region::Static; 4];
        let mut overflow;
        let lifetime_count = implementation.universals as usize;
        let lifetimes = if let Some(slots) = inline.get_mut(..lifetime_count) {
            slots
        } else {
            overflow = vec![Region::Static; lifetime_count];
            &mut overflow
        };
        for lifetime in lifetimes.iter_mut() {
            *lifetime = self.witness_region(checker, site)?;
        }
        self.rebase_projection_subject(&mut checker.typed.types, header.subject, lifetimes);
        if ready {
            let types = &checker.typed.types;
            let Shape::Aggregate(_, _, receiver_lifetimes, _) = types.get(header.subject) else {
                unreachable!();
            };
            // A ready declaration retains its edges to the closed
            // application in header order, including repeated occurrences.
            let written = types
                .region_lists
                .get(receiver_lifetimes)
                .iter()
                .chain(types.region_lists.get(header.lifetimes));
            for &formal in written {
                let opened = replace_region(formal, lifetimes);
                if opened != Region::Static {
                    self.equalities.push((Region::Static, opened));
                }
            }
        } else {
            checker.retain_const_argument_quantifiers(site, lifetimes);
        }
        if header_retained {
            let types = &mut checker.typed.types;
            let formals = types.region_lists.get(header.lifetimes);
            let opened: Vec<_> = formals
                .iter()
                .map(|&formal| replace_region(formal, lifetimes))
                .collect();
            let regions = types.region_lists.intern(&opened);
            checker.queue_scoped_constant_projection(output, formal, regions)?;
        }
        let template = checker.complete_selected_type(site, definition)?;
        let scratch = self.projection_regions.get_or_insert_with(Box::default);
        let result = scratch.nominal(&mut checker.typed.types, template, lifetimes);
        scratch.reset();
        let closed = scratch.rewrite(&mut checker.typed.types, result, 0, &|r, _| {
            if lifetimes.contains(&r) {
                Region::Static
            } else {
                r
            }
        });
        if !header_retained
            && let Shape::Aggregate(_, nominal, ..) = checker.typed.types.get(closed)
        {
            checker.require_nominal_fields(nominal, site)?;
            checker.retain_static_constant_references(nominal);
        }
        self.constant_receiver = if ready {
            Some(ConstantReceiverScope::Ready {
                follows_initializer: header_retained,
            })
        } else {
            self.next_witness.map(ConstantReceiverScope::Declaration)
        };
        Ok(())
    }
}

fn matches_closed_constant_receiver(
    types: &Types,
    actual: Application,
    implementation: Implementation,
) -> bool {
    let header = implementation.application;
    let Shape::Aggregate(a, _, ar, List::EMPTY) = types.get(actual.subject) else {
        return false;
    };
    let Shape::Aggregate(b, _, br, List::EMPTY) = types.get(header.subject) else {
        return false;
    };
    let matches = |actual, formal| {
        let actual = types.region_lists.get(actual);
        let formal = types.region_lists.get(formal);
        actual.len() == formal.len() && actual.iter().all(|&region| region == Region::Static)
            && formal.iter().all(|&region| region == Region::Static
                || matches!(region, Region::Bound { depth: 0, index } if index < implementation.universals))
    };
    a == b && matches(ar, br) && matches(actual.lifetimes, header.lifetimes)
}
