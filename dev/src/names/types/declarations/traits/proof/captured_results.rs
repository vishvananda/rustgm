use super::{
    Application, Assumptions, Checker, DefId, List, Predicate, Region, Result, Shape, Site, Term,
    TypeEnvironment, TypeId, regions,
};
use regions::quantified::{Clause, Instantiation};

struct CapturedResult {
    member: DefId,
    owner: Application,
    output: DefId,
    requirement: Application,
    right: TypeId,
    slots: Instantiation,
}

impl CapturedResult {
    fn find(checker: &Checker<'_>, assumptions: &Assumptions, projection: TypeId) -> Option<Self> {
        let crate_data = &checker.typed;
        let types = &crate_data.types;
        if !matches!(types.get(projection), Shape::Projection(..)) || assumptions.has_equations() {
            return None;
        }
        let (output, required) = checker.projection_goal(projection);
        let owner_projection = required.subject;
        if required.arguments != List::EMPTY
            || !matches!(types.get(owner_projection), Shape::Projection(..))
            || checker.family(output).is_some()
        {
            return None;
        }
        let (member, owner) = checker.projection_goal(owner_projection);
        let lifetimes = types.region_lists.get(owner.lifetimes);
        if checker.family(member).is_some()
            || !assumptions.contains(owner)
            || !lifetimes
                .iter()
                .any(|r| matches!(r, Region::Bound { depth: 0, .. }))
            || types.has_regions(owner.subject)
            || owner.arguments != List::EMPTY
        {
            return None;
        }
        let results = crate_data.traits.results.as_ref()?;
        if !results.where_contract(member).is_empty() {
            return None;
        }
        let mut premise = None;
        let mut equation = None;
        for &(_, predicate) in results.written_contract(member) {
            match predicate {
                Predicate::ForAll(id) => {
                    let clause = crate_data.quantified(id);
                    match clause.predicate {
                        Predicate::Trait(goal) if premise.is_none() => {
                            premise = Some((clause.regions, goal));
                        }
                        Predicate::ProjectionEq(left, right) if equation.is_none() => {
                            equation = Some((clause.regions, left, right));
                        }
                        _ => return None,
                    }
                }
                Predicate::Capability(..) => {}
                _ => return None,
            }
        }
        let (regions, goal) = premise?;
        let (slots, left, right) = equation?;
        if regions == 0
            || regions != slots
            || types.contains_projection(right)
            || goal.definition != required.definition
            || goal.arguments != List::EMPTY
            || !matches!(types.get(left), Shape::Projection(found, receiver, inputs, List::EMPTY)
                if found == output && receiver == goal.subject && inputs == goal.lifetimes)
        {
            return None;
        }
        let Shape::Projection(formal, self_ty, formal_lifetimes, List::EMPTY) =
            types.get(goal.subject)
        else {
            return None;
        };
        let identity = crate_data.traits.identities[&owner.definition];
        if formal != member
            || self_ty != identity.subject
            || !types
                .region_lists
                .get(formal_lifetimes)
                .iter()
                .copied()
                .eq(types
                    .region_lists
                    .get(identity.lifetimes)
                    .iter()
                    .map(|&r| regions::substitute::shift(r, 1)))
        {
            return None;
        }
        let formal = types.region_lists.get(goal.lifetimes);
        let actual = types.region_lists.get(required.lifetimes);
        if formal.len() != actual.len() {
            return None;
        }
        let mut slots = Instantiation::default();
        slots.reset(regions);
        for (&formal, &actual) in formal.iter().zip(actual) {
            let matches = if let Region::Bound { depth: 1, index } = formal {
                lifetimes.get(index as usize) == Some(&actual)
            } else {
                slots.bind(formal, actual) == actual
            };
            if !matches {
                return None;
            }
        }
        Some(Self {
            member,
            owner,
            output,
            requirement: goal,
            right,
            slots,
        })
    }

