use super::super::generics::substitute::{OpaqueArguments, Scratch};
use super::{
    Application, Argument, Assumptions, Checker, DefId, HashMap, HashSet, Implementation, List,
    Missing, Predicate, Region, Result, Shape, Site, Substitute, Term, Terms, TypeEnvironment,
    TypeId, TypedCrate, Types, UNIT, regions,
};
use crate::names::types::store::OpaqueId;

pub(in crate::names::types) enum OpaqueOverrideMode {
    Signature,
    ScopedInvocation,
    Storage,
}

impl Checker<'_> {
    pub(super) fn retain_opaque_supertrait_contracts(
        &mut self,
        assumptions: &mut Assumptions,
    ) -> Result<()> {
        if !self.inspect_generics {
            return Ok(());
        }
        let count = self
            .typed
            .opaque_returns
            .as_ref()
            .map_or(0, |returns| returns.declarations.len());
        for index in 0..count {
            let declaration = &self
                .typed
                .opaque_returns
                .as_ref()
                .ok_or(Missing("opaque return table"))?
                .declarations[index];
            let inherited = declaration.bounds.iter().any(|&(_, predicate)| {
                let Predicate::Trait(goal) = predicate else {
                    return false;
                };
                self.owner_predicates(goal.definition)
                    .iter()
                    .chain(
                        self.typed
                            .traits
                            .elaborated
                            .get(&goal.definition)
                            .into_iter()
                            .flatten(),
                    )
                    .any(|&(_, predicate)| {
                        matches!(
                            predicate,
                            Predicate::ForAll(_) | Predicate::ProjectionEq(..)
                        )
                    })
            });
            if inherited {
                let (source, application) = (declaration.source, declaration.application);
                // Form the public contract before comparing implementations
                // or opening the hidden result's own requirements.
                assumptions.clear();
                assumptions.extend_opaque_contract(self, source, application)?;
            }
        }
        assumptions.clear();
        Ok(())
    }

    pub(in crate::names::types) fn apply_opaque_override(
        &mut self,
        source: Site,
        id: OpaqueId,
        opaque: Term,
        (implementation, arguments, lifetimes): (Implementation, List, List),
        (terms, scratch, mode): (&mut Terms, &mut Scratch, OpaqueOverrideMode),
    ) -> Result<Option<Term>> {
        let returns = self
            .typed
            .opaque_returns
            .as_ref()
            .ok_or(Missing("opaque return table"))?;
        let Some(selected) = returns.overrides.get(&(implementation.owner, id.index)) else {
            return Ok(None);
        };
        let types = &mut self.typed.types;
        let template = selected.template;
        let needs_regions = types.has_regions(template);
        let needs_arguments = types.has_parameters(template);
        if !needs_regions && !needs_arguments {
            return Ok(Some(template.into()));
        }
        let Some(Shape::Opaque(_, _, public_regions, captures)) = terms.shape(types, opaque) else {
            unreachable!();
        };
        let generics = &self.generics;
        let mut buffers = scratch.opaque_arguments.take().unwrap_or_default();
        let OpaqueArguments {
            arguments: buffer,
            regions,
        } = buffers.as_mut();
        buffer.clear();
        regions.clear();
        let count = if needs_arguments {
            let count = generics.range(id.owner).len();
            buffer.extend_from_slice(&terms.item_arguments(types, opaque, captures)[..count]);
            buffer.extend_from_slice(types.arguments.get(arguments));
            count
        } else {
            0
        };
        let (own, arguments) = buffer.split_at(count);
        if needs_regions {
            regions.extend_from_slice(types.region_lists.get(lifetimes));
            let parent_count = regions.len();
            let declaration = returns.get(id);
            let captured_regions = types.region_lists.get(public_regions);
            let mapping = types.region_lists.get(selected.regions);
            for (&slot, region) in mapping
                .iter()
                .zip(declaration.iter_region_arguments(captured_regions))
            {
                if let Region::Bound { depth: 0, index } = slot
                    && index as usize >= parent_count
                {
                    let index = index as usize;
                    if regions.len() <= index {
                        regions.resize(index + 1, Region::Erased);
                    }
                    regions[index] = region;
                }
            }
        }
        let storage = matches!(mode, OpaqueOverrideMode::Storage);
        let substitution = Substitute::new(types, terms, self.graph, source, |parameter| {
            generics
                .argument(id.owner, own, parameter)
                .or_else(|| generics.argument(implementation.owner, arguments, parameter))
        })
        .with_storage_region_arguments(regions, storage)
        .with_reversed_tuples(self.inspect_generics && !storage && selected.parent_regions != 0);
        let substitution = if matches!(mode, OpaqueOverrideMode::ScopedInvocation) {
            substitution.defer_opaques()
        } else {
            substitution
        };
        let result = substitution.apply_reusing(template, scratch);
        scratch.opaque_arguments = Some(buffers);
        result.map(Some)
    }
}

// A trait's guarantees are expressed in its own lifetime slots. An
// edge records how an inherited trait's slots map into the dependent.
struct OutlivesEdge {
    dependent: DefId,
    lifetimes: List,
    quantified: bool,
}

fn outlives_predicate(typed: &TypedCrate, predicate: Predicate) -> (Predicate, bool) {
    if let Predicate::ForAll(id) = predicate {
        (typed.quantified(id).predicate, true)
    } else {
        (predicate, false)
    }
}

fn outlives_slot(region: Region, quantified: bool) -> Option<Region> {
    // A quantified promise can name an outer capture. Its own lifetime
    // slots are only available inside the quantified proof.
    match (region, quantified) {
        (Region::Static, _) => Some(Region::Static),
        (Region::Bound { depth: 1, index }, true) | (Region::Bound { depth: 0, index }, false) => {
            Some(Region::Bound { depth: 0, index })
        }
        _ => None,
    }
}

fn inherited_outlives(
    types: &Types,
    lifetimes: List,
    quantified: bool,
    region: Region,
) -> Option<Region> {
    outlives_slot(apply_outlives(types, lifetimes, region)?, quantified)
}

fn apply_outlives(types: &Types, lifetimes: List, region: Region) -> Option<Region> {
    let application = match region {
        Region::Bound { depth: 0, index } => {
            *types.region_lists.get(lifetimes).get(index as usize)?
        }
        Region::Static => Region::Static,
        _ => unreachable!(),
    };
    Some(application)
}

fn opaque_outlives_subject(types: &Types, id: OpaqueId, subject: TypeId) -> bool {
    matches!(types.get(subject), Shape::Opaque(subject, ..) if subject == id)
}