    fn normalize(self, checker: &mut Checker<'_>, source: Site, binders: u32) -> Result<TypeId> {
        let mut scope = regions::Proof::default();
        scope.start_declaration_scope(binders, 0);
        let bindings = self.slots.bindings();
        let mut opened = Vec::with_capacity(bindings.len());
        for &region in bindings {
            scope.alias_declaration_region(
                &checker.typed,
                source,
                region.unwrap_or(Region::Static),
            );
        }
        let first_capture = scope.declaration_witness_base().get();
        let lifetimes = checker
            .typed
            .types
            .region_lists
            .get(self.owner.lifetimes)
            .to_vec();
        let captures: Vec<_> = lifetimes
            .iter()
            .map(|&region| scope.alias_declaration_region(&checker.typed, source, region))
            .collect();
        // The trait qualification and the result comparison obtain their own
        // local instances of the universally quantified premise.
        for _ in 0..2 {
            for &region in bindings {
                scope.alias_declaration_region(
                    &checker.typed,
                    source,
                    region.unwrap_or(Region::Static),
                );
            }
        }
        for &region in bindings {
            opened.push(scope.alias_declaration_region(
                &checker.typed,
                source,
                region.unwrap_or(Region::Static),
            ));
        }
        scope.check(checker.graph, source)?;
        let types = &mut checker.typed.types;
        let applied = types.region_lists.intern(&captures);
        let receiver = types.intern(Shape::Projection(
            self.member,
            self.owner.subject,
            applied,
            self.owner.arguments,
        ));
        let inline = [Region::Static; 4];
        let mut wide = Vec::new();
        let static_inputs = inline.get(..lifetimes.len()).unwrap_or_else(|| {
            wide.resize(lifetimes.len(), Region::Static);
            &wide
        });
        let static_regions = types.region_lists.intern(static_inputs);
        types.intern(Shape::Projection(
            self.member,
            self.owner.subject,
            static_regions,
            self.owner.arguments,
        ));
        let required: Vec<_> = types
            .region_lists
            .get(self.requirement.lifetimes)
            .iter()
            .map(|region| {
                if let Region::Bound { depth: 1, index } = *region {
                    captures[index as usize]
                } else {
                    *region
                }
            })
            .collect();
        let required = Application {
            subject: receiver,
            lifetimes: types.region_lists.intern(&required),
            ..self.requirement
        };
        let regions = u32::try_from(bindings.len())?;
        checker.typed.intern_quantified(Clause {
            regions,
            predicate: Predicate::Trait(required),
        });
        let left = checker.typed.types.intern(Shape::Projection(
            self.output,
            receiver,
            required.lifetimes,
            required.arguments,
        ));
        let self_def = checker.typed.traits.schemas[&self.owner.definition].self_def;
        let mut env = TypeEnvironment::new(
            checker,
            source,
            (self_def, self.owner.subject),
            self.owner.definition,
            &captures,
            &[],
        );
        let right = env
            .type_substitution()
            .with_region_captures(&captures)
            .apply_at_depth(self.right, 1)?
            .resolved_type()?;
        let clause = Clause {
            regions,
            predicate: Predicate::ProjectionEq(left, right),
        };
        checker.typed.intern_quantified(clause);
        let mut substitute = regions::substitute::Substituter::default();
        substitute.with_reversed_tuples(|substitute| {
            clause.open(&mut checker.typed.types, substitute, &opened)
        });
        Ok(substitute.rewrite(
            &mut checker.typed.types,
            right,
            0,
            &|region, nesting| match region {
                Region::Bound { depth, index } if depth == nesting => regions::substitute::shift(
                    bindings[index as usize].unwrap_or(Region::Static),
                    nesting,
                ),
                Region::Pending(id) => id
                    .get()
                    .checked_sub(first_capture)
                    .and_then(|slot| lifetimes.get(slot as usize))
                    .map_or(region, |&capture| {
                        regions::substitute::shift(capture, nesting)
                    }),
                _ => region,
            },
        ))
    }
}

impl Checker<'_> {
    pub(super) fn normalize_captured_result(
        &mut self,
        source: Site,
        owner: DefId,
        assumptions: &Assumptions,
        (inputs, output, binders): (List, TypeId, u32),
        facts: &mut [(Site, Term)],
    ) -> Result<Option<TypeId>> {
        if !self.inspect_generics
            || self.typed.contracts.quantifiers.get().is_none()
            || self
                .typed
                .types
                .lists
                .get(inputs)
                .iter()
                .any(|&ty| self.typed.types.contains_projection(ty))
        {
            return Ok(None);
        }
        let Some(capture) = CapturedResult::find(self, assumptions, output) else {
            return Ok(None);
        };
        let receiver = self.projection_goal(output).1.subject;
        let normalized = capture.normalize(self, source, binders)?;
        self.record_quantified_signature_captures(owner, false)?;
        self.record_captured_result_proof(owner, output)?;
        for (site, term) in facts {
            if term.concrete() == Some(receiver) {
                self.typed.retain_normalized_node(*site, receiver, receiver);
            } else if term.concrete() == Some(output) {
                self.typed.retain_normalized_node(*site, output, normalized);
                *term = normalized.into();
            }
        }
        Ok(Some(normalized))
    }
}