impl Checker<'_> {
    pub(in crate::names::types) fn complete_opaque_outlives(&mut self) -> Result<()> {
        let Some(returns) = &self.typed.opaque_returns else {
            return Ok(());
        };
        let typed = &self.typed;
        let mut visited = HashSet::default();
        let mut pending = Vec::new();
        for opaque in &returns.declarations {
            let Shape::Opaque(id, ..) = typed.types.get(opaque.application) else {
                unreachable!();
            };
            if self.graph.def(id.owner).site.is_none() {
                continue;
            }
            for &(_, predicate) in &opaque.bounds {
                if let (Predicate::Trait(goal), _) = outlives_predicate(typed, predicate)
                    && opaque_outlives_subject(&typed.types, id, goal.subject)
                    && visited.insert(goal.definition)
                {
                    pending.push(goal.definition);
                }
            }
        }

        let mut reverse = HashMap::<DefId, Vec<OutlivesEdge>>::default();
        let mut facts = HashSet::default();
        let mut propagation = Vec::new();
        while let Some(def) = pending.pop() {
            let typed = &self.typed;
            let Some(identity) = typed.traits.identities.get(&def) else {
                continue;
            };
            let clauses = typed
                .associated
                .predicates
                .get(&def)
                .map_or(&[][..], Vec::as_slice);
            let supertraits = typed
                .traits
                .supertraits
                .get(&def)
                .map_or(&[][..], Vec::as_slice);
            let mut edge = |goal: Application, quantified| {
                reverse
                    .entry(goal.definition)
                    .or_default()
                    .push(OutlivesEdge {
                        dependent: def,
                        lifetimes: goal.lifetimes,
                        quantified,
                    });
                if visited.insert(goal.definition) {
                    pending.push(goal.definition);
                }
            };
            for &(_, goal) in supertraits {
                edge(goal, false);
            }
            for &(_, predicate) in clauses {
                let (predicate, quantified) = outlives_predicate(typed, predicate);
                match predicate {
                    Predicate::Trait(goal) if goal.subject == identity.subject => {
                        edge(goal, quantified);
                    }
                    Predicate::Type(ty, region) if ty == identity.subject => {
                        if let Some(region) = outlives_slot(region, quantified)
                            && facts.insert((def, region))
                        {
                            propagation.push((def, region));
                        }
                    }
                    _ => {}
                }
            }
            self.charge_trait_work(
                self.graph
                    .def(def)
                    .site
                    .unwrap_or_else(|| self.metadata_site()),
                clauses.len() + supertraits.len(),
            )?;
        }
        drop(visited);

        let mut guarantees = HashMap::<DefId, Vec<Region>>::default();
        while let Some((def, region)) = propagation.pop() {
            guarantees.entry(def).or_default().push(region);
            if let Some(edges) = reverse.get(&def) {
                self.charge_trait_work(
                    self.graph
                        .def(def)
                        .site
                        .unwrap_or_else(|| self.metadata_site()),
                    edges.len(),
                )?;
                for edge in edges {
                    if let Some(region) = inherited_outlives(
                        &self.typed.types,
                        edge.lifetimes,
                        edge.quantified,
                        region,
                    ) && facts.insert((edge.dependent, region))
                    {
                        propagation.push((edge.dependent, region));
                    }
                }
            }
        }
        drop(reverse);
        drop(facts);

        let count = self
            .typed
            .opaque_returns
            .as_ref()
            .ok_or(Missing("opaque return table"))?
            .declarations
            .len();
        let mut slots = Vec::new();
        let mut scoped = Vec::new();
        for index in 0..count {
            let typed = &mut self.typed;
            let opaque = &typed
                .opaque_returns
                .as_ref()
                .ok_or(Missing("opaque return table"))?
                .declarations[index];
            let Shape::Opaque(id, ..) = typed.types.get(opaque.application) else {
                unreachable!();
            };
            if self.graph.def(id.owner).site.is_none() {
                continue;
            }
            slots.clear();
            for &(_, written) in &opaque.bounds {
                let (predicate, quantified) = outlives_predicate(typed, written);
                match predicate {
                    Predicate::Trait(goal)
                        if opaque_outlives_subject(&typed.types, id, goal.subject) =>
                    {
                        if let Some(regions) = guarantees.get(&goal.definition) {
                            for &region in regions {
                                let Some(region) =
                                    apply_outlives(&typed.types, goal.lifetimes, region)
                                else {
                                    continue;
                                };
                                slots.extend(outlives_slot(region, quantified));
                                if self.inspect_generics
                                    && let Predicate::ForAll(id) = written
                                {
                                    scoped.push(regions::quantified::Clause {
                                        regions: typed.quantified(id).regions,
                                        predicate: Predicate::Type(goal.subject, region),
                                    });
                                }
                            }
                        }
                    }
                    Predicate::Type(ty, region)
                        if opaque_outlives_subject(&typed.types, id, ty) =>
                    {
                        slots.extend(outlives_slot(region, quantified));
                    }
                    _ => {}
                }
            }
            if slots.contains(&Region::Static) {
                slots.clear();
                slots.push(Region::Static);
            } else {
                slots.sort_unstable_by_key(|region| match region {
                    Region::Bound { depth: 0, index } => *index,
                    _ => unreachable!(),
                });
                slots.dedup();
            }
            let outlives = typed.types.region_lists.intern(&slots);
            typed
                .opaque_returns
                .as_mut()
                .ok_or(Missing("opaque return table"))?
                .declarations[index]
                .outlives = outlives;
            for clause in scoped.drain(..) {
                typed.intern_quantified(clause);
            }
        }
        Ok(())
    }

    pub(in crate::names::types) fn borrowed_opaque_result_bound(
        &self,
        id: OpaqueId,
    ) -> Option<Application> {
        let declaration = self.typed.opaque_returns.as_ref()?.get(id);
        let [
            (_, Predicate::Trait(parent)),
            (_, Predicate::ProjectionEq(left, right)),
        ] = declaration.bounds.as_ref()
        else {
            return None;
        };
        let (member, projection) = self.projection_goal(*left);
        (projection == *parent
            && parent.lifetimes == List::EMPTY
            && parent.arguments == List::EMPTY
            && self.family(member).is_none()
            && self.typed.types.has_regions(*right))
        .then_some(*parent)
    }

    pub(in crate::names::types) fn opaque_predicates(
        &mut self,
        source: Site,
        opaque: TypeId,
        subject: TypeId,
    ) -> Result<Vec<(Site, Predicate)>> {
        self.specialize_opaque_predicates(source, opaque, subject, None)
    }

    pub(super) fn opaque_override_predicates(
        &mut self,
        source: Site,
        opaque: TypeId,
        subject: TypeId,
    ) -> Result<Vec<(Site, Predicate)>> {
        let public = (self.inspect_generics && opaque != subject).then_some(opaque);
        self.specialize_opaque_predicates(source, opaque, subject, public)
    }

    /// A default argument can contain the result type itself, directly
    /// or inside another type. Reveal only this particular application.
    /// Other opaque results keep their own public identities.
    pub(in crate::names::types) fn opaque_bound_argument(
        &mut self,
        source: Site,
        terms: &mut Terms,
        argument: Argument,
        opaque: TypeId,
        hidden: TypeId,
    ) -> Result<Argument> {
        let Argument::Type(ty) = argument else {
            return Ok(argument);
        };
        let ty = ty.resolved_type()?;
        if ty == opaque {
            return Ok(hidden.into());
        }
        let replacements = [(opaque, hidden.into())];
        let actual = Substitute::new(&mut self.typed.types, terms, self.graph, source, |_| None)
            .with_defining_opaque_applications(&replacements)
            .apply(ty)?;
        Ok(Argument::Type(actual))
    }

    fn specialize_opaque_predicates(
        &mut self,
        source: Site,
        opaque: TypeId,
        subject: TypeId,
        public: Option<TypeId>,
    ) -> Result<Vec<(Site, Predicate)>> {
        let Shape::Opaque(id, _, regions, arguments) = self.typed.types.get(opaque) else {
            unreachable!();
        };
        let captured_result = self.inspect_generics
            && opaque == subject
            && regions != List::EMPTY
            && self.borrowed_opaque_result_bound(id).is_some();
        let declaration = self
            .typed
            .opaque_returns
            .as_ref()
            .ok_or(Missing("opaque return table"))?
            .get(id);
        let mut predicates = declaration.bounds.to_vec();
        let types = &self.typed.types;
        let regions = declaration.region_arguments(types.region_lists.get(regions));
        let arguments = types.arguments.get(arguments).to_vec();
        let parent = declaration.parent;
        let parent_count = parent.map_or(0, |owner| self.generics.range(owner).len());
        let (self_type, inherited, arguments) = if declaration.trait_result {
            let schema = self.typed.traits.schemas[&parent.ok_or(Missing("parent scope"))?];
            let (arguments, rest) = arguments.split_at(self.generics.range(id.owner).len());
            let (inherited, self_argument) = rest.split_at(parent_count);
            let Argument::Type(self_argument) = self_argument[0] else {
                unreachable!()
            };
            (
                (schema.self_def, self_argument.resolved_type()?),
                inherited,
                arguments,
            )
        } else {
            let (inherited, arguments) = arguments.split_at(parent_count);
            ((id.owner, UNIT), inherited, arguments)
        };
        let mut env = TypeEnvironment::new(self, source, self_type, id.owner, &regions, arguments);
        env.inherited = parent.map(|parent| (parent, inherited));
        for (_, predicate) in &mut predicates {
            *predicate = match *predicate {
                Predicate::ForAll(id) => env.opaque_quantified_predicate(id, subject, public)?,
                Predicate::Trait(goal) => {
                    Predicate::Trait(env.opaque_bound_application(goal, opaque, subject)?)
                }
                Predicate::Type(_, region) => Predicate::Type(subject, env.region(region)),
                Predicate::Capability(_, capability, cause) => {
                    Predicate::Capability(subject, capability, cause)
                }
                Predicate::ProjectionEq(left, right) => {
                    let (member, goal) = env.checker.projection_goal(left);
                    let parent = env.opaque_bound_application(goal, opaque, subject)?;
                    let early_result = if captured_result {
                        None
                    } else {
                        Some(env.ty(right)?)
                    };
                    let arguments = if env.checker.family(member).is_some() {
                        env.opaque_family_inputs(left, parent.arguments)?
                    } else {
                        parent.arguments
                    };
                    let left = env.checker.typed.types.intern(Shape::Projection(
                        member,
                        subject,
                        parent.lifetimes,
                        arguments,
                    ));
                    Predicate::ProjectionEq(
                        left,
                        match early_result {
                            Some(result) => result,
                            None => env.ty(right)?,
                        },
                    )
                }
                predicate => env.predicate(predicate)?,
            };
        }
        // A concrete opaque return can expose a container whose element
        // projects from a parameter. A borrowed input can still select a
        // concrete element. Normalize with its substituted regions intact
        // before the caller instantiates its signature from the equality.
        if self.for_lowir && opaque == subject && !self.typed.types.has_parameters(opaque) {
            for (_, predicate) in &mut predicates {
                if let Predicate::ProjectionEq(_, value) = predicate
                    && self.typed.types.contains_projection(*value)
                    && matches!(
                        self.typed.types.get(*value),
                        Shape::Aggregate(..) | Shape::Tuple(..) | Shape::Projection(..)
                    )
                {
                    // Storage selection uses a separate region solver. Its
                    // witnesses are not lifetimes in this body. Leave a
                    // borrowed result for the caller's projection proof.
                    let normalized = self.normalize_projected_storage(source, *value)?;
                    if !self.typed.types.has_regions(normalized) {
                        *value = normalized;
                    }
                }
            }
        }
        Ok(predicates)
    }
}

impl TypeEnvironment<'_, '_, '_> {
    fn opaque_bound_application(
        &mut self,
        goal: Application,
        opaque: TypeId,
        subject: TypeId,
    ) -> Result<Application> {
        let goal = self.application_with_arguments(
            Application {
                subject: UNIT,
                ..goal
            },
            |env, argument| {
                let actual = env.argument(argument)?;
                if opaque == subject {
                    // An opaque producer can advertise a projected argument,
                    // as in Parser<I, I::Part>. Once I is known, publish its
                    // selected output before a caller copies it into generic
                    // arguments, callback signatures and local storage.
                    if let Argument::Type(ty) = actual
                        && let Some(ty) = ty.concrete()
                        && env.checker.typed.types.contains_projection(ty)
                        && env.checker.for_lowir
                        && !env.checker.typed.types.has_parameters(opaque)
                    {
                        return Ok(env
                            .checker
                            .normalize_projected_storage(env.source, ty)?
                            .into());
                    }
                    return Ok(actual);
                }
                env.checker.opaque_bound_argument(
                    env.source,
                    &mut env.terms,
                    actual,
                    opaque,
                    subject,
                )
            },
        )?;
        Ok(Application { subject, ..goal })
    }

    fn opaque_family_inputs(&mut self, projection: TypeId, trait_arguments: List) -> Result<List> {
        let types = &self.checker.typed.types;
        let Shape::Projection(_, _, _, inputs) = types.get(projection) else {
            unreachable!()
        };
        let (regions, arguments) = types.arguments.family_arguments(inputs);
        let regions: Vec<_> = types
            .region_lists
            .get(regions)
            .iter()
            .map(|&region| self.region(region))
            .collect();
        let arguments = types
            .arguments
            .get(arguments)
            .to_vec()
            .into_iter()
            .map(|argument| self.argument(argument))
            .collect::<Result<Vec<_>>>()?;
        let types = &mut self.checker.typed.types;
        let regions = types.region_lists.intern(&regions);
        let arguments = types.arguments.intern(&arguments);
        Ok(types
            .arguments
            .with_family(trait_arguments, (regions, arguments)))
    }

    fn opaque_quantified_predicate(
        &mut self,
        id: regions::quantified::Id,
        subject: TypeId,
        public: Option<TypeId>,
    ) -> Result<Predicate> {
        let clause = self.quantified_clause(id)?;
        // The public and selected applications share the same quantified
        // bound environment. Only the subject changes at the override.
        if let Some(public) = public {
            let mut written = clause;
            written.predicate = self.opaque_quantified_subject(clause.predicate, public)?;
            self.checker.typed.intern_quantified(written);
        }
        let mut selected = clause;
        selected.predicate = self.opaque_quantified_subject(clause.predicate, subject)?;
        Ok(self.checker.typed.intern_quantified(selected))
    }

    fn opaque_quantified_subject(
        &mut self,
        predicate: Predicate,
        subject: TypeId,
    ) -> Result<Predicate> {
        let types = &mut self.checker.typed.types;
        self.substitute.reset();
        let subject = self
            .substitute
            .rewrite(types, subject, 0, &|region, nesting| match region {
                Region::Bound { depth, .. } if depth >= nesting => {
                    regions::substitute::shift(region, 1)
                }
                _ => region,
            });
        self.substitute.reset();
        let direct = |ty| matches!(types.get(ty), Shape::Opaque(..));
        let unsupported = "quantified opaque bound requires a direct result subject";
        Ok(match predicate {
            Predicate::Trait(goal) if direct(goal.subject) => {
                Predicate::Trait(Application { subject, ..goal })
            }
            Predicate::Capability(ty, cap, cause) if direct(ty) => {
                Predicate::Capability(subject, cap, cause)
            }
            Predicate::ProjectionEq(left, right) => {
                let Shape::Projection(member, parent, lifetimes, arguments) = types.get(left)
                else {
                    unreachable!()
                };
                if !direct(parent) {
                    return Err(self.checker.error(self.source, unsupported));
                }
                let left = types.intern(Shape::Projection(member, subject, lifetimes, arguments));
                Predicate::ProjectionEq(left, right)
            }
            _ => return Err(self.checker.error(self.source, unsupported)),
        })
    }
}
