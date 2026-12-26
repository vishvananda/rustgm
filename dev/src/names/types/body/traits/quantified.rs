use super::super::{generics::function_argument, regions::item_region_slots};
use super::{
    Application, Argument, Body, Capability, CapabilityCause, Checker, Class, DefId, Goal,
    GoalOrigin, HashMap, HashSet, Missing, NominalApplications, NonZeroU32, Outcome, Position,
    Predicate, QuantifierId, Region, RegionFact, RegionOrigin, Result, Shape, Site, Syntax, Term,
    Terms, TraitProof, TypeId, Types, UNIT, UNSATISFIED, declarations, store,
};
use crate::names::types::FactResult;
use crate::names::types::TypedCrate;
use crate::names::types::declarations::generics::substitute::Substitute;
use crate::names::types::declarations::traits::{ProjectionEqualityScope, quantified_bound_inputs};
use crate::names::types::regions::{
    quantified::{Clause, rewrite},
    scoped_proofs::{SourceBlocks, Step},
    substitute::{Substituter, shift},
    types::Walk,
};
use crate::names::types::store::List;

#[derive(Default)]
pub(super) struct QuantifiedCalls {
    calls: HashMap<Site, Site>,
    positions: HashMap<(DefId, QuantifierId), Option<QuantifiedOperand>>,
    inputs: QuantifiedInputPositions,
}

struct QuantifiedOperand {
    position: usize,
    parameters: Box<[DefId]>,
}

#[derive(Default)]
struct QuantifiedInputPositions {
    owner: Option<DefId>,
    positions: HashMap<DefId, Option<usize>>,
}

fn visit_type_parameters(types: &Types, ty: TypeId, visit: &mut impl FnMut(DefId)) {
    if let Shape::Parameter(formal, _) = types.get(ty) {
        visit(formal);
    } else if types.has_parameters(ty) {
        types.type_parameters(ty).into_iter().for_each(visit);
    }
}

fn trait_type_inputs(types: &Types, goal: Application) -> impl Iterator<Item = TypeId> + '_ {
    std::iter::once(goal.subject).chain(types.arguments.get(goal.arguments).iter().filter_map(
        |&input| match input {
            Argument::Type(input) => input.concrete(),
            Argument::Const(_) => None,
        },
    ))
}

impl QuantifiedInputPositions {
    fn prepare(&mut self, checker: &Checker<'_>, def: DefId) -> Option<()> {
        if self.owner == Some(def) {
            return Some(());
        }
        let types = &checker.typed.types;
        let Shape::Item(_, declared, ..) = types.get(checker.typed.definitions[def.index()]?)
        else {
            return None;
        };
        let signature = checker.folded_signature(def).unwrap_or(declared);
        let Shape::Function { parameters, .. } = types.get(signature) else {
            return None;
        };
        self.owner = Some(def);
        self.positions.clear();
        // Index the signature once. Each clause then visits only the
        // parameters appearing in its subject and arguments.
        for (position, &ty) in types.lists.get(parameters).iter().enumerate() {
            visit_type_parameters(types, ty, &mut |formal| {
                self.positions
                    .entry(formal)
                    .and_modify(|previous| {
                        if *previous != Some(position) {
                            *previous = None;
                        }
                    })
                    .or_insert(Some(position));
            });
        }
        Some(())
    }
}

#[derive(Default)]
pub(super) struct QuantifiedArgumentContext {
    owner: Option<(DefId, Option<Site>)>,
    clauses: Vec<(DefId, Clause)>,
    actuals: Vec<Argument>,
    actual_source: Option<(Site, Term, store::List)>,
    lifetimes: Vec<Region>,
    solver: TraitProof,
}

impl QuantifiedArgumentContext {
    fn prepare(
        &mut self,
        crate_data: &TypedCrate,
        def: DefId,
        site: Site,
        specialized: Option<&[Predicate]>,
    ) {
        let key = (def, specialized.map(|_| site));
        if self.owner == Some(key) {
            return;
        }
        self.owner = Some(key);
        self.clauses.clear();
        for id in callable_quantifiers(crate_data, def, specialized) {
            let clause = crate_data.quantified(id);
            let Predicate::Trait(goal) = clause.predicate else {
                continue;
            };
            let types = &crate_data.types;
            for ty in trait_type_inputs(types, goal) {
                visit_type_parameters(types, ty, &mut |formal| self.clauses.push((formal, clause)));
            }
        }
        self.clauses.sort_by_key(|&(formal, _)| formal);
        self.clauses.dedup();
    }

    pub(super) fn clear(&mut self) {
        self.owner = None;
        self.clauses.clear();
        self.actuals.clear();
        self.actual_source = None;
        self.solver.start_body();
    }
}

#[derive(Clone, Copy)]
pub(super) struct QuantifiedUse {
    source: Site,
    clause: QuantifierId,
    nominal: Option<TypeId>,
}

fn callable_quantifiers<'a>(
    typed: &'a TypedCrate,
    def: DefId,
    specialized: Option<&'a [Predicate]>,
) -> impl Iterator<Item = QuantifierId> + Clone + 'a {
    let predicates = if specialized.is_none() {
        typed
            .contracts
            .signatures
            .get(&def)
            .map_or(&[][..], |contract| contract.predicates.as_slice())
    } else {
        &[]
    };
    specialized
        .into_iter()
        .flatten()
        .copied()
        .chain(predicates.iter().map(|&(_, predicate)| predicate))
        .filter_map(|predicate| match predicate {
            Predicate::ForAll(id) => Some(id),
            _ => None,
        })
}

fn has_projected_quantifier(typed: &TypedCrate, id: QuantifierId) -> bool {
    let clause = typed.quantified(id);
    clause.regions != 0 && clause.projects_result(&typed.types)
}

fn has_scoped_callable_inputs(typed: &TypedCrate, id: QuantifierId) -> bool {
    let clause = typed.quantified(id);
    if scoped_callable_capability(typed, clause) {
        return true;
    }
    let Predicate::Trait(goal) = clause.predicate else {
        return false;
    };
    clause.regions != 0
        && (matches!(typed.types.get(goal.subject),
        Shape::Reference(_, Region::Bound { depth: 0, .. }, referent)
            if typed.types.has_parameters(referent))
            || captures_callable_trait_argument(&typed.types, goal))
}

fn scoped_callable_capability(crate_data: &TypedCrate, clause: Clause) -> bool {
    let Predicate::Capability(subject, ..) = clause.predicate else {
        return false;
    };
    let types = &crate_data.types;
    clause.regions != 0
        && types.has_parameters(subject)
        && types.has_regions(subject)
        && !types.contains_projection(subject)
        && matches!(
            types.get(subject),
            Shape::Tuple(..) | Shape::Array(..) | Shape::Aggregate(..)
        )
}

fn captures_callable_trait_argument(types: &Types, goal: Application) -> bool {
    types.arguments.get(goal.arguments).iter().any(|&argument| {
        matches!(argument, Argument::Type(term) if term.concrete().is_some_and(|ty| {
            matches!(types.get(ty),
                Shape::Reference(_, Region::Pending(_) | Region::Bound { depth: 1, .. }, _))
        }))
    })
}

impl QuantifiedCalls {
    pub(super) fn clear(&mut self) {
        self.calls.clear();
        self.positions.clear();
        self.inputs.owner = None;
        self.inputs.positions.clear();
    }

    fn operand(
        &mut self,
        checker: &Checker<'_>,
        source: Site,
        (def, id): (DefId, QuantifierId),
        argument: impl Fn(DefId) -> Option<Argument>,
        regions: &mut Walk,
    ) -> Option<Site> {
        let &call = self.calls.get(&source)?;
        let operand = self
            .positions
            .entry((def, id))
            .or_insert_with(|| {
                Self::parameter(
                    checker,
                    def,
                    checker.typed.quantified(id).predicate,
                    &mut self.inputs,
                )
            })
            .as_ref()?;
        if !operand.parameters.iter().any(|&parameter| {
            let Some(Argument::Type(term)) = argument(parameter) else {
                return false;
            };
            term.concrete().is_some_and(|ty| {
                checker.typed.types.has_regions(ty)
                    && regions
                        .summary(&checker.typed, ty)
                        .free
                        .iter()
                        .any(|region| matches!(region, Region::Bound { .. } | Region::Pending(_)))
            })
        }) {
            return None;
        }
        let position = operand.position;
        match checker.syntax(call) {
            Syntax::Call(_, arguments) => checker.children(call, arguments).nth(position),
            Syntax::MethodCall(receiver, _, arguments)
            | Syntax::GenericMethodCall(receiver, _, arguments) => {
                if position == 0 {
                    Some(call.child(receiver))
                } else {
                    checker.children(call, arguments).nth(position - 1)
                }
            }
            _ => None,
        }
    }

    fn parameter(
        checker: &Checker<'_>,
        def: DefId,
        predicate: Predicate,
        inputs: &mut QuantifiedInputPositions,
    ) -> Option<QuantifiedOperand> {
        if !matches!(predicate, Predicate::Type(..) | Predicate::Trait(_)) {
            return None;
        }
        inputs.prepare(checker, def)?;
        let types = &checker.typed.types;
        let mut parameters = Vec::new();
        let mut position = None;
        let mut shared = false;
        let mut record = |parameter| {
            let Some(&input) = inputs.positions.get(&parameter) else {
                return;
            };
            if let Some(input) = input {
                shared |= position.replace(input).is_some_and(|prior| prior != input);
                parameters.push(parameter);
            } else {
                shared = true;
            }
        };
        match predicate {
            Predicate::Type(ty, _) => visit_type_parameters(types, ty, &mut record),
            Predicate::Trait(goal) => {
                for ty in trait_type_inputs(types, goal) {
                    visit_type_parameters(types, ty, &mut record);
                }
            }
            _ => unreachable!(),
        }
        if shared {
            return None;
        }
        parameters.sort_unstable();
        parameters.dedup();
        Some(QuantifiedOperand {
            position: position?,
            parameters: parameters.into_boxed_slice(),
        })
    }
}

#[derive(Default)]
pub(super) struct CallableQuantifiers {
    written: Vec<QuantifierId>,
    unique: Vec<QuantifierId>,
}

#[derive(Default)]
pub(super) struct OrderedCallableProofs {
    contracts: HashMap<DefId, bool>,
    calls: HashSet<Site>,
    walk: NominalApplications,
    predicates: Vec<Predicate>,
    receivers: HashMap<Site, (Term, bool)>,
}

impl OrderedCallableProofs {
    pub(super) fn clear_calls(&mut self) {
        self.calls.clear();
        self.receivers.clear();
    }

    fn includes_scoped_projection(&mut self, types: &Types, goals: &[Application]) -> bool {
        goals
            .iter()
            .any(|goal| self.walk.has_callable_projection(types, goal.subject))
    }
}

impl CallableQuantifiers {
    fn prepare(&mut self, typed: &mut TypedCrate, scratch: &mut Substituter) {
        self.unique.clear();
        self.unique.extend_from_slice(&self.written);
        if self.unique.len() < 2 {
            return;
        }
        // Canonical proof keys omit unused slots and number live slots by
        // their occurrences. The declared quantifiers keep their identities.
        let checkpoint = typed.types.checkpoint();
        let mut seen = HashSet::default();
        let mut slots = Vec::new();
        self.unique.retain(|&id| {
            let clause = typed.quantified(id);
            seen.insert(clause.application_key(&mut typed.types, scratch, &mut slots))
        });
        typed.types.rewind(checkpoint);
    }
}

impl Body<'_, '_> {
    // A factory can supply another callable parameter. Its argument
    // does not occur at the call site, so the closure expression itself
    // receives no hint for its result. Use the source FnOnce::Output
    // equation under the same binder as the corresponding input tuple.
    pub(super) fn infer_returned_callback(
        &mut self,
        site: Site,
        owner: DefId,
        item: Term,
        arguments: store::List,
    ) -> Result<()> {
        if !self.checker.for_lowir
            || self.scratch.pending_closures.is_empty()
            || !self.checker.graph.has_source_sysroot()
        {
            return Ok(());
        }
        let mut actuals = None;
        for index in 0..self.checker.owner_predicates(owner).len() {
            let Predicate::ForAll(id) = self.checker.owner_predicates(owner)[index].1 else {
                continue;
            };
            let clause = self.checker.typed.quantified(id);
            let Predicate::ProjectionEq(left, right) = clause.predicate else {
                continue;
            };
            let types = &self.checker.typed.types;
            let Shape::Projection(member, subject, ..) = types.get(left) else {
                continue;
            };
            if Some(member) != self.checker.graph.callable_output_member() {
                continue;
            }
            let Shape::Parameter(formal, _) = types.get(subject) else {
                continue;
            };
            let terms = &mut self.scratch.terms;
            let values = terms.item_arguments(types, item, arguments);
            let Some(Argument::Type(operand)) =
                self.checker.generics.argument(owner, values, formal)
            else {
                continue;
            };
            let operand = terms.find_root(operand);
            if operand.concrete().is_some()
                || !matches!(terms.shape(types, operand), Some(Shape::Closure(..)))
            {
                continue;
            }
            let args = actuals.get_or_insert_with(|| values.to_vec());
            TraitProof::infer_callback_signature(
                (self.checker, site, terms),
                (clause.regions, left, right),
                (owner, &[], args),
                &self.scratch.trait_work.assumptions,
            )?;
        }
        Ok(())
    }

    pub(in crate::names::types::body) fn prove_object_clause(
        &mut self,
        site: Site,
        clause: Clause,
    ) -> Result<()> {
        if clause.regions != 0 {
            return self.prove_quantified(site, clause);
        }
        match clause.predicate {
            Predicate::ProjectionEq(left, right) => self.prove_quantified_equality(
                site,
                (left, right),
                ProjectionEqualityScope::Declaration {
                    depth: 0,
                    preserve_witness: false,
                },
                "incompatible types",
            ),
            Predicate::Trait(application) => {
                let goal = Goal::from_application(&self.checker.typed.types, application);
                if matches!(self.prove_body_trait(site, &goal)?, Outcome::Proven(_)) {
                    Ok(())
                } else {
                    self.diagnose_object_trait(site, goal)
                }
            }
            _ => unreachable!(),
        }
    }

    fn diagnose_object_trait(&mut self, site: Site, mut goal: Goal) -> Result<()> {
        if self.scratch.trait_work.proof.callable_lifetime_mismatch {
            let types = &self.checker.typed.types;
            if self.checker.for_lowir
                && let Some(Shape::Closure(id, signature, _, environment)) =
                    self.scratch.terms.shape(types, goal.subject)
                && environment.concrete() == Some(UNIT)
                && self
                    .checker
                    .typed
                    .closure_signature_owners
                    .as_deref()
                    .and_then(|owners| owners.get(&id))
                    .is_some_and(|owner| owner.body == self.regions.root)
                && let Some(Shape::Function { parameters, .. }) =
                    signature.concrete().map(|ty| types.get(ty))
                && types.lists.get(parameters).iter().copied().any(|ty| {
                    self.scratch
                        .region_types
                        .any_free_region(&self.checker.typed, ty, |region| {
                            matches!(region, Region::Bound { depth: 1, .. })
                        })
                })
            {
                // The written input borrows an enclosing binder. Forming an
                // object in that body cannot turn it into a fresh input slot.
                return Err(self.callable_proof_failure(self.regions.root, UNSATISFIED));
            }
            return Err(self.callable_proof_failure(site, UNSATISFIED));
        }
        let types = &self.checker.typed.types;
        if self.checker.graph.call_trait(goal.definition).is_some()
            && let [Argument::Type(signature)] = goal.arguments.as_mut_slice()
            && let Some(Shape::Function {
                binders: 0,
                parameters,
                result,
                unsafe_,
                abi,
                variadic,
            }) = signature.concrete().map(|ty| types.get(ty))
        {
            // Output is declared on FnOnce. First check whether the
            // receiver and full input tuple supply it, then report a
            // remaining Fn or FnMut permission failure independently.
            let call_traits = self
                .checker
                .graph
                .call_traits
                .as_ref()
                .ok_or(Missing("call traits"))?;
            goal.definition =
                call_traits.definitions[crate::names::external::CallTrait::Once as usize];
            let terms = &mut self.scratch.terms;
            let inferred = terms.variable(Class::Any);
            let inputs: Vec<_> = types
                .lists
                .get(parameters)
                .iter()
                .copied()
                .map(Term::from)
                .collect();
            *signature = terms.defer_structure(
                Shape::Function {
                    binders: 0,
                    parameters: List::EMPTY,
                    result: inferred,
                    unsafe_,
                    abi,
                    variadic,
                },
                &inputs,
            );
            if matches!(self.prove_body_trait(site, &goal)?, Outcome::Proven(_)) {
                self.unify(inferred, result.into(), site)?;
            } else {
                return Err(self.checker.error(
                    site,
                    declarations::traits::projections::MISSING_VALIDATED_IMPLEMENTATION,
                ));
            }
        }
        Err(self.checker.error(site, UNSATISFIED))
    }

    pub(in crate::names::types::body) fn specialize_inherited_callable_quantifiers(
        &mut self,
        site: Site,
        owner: DefId,
        captures: &[Region],
    ) -> FactResult<()> {
        let typed = &mut self.checker.typed;
        let mut specialized = Vec::new();
        let quantifiers = typed.traits.inherited_callable_quantifiers(owner);
        let clauses = &typed
            .contracts
            .quantifiers
            .get()
            .ok_or(Missing("contract quantifiers"))?
            .clauses;
        for (index, &id) in quantifiers.iter().enumerate() {
            let mut clause = clauses[id.0 as usize];
            let original = clause;
            clause.substitute_outer(&mut typed.types, &mut self.scratch.substitutions, captures);
            if clause != original || !specialized.is_empty() {
                if specialized.is_empty() {
                    specialized.extend(
                        quantifiers[..index]
                            .iter()
                            .map(|&id| clauses[id.0 as usize]),
                    );
                }
                specialized.push(clause);
            }
        }
        if !specialized.is_empty() {
            self.scratch
                .trait_work
                .specialized_callable_quantifiers
                .get_or_insert_with(Box::default)
                .insert((site, owner), specialized);
        }
        Ok(())
    }

    pub(in crate::names::types::body) fn prove_inherited_callable_quantifiers(
        &mut self,
        site: Site,
        item: Term,
    ) -> Result<()> {
        let (item, Some(Shape::Item(owner, _, arguments, _))) = self.shape(item) else {
            return Ok(());
        };
        let count = self
            .checker
            .typed
            .traits
            .inherited_callable_quantifiers(owner)
            .len();
        if count == 0 {
            return Ok(());
        }
        let actuals = self
            .scratch
            .terms
            .item_arguments(&self.checker.typed.types, item, arguments);
        let mut inline = [Argument::Type(UNIT.into()); 4];
        let mut wide;
        let arguments = if let Some(inline) = inline.get_mut(..actuals.len()) {
            inline.copy_from_slice(actuals);
            inline
        } else {
            wide = actuals.to_vec();
            wide.as_mut_slice()
        };
        for argument in arguments.iter_mut() {
            *argument = match *argument {
                Argument::Type(ty) => self.finish_term(ty)?.into(),
                Argument::Const(value) => Argument::Const(self.scratch.terms.const_root(value)),
            };
        }
        let specialized = self
            .scratch
            .trait_work
            .specialized_callable_quantifiers
            .as_mut()
            .and_then(|work| work.remove(&(site, owner)));
        let trait_method = self.checker.typed.traits.method_traits.get(&owner).copied();
        let impl_owner = self.checker.inherent.methods.get(&owner).copied();
        for index in 0..count {
            let generics = &self.checker.generics;
            let typed = &mut self.checker.typed;
            let mut clause = specialized.as_ref().map_or_else(
                || typed.quantified(typed.traits.inherited_callable_quantifiers(owner)[index]),
                |clauses| clauses[index],
            );
            if matches!(clause.predicate, Predicate::ProjectionEq(..))
                && arguments.iter().all(|&argument| match argument {
                    Argument::Type(ty) => ty
                        .concrete()
                        .is_some_and(|ty| !typed.types.has_parameters(ty)),
                    Argument::Const(value) => value.is_closed(),
                })
            {
                self.prove_callable_projection_bound(
                    site,
                    owner,
                    clause,
                    arguments,
                    (None, ProjectionEqualityScope::CallableResultContract),
                )?;
                continue;
            }
            clause.predicate = Substitute::new(
                &mut typed.types,
                &mut self.scratch.terms,
                self.checker.graph,
                site,
                |parameter| {
                    function_argument(
                        generics,
                        trait_method,
                        impl_owner,
                        owner,
                        arguments,
                        parameter,
                    )
                },
            )
            .reuse(&mut self.scratch.call_substitution, |substitute| {
                substitute.apply_quantified_predicate(clause.predicate)
            })?;
            self.prove_quantified_clause(site, clause, true)?;
        }
        Ok(())
    }

    pub(in crate::names::types::body) fn has_scoped_callable_capability(&self, def: DefId) -> bool {
        let typed = &self.checker.typed;
        typed.contracts.quantifiers.get().is_some()
            && callable_quantifiers(typed, def, None)
                .any(|id| scoped_callable_capability(typed, typed.quantified(id)))
    }

    pub(in crate::names::types::body) fn infer_quantified_argument_context(
        &mut self,
        callee: Site,
        source: Site,
        def: DefId,
        (formal, expected): (DefId, Term),
        (item, arguments): (Term, store::List),
    ) -> Result<()> {
        let typed = &self.checker.typed;
        let actuals = self
            .scratch
            .terms
            .item_arguments(&typed.types, item, arguments);
        let actual = self.function_argument(def, actuals, formal);
        if self.checker.references.get(&callee) != Some(&def)
            || !matches!(actual, Some(Argument::Type(ty))
                if self.scratch.terms.root(ty) == self.scratch.terms.root(expected))
        {
            return Ok(());
        }
        let typed = &self.checker.typed;
        let specialized = self
            .scratch
            .generic_predicates
            .get(&(callee, def))
            .map(Vec::as_slice);
        let mut work = self
            .scratch
            .trait_work
            .quantified_argument_context
            .take()
            .unwrap_or_default();
        work.prepare(typed, def, callee, specialized);
        let first = work.clauses.partition_point(|&(key, _)| key < formal);
        if work
            .clauses
            .get(first)
            .is_none_or(|&(key, _)| key != formal)
        {
            self.scratch.trait_work.quantified_argument_context = Some(work);
            return Ok(());
        }
        let actual_source = (callee, item, arguments);
        if work.actual_source != Some(actual_source) {
            work.actuals.clear();
            work.actuals
                .extend_from_slice(self.scratch.terms.item_arguments(
                    &typed.types,
                    item,
                    arguments,
                ));
            work.actual_source = Some(actual_source);
        }
        let mut context = None;
        for &(_, clause) in work.clauses[first..]
            .iter()
            .take_while(|&&(key, _)| key == formal)
        {
            let candidate = self.probe_quantified_argument(
                callee,
                def,
                clause,
                expected,
                &work.actuals,
                (&mut work.lifetimes, &mut work.solver),
            )?;
            if let Some(candidate) = candidate
                && context
                    .replace(candidate)
                    .is_some_and(|prior| prior != candidate)
            {
                context = None;
                break;
            }
        }
        self.scratch.trait_work.quantified_argument_context = Some(work);
        if let Some(ty) = context {
            self.unify(expected, ty.into(), source)?;
        }
        Ok(())
    }

    fn probe_quantified_argument(
        &mut self,
        source: Site,
        def: DefId,
        clause: Clause,
        expected: Term,
        actuals: &[Argument],
        (lifetimes, solver): (&mut Vec<Region>, &mut TraitProof),
    ) -> Result<Option<TypeId>> {
        if self.checker.graph.has_source_sysroot()
            && let Predicate::Trait(application) = clause.predicate
            && matches!(
                self.checker.typed.types.get(application.subject),
                Shape::Projection(..)
            )
            && self.scratch.terms.find_root(expected).concrete().is_none()
        {
            // A bound on an associated result uses the inferred operand.
            // Prove it once the call has applied its operand types.
            return Ok(None);
        }
        if let Predicate::Trait(goal) = clause.predicate
            && goal.contains_projection(&self.checker.typed.types)
            && actuals.iter().any(|arg| match *arg {
                Argument::Type(term) => term.concrete().is_none(),
                Argument::Const(super::ConstArgument::Infer(_)) => true,
                Argument::Const(_) => false,
            })
        {
            // This optional function-pointer probe uses a symbolic predicate.
            // It cannot construct a projection over an open operand. The
            // actual higher-ranked obligation is checked after the arguments.
            return Ok(None);
        }
        let terms = self.scratch.terms.checkpoint();
        let types = self.checker.typed.types.checkpoint();
        let revision = self.checker.type_publication_revision();
        let result = (|| {
            // A closed instantiation can supply a function pointer type for
            // coercion. The completed call still proves the entire clause
            // under fresh universals in its own region scope.
            lifetimes.resize(clause.regions as usize, Region::Static);
            let Predicate::Trait(goal) = clause.open(
                &mut self.checker.typed.types,
                &mut self.scratch.substitutions,
                lifetimes,
            ) else {
                unreachable!();
            };
            let goal = self.apply_callable_trait(source, def, goal, (actuals, true))?;
            let assumptions = &self.scratch.trait_work.assumptions;
            if !matches!(
                solver.prove(
                    self.checker,
                    source,
                    &mut self.scratch.terms,
                    assumptions,
                    &goal,
                    None
                )?,
                Outcome::Proven(_)
            ) {
                return Ok(None);
            }
            let ty = self
                .scratch
                .terms
                .finish_known(&mut self.checker.typed.types, expected)
                .map_err(|failure| self.checker.error(source, failure.message()))?;
            Ok(ty.filter(|&ty| matches!(self.checker.typed.types.get(ty), Shape::Function { .. })))
        })();
        self.scratch.terms.resolve_checkpoint(terms, false);
        if !matches!(result, Ok(Some(_))) && revision == self.checker.type_publication_revision() {
            self.checker.typed.types.rewind(types);
        }
        result
    }

    pub(super) fn prove_ordered_callable_predicates(
        &mut self,
        site: Site,
        (def, signature, captures): (DefId, Term, store::List),
        actuals: &[Argument],
        goals: &[Application],
    ) -> Result<bool> {
        let typed = &self.checker.typed;
        if !self.checker.inspect_generics
            || typed.contracts.quantifiers.get().is_none()
            || goals.is_empty()
            || !goals
                .iter()
                .any(|goal| goal.contains_projection(&typed.types))
            || !actuals.iter().all(|&argument| match argument {
                Argument::Type(ty) => ty
                    .concrete()
                    .is_some_and(|ty| !typed.types.has_parameters(ty)),
                Argument::Const(value) => value.is_closed(),
            })
        {
            return Ok(false);
        }
        let mut ordered = self
            .scratch
            .trait_work
            .ordered_callable_proofs
            .take()
            .unwrap_or_default();
        let specialized = self.scratch.generic_predicates.get(&(site, def));
        let has_scoped_projection = if let Some(&known) = ordered
            .contracts
            .get(&def)
            .filter(|_| specialized.is_none())
        {
            known
        } else {
            let found = ordered.includes_scoped_projection(&typed.types, goals);
            if specialized.is_none() {
                ordered.contracts.insert(def, found);
            }
            found
        };
        if !has_scoped_projection {
            self.scratch.trait_work.ordered_callable_proofs = Some(ordered);
            return Ok(false);
        }
        ordered.predicates.clear();
        if let Some(specialized) = specialized {
            ordered.predicates.extend_from_slice(specialized);
        } else {
            ordered.predicates.extend(
                self.checker
                    .owner_predicates(def)
                    .iter()
                    .map(|&(_, predicate)| predicate),
            );
            ordered.predicates.extend(
                typed
                    .traits
                    .elaborated
                    .get(&def)
                    .into_iter()
                    .flatten()
                    .map(|&(_, predicate)| predicate),
            );
        }
        for &predicate in &ordered.predicates {
            match predicate {
                Predicate::Trait(goal) => {
                    let symbolic = ordered
                        .walk
                        .has_callable_projection(&self.checker.typed.types, goal.subject);
                    let goal = match self
                        .completed_header_receiver_goal(def, signature, captures, goal)
                    {
                        Some(receiver) => receiver,
                        None => self.apply_callable_trait(site, def, goal, (actuals, symbolic))?,
                    };
                    if !matches!(self.prove_body_trait(site, &goal)?, Outcome::Proven(_)) {
                        self.scratch.trait_work.pending.push((site, goal));
                    }
                }
                Predicate::ForAll(id) => {
                    self.prove_callable_quantified(site, def, id, actuals, Some(signature))?;
                }
                _ => {}
            }
        }
        ordered.calls.insert(site);
        self.scratch.trait_work.ordered_callable_proofs = Some(ordered);
        Ok(true)
    }

    pub(in crate::names::types::body) fn take_ordered_callable_proof(
        &mut self,
        site: Site,
    ) -> bool {
        self.scratch
            .trait_work
            .ordered_callable_proofs
            .as_mut()
            .is_some_and(|ordered| ordered.calls.remove(&site))
    }

    pub(in crate::names::types::body) fn prove_inherent_call_conditions(
        &mut self,
        site: Site,
        item: Term,
        receiver: (Term, bool),
    ) -> Result<()> {
        if self.prove_retained_callable_conditions(site, item)? {
            self.scratch
                .trait_work
                .ordered_callable_proofs
                .as_mut()
                .ok_or(Missing("ordered callable proofs"))?
                .receivers
                .insert(site, receiver);
        }
        Ok(())
    }

    pub(in crate::names::types::body) fn prove_retained_callable_conditions(
        &mut self,
        site: Site,
        item: Term,
    ) -> Result<bool> {
        if self
            .finish_scoped_callable_quantifiers(site, item)?
            .is_some()
        {
            let proofs = self
                .scratch
                .trait_work
                .ordered_callable_proofs
                .get_or_insert_with(Box::default);
            proofs.calls.insert(site);
            return Ok(true);
        }
        Ok(false)
    }

    pub(in crate::names::types::body) fn prove_completed_callable_inputs(
        &mut self,
        source: Site,
        item: Term,
    ) -> Result<()> {
        let typed = &self.checker.typed;
        if !self.checker.inspect_generics
            || typed.contracts.quantifiers.get().is_none()
            || !matches!(
                self.checker.syntax(source),
                Syntax::Name | Syntax::Applied(..) | Syntax::Path(..)
            )
            || self
                .scratch
                .trait_work
                .ordered_callable_proofs
                .as_ref()
                .is_some_and(|proofs| proofs.calls.contains(&source))
        {
            return Ok(());
        }
        let (item, Some(Shape::Item(def, _, arguments, _))) = self.shape(item) else {
            return Ok(());
        };
        let typed = &self.checker.typed;
        let specialized = self
            .scratch
            .generic_predicates
            .get(&(source, def))
            .map(Vec::as_slice);
        let mut scoped_inputs = false;
        let mut scoped_capability = false;
        for id in callable_quantifiers(typed, def, specialized) {
            if has_projected_quantifier(typed, id) {
                return Ok(());
            }
            if scoped_callable_capability(typed, typed.quantified(id)) {
                scoped_capability = true;
            } else {
                scoped_inputs |= has_scoped_callable_inputs(typed, id);
            }
        }
        if !scoped_inputs && !scoped_capability {
            return Ok(());
        }
        let terms = &self.scratch.terms;
        let arguments = terms.item_arguments(&typed.types, item, arguments);
        if !scoped_inputs
            && !arguments.iter().any(
                |argument| matches!(argument, Argument::Type(term) if term.concrete().is_none()),
            )
        {
            return Ok(());
        }
        let complete = arguments.iter().all(|&argument| match argument {
            Argument::Type(ty) => terms.find_root(ty).concrete().is_some_and(|ty| {
                !typed.types.has_parameters(ty) && !typed.types.contains_projection(ty)
            }),
            Argument::Const(value) => value.is_closed(),
        });
        if complete {
            // These inputs can be proved after the operands settle. The
            // generic item still publishes with the body's other callables.
            self.prove_retained_callable_conditions(source, item)?;
        }
        Ok(())
    }

    pub(in crate::names::types::body) fn retain_inherent_call_borrows(&mut self, site: Site) {
        let Some((base, mutable)) = self
            .scratch
            .trait_work
            .ordered_callable_proofs
            .as_mut()
            .and_then(|proofs| proofs.receivers.remove(&site))
        else {
            return;
        };
        let base = self.scratch.terms.root(base);
        if mutable {
            self.retain_receiver_shape(base, false);
        }
        self.retain_receiver_shape(base, mutable);
    }

    pub(in crate::names::types::body) fn projected_quantifier_callee(
        &self,
        site: Site,
    ) -> Option<Site> {
        let typed = &self.checker.typed;
        typed.contracts.quantifiers.get()?;
        let (callee, def) = self.quantified_callee(site)?;
        callable_quantifiers(
            typed,
            def,
            self.scratch
                .generic_predicates
                .get(&(callee, def))
                .map(Vec::as_slice),
        )
        .any(|id| has_projected_quantifier(typed, id))
        .then_some(callee)
    }

    pub(in crate::names::types::body) fn captured_result_callee(
        &self,
        site: Site,
    ) -> Option<(Site, DefId)> {
        let (callee, def) = self.quantified_callee(site)?;
        let projection = self.checker.captured_result_proof(def)?;
        let receiver = self.checker.projection_goal(projection).1.subject;
        Some((callee, self.checker.projection_goal(receiver).1.definition))
    }

    pub(in crate::names::types::body) fn quantified_callee(
        &self,
        site: Site,
    ) -> Option<(Site, DefId)> {
        let site = self.transparent(site);
        let callee = match self.checker.syntax(site) {
            Syntax::Call(callee, _) => self.transparent(site.child(callee)),
            Syntax::MethodCall(..) | Syntax::GenericMethodCall(..) => site,
            _ => return None,
        };
        Some((callee, *self.checker.references.get(&callee)?))
    }

    pub(in crate::names::types::body) fn callable_capability_scope(
        &self,
        site: Site,
    ) -> Option<(Site, bool)> {
        if !self.checker.inspect_generics
            || self.checker.typed.contracts.quantifiers.get().is_none()
        {
            return None;
        }
        let (callee, def) = self.quantified_callee(site)?;
        self.has_scoped_callable_capability(def).then(|| {
            let completed = self
                .scratch
                .trait_work
                .ordered_callable_proofs
                .as_ref()
                .is_some_and(|proofs| proofs.calls.contains(&callee));
            (callee, completed)
        })
    }

    pub(in crate::names::types::body) fn finish_scoped_callable_quantifiers(
        &mut self,
        site: Site,
        item: Term,
    ) -> Result<Option<Vec<Argument>>> {
        if !self.checker.inspect_traits || self.checker.typed.contracts.quantifiers.get().is_none()
        {
            return Ok(None);
        }
        let (item, Some(Shape::Item(def, signature, arguments, _))) = self.shape(item) else {
            return Ok(None);
        };
        let specialized = self
            .scratch
            .generic_predicates
            .get(&(site, def))
            .map(Vec::as_slice);
        let inspect_generics = self.checker.inspect_generics;
        let captured_projection = self
            .scratch
            .local_projections
            .captured_signature_calls
            .as_ref()
            .is_some_and(|calls| calls.sites.contains_key(&site));
        let typed = &mut self.checker.typed;
        let quantified = callable_quantifiers(typed, def, specialized);
        if !captured_projection
            && !quantified.clone().any(|id| {
                has_projected_quantifier(typed, id)
                    || inspect_generics && has_scoped_callable_inputs(typed, id)
            })
        {
            return Ok(None);
        }
        let mut work = self
            .scratch
            .trait_work
            .callable_quantifiers
            .take()
            .unwrap_or_default();
        // A cache hit needs only the clause IDs. Snapshot them on a miss
        // before canonicalizing the clause types in the shared type store.
        if work.written.iter().copied().eq(quantified.clone()) {
            drop(quantified);
        } else {
            work.written.clear();
            work.written.extend(quantified);
            work.prepare(typed, &mut self.scratch.substitutions);
        }
        let mut actuals = self
            .scratch
            .terms
            .item_arguments(&typed.types, item, arguments)
            .to_vec();
        for argument in &mut actuals {
            *argument = match *argument {
                Argument::Type(ty) => self.finish_term(ty)?.into(),
                Argument::Const(value) => Argument::Const(self.scratch.terms.const_root(value)),
            };
        }
        if work.unique.iter().any(|&id| {
            let clause = self.checker.typed.quantified(id);
            matches!(clause.predicate, Predicate::ProjectionEq(..))
                && self
                    .checker
                    .call_output_predicate(clause.predicate)
                    .is_some()
        }) && let (_, Some(Shape::Function { result, .. })) = self.shape(signature)
            && matches!(self.shape(result).1, Some(Shape::Aggregate(..)))
        {
            self.finish_term(result)?;
        }
        let proof = work.unique.iter().try_for_each(|&id| {
            self.prove_callable_quantified(site, def, id, &actuals, Some(signature))
        });
        self.scratch.trait_work.callable_quantifiers = Some(work);
        proof?;
        Ok(Some(actuals))
    }

    pub(in crate::names::types::body) fn finish_captured_signature_calls(&mut self) -> Result<()> {
        let Some(calls) = &self.scratch.local_projections.captured_signature_calls else {
            return Ok(());
        };
        // Complete the call scopes before publishing the items and their
        // operand coercions. Each indexed item still owns its type arguments.
        for index in 0..calls.items.len() {
            let entry = self
                .scratch
                .local_projections
                .captured_signature_calls
                .as_ref()
                .ok_or(Missing("captured signature calls"))?
                .items[index];
            let (site, item) = self.scratch.generic_items[entry as usize];
            if !self
                .scratch
                .trait_work
                .ordered_callable_proofs
                .as_ref()
                .is_some_and(|proofs| proofs.calls.contains(&site))
            {
                self.prove_retained_callable_conditions(site, item)?;
            }
        }
        Ok(())
    }

    pub(in crate::names::types::body) fn record_quantified_call_inputs(
        &mut self,
        call: Site,
        callee: Site,
        shape: Option<Shape<Term>>,
        arguments: usize,
    ) {
        if self.checker.for_lowir
            && arguments != 0
            && self.checker.typed.contracts.quantifiers.get().is_some()
            && let Some(Shape::Item(def, ..)) = shape
            && self
                .checker
                .owner_predicates(def)
                .iter()
                .any(|&(_, predicate)| matches!(predicate, Predicate::ForAll(_)))
        {
            self.scratch
                .trait_work
                .quantified_calls
                .get_or_insert_with(Box::default)
                .calls
                .insert(callee, call);
        }
    }

    pub(in crate::names::types::body) fn queue_quantified(&mut self, site: Site, id: QuantifierId) {
        self.queue_quantified_use(site, id, None);
    }

    pub(in crate::names::types::body) fn first_nominal_quantifiers(&mut self, ty: TypeId) -> bool {
        let types = &self.checker.typed.types;
        !self.checker.inspect_generics
            || self.const_query
            || types.has_regions(ty)
            || types.has_parameters(ty)
            || self
                .scratch
                .trait_work
                .closed_nominal_quantifiers
                .get_or_insert_with(Box::default)
                .insert(ty)
    }

    pub(in crate::names::types::body) fn queue_nominal_quantified(
        &mut self,
        site: Site,
        ty: TypeId,
        id: QuantifierId,
    ) {
        let nominal = (self.checker.inspect_generics && !self.const_query).then_some(ty);
        self.queue_quantified_use(site, id, nominal);
    }

    fn queue_quantified_use(
        &mut self,
        source: Site,
        clause: QuantifierId,
        nominal: Option<TypeId>,
    ) {
        self.scratch
            .trait_work
            .quantified
            .ensure()
            .push(QuantifiedUse {
                source,
                clause,
                nominal,
            });
    }

    pub(in crate::names::types::body) fn finish_quantified(&mut self) -> Result<()> {
        let Some(mut pending) = self.scratch.trait_work.quantified.take() else {
            return Ok(());
        };
        let mut next = 0;
        while let Some(&request) = pending.get(next) {
            let first = next;
            next += 1;
            let clause = self.checker.typed.quantified(request.clause);
            if request.nominal.is_some() && clause.regions != 0 {
                while pending.get(next).is_some_and(|step| {
                    step.nominal == request.nominal
                        && step.source == request.source
                        && self.checker.typed.quantified(step.clause).regions != 0
                }) {
                    next += 1;
                }
                self.prove_sourced_quantified_group(
                    request.source,
                    None,
                    pending[first..next].iter().map(|step| step.clause),
                )?;
            } else {
                self.prove_quantified(request.source, clause)?;
            }
        }
        pending.clear();
        self.scratch.trait_work.quantified.restore(pending);
        Ok(())
    }

    pub(in crate::names::types::body) fn prove_callable_quantified(
        &mut self,
        site: Site,
        def: DefId,
        id: QuantifierId,
        arguments: &[Argument],
        signature: Option<Term>,
    ) -> Result<()> {
        let mut clause = self.checker.typed.quantified(id);
        let retain_static = self.checker.inspect_generics
            && scoped_callable_capability(&self.checker.typed, clause);
        let call_output = self
            .checker
            .call_output_predicate(clause.predicate)
            .is_some();
        if self.checker.inspect_traits
            && clause.regions != 0
            && (retain_static || call_output || clause.projects_result(&self.checker.typed.types))
            && arguments.iter().all(|&argument| match argument {
                Argument::Type(ty) => ty
                    .concrete()
                    .is_some_and(|ty| call_output || !self.checker.typed.types.has_parameters(ty)),
                Argument::Const(value) => value.is_closed(),
            })
        {
            return self.prove_callable_projection_bound(
                site,
                def,
                clause,
                arguments,
                (signature, ProjectionEqualityScope::CallableQuantified),
            );
        }
        let generics = &self.checker.generics;
        let trait_method = self.checker.typed.traits.method_traits.get(&def).copied();
        let impl_owner = self.checker.inherent.methods.get(&def).copied();
        clause.substitute_arguments(
            &mut self.checker.typed.types,
            &mut self.scratch.terms,
            self.checker.graph,
            site,
            |parameter| {
                function_argument(
                    generics,
                    trait_method,
                    impl_owner,
                    def,
                    arguments,
                    parameter,
                )
            },
        )?;
        if self.checker.inspect_generics
            && clause.regions != 0
            && matches!(clause.predicate, Predicate::Trait(goal)
                if captures_callable_trait_argument(&self.checker.typed.types, goal))
        {
            self.retain_quantified_static_view(clause.predicate, (0, 0), true);
        }
        let first = (
            self.checker.typed.regions.len(),
            self.checker.typed.contracts.uses.len(),
        );
        let retain_assumption = impl_owner.is_some_and(|owner| {
            self.checker
                .owner_predicates(owner)
                .iter()
                .any(|&(_, predicate)| predicate == Predicate::ForAll(id))
        });
        self.prove_quantified_clause(site, clause, retain_assumption)?;
        let operand = self
            .scratch
            .trait_work
            .quantified_calls
            .as_mut()
            .and_then(|calls| {
                calls.operand(
                    self.checker,
                    site,
                    (def, id),
                    |parameter| {
                        function_argument(
                            &self.checker.generics,
                            trait_method,
                            impl_owner,
                            def,
                            arguments,
                            parameter,
                        )
                    },
                    &mut self.scratch.region_types,
                )
            });
        let intrinsic_object = self.checker.for_lowir
            && clause.regions != 0
            && matches!(clause.predicate, Predicate::Trait(goal)
                if matches!(self.checker.typed.types.get(goal.subject), Shape::Object(..)));
        let owner = if intrinsic_object {
            Some(site)
        } else {
            operand.or_else(|| {
                (self.checker.for_lowir
                    && matches!(
                        clause.predicate,
                        Predicate::Type(_, Region::Bound { depth: 0, .. })
                    ))
                .then_some(self.regions.root)
            })
        };
        if let Some(owner) = owner {
            // A quantified outlives debt follows the operand supplying its
            // lifetime. A debt without such an operand belongs to the body.
            for fact in &mut self.checker.typed.regions[first.0..] {
                if let RegionFact::Equal { source, .. } | RegionFact::AliasEqual { source, .. } =
                    fact
                {
                    *source = owner;
                }
            }
            for (_, source, predicate) in &mut self.checker.typed.contracts.uses[first.1..] {
                if matches!(predicate, Predicate::Region(..) | Predicate::Type(..)) {
                    *source = owner;
                }
            }
        }
        Ok(())
    }

    fn prove_callable_projection_bound(
        &mut self,
        site: Site,
        def: DefId,
        clause: Clause,
        arguments: &[Argument],
        (signature, scope): (Option<Term>, ProjectionEqualityScope),
    ) -> Result<()> {
        self.checker.spend_trait_work(site)?;
        let start = self.dispatch_proof_position()?;
        let first = self.regions.next.get();
        let mut inline = [Region::Erased; 4];
        let mut wide = Vec::new();
        let lifetimes =
            self.open_quantified_lifetimes(site, clause.regions, (&mut inline, &mut wide))?;
        let call_output = self.checker.call_output_predicate(clause.predicate);
        let closed = if matches!(clause.predicate, Predicate::ProjectionEq(..))
            && let Some(ty) = call_output
        {
            Some(self.call_output_comparison(site, ty, clause.regions, (def, arguments))?)
        } else {
            None
        };
        let generics = &self.checker.generics;
        let trait_method = self.checker.typed.traits.method_traits.get(&def).copied();
        let impl_owner = self.checker.inherent.methods.get(&def).copied();
        let graph = self.checker.graph;
        let argument = |parameter| {
            function_argument(
                generics,
                trait_method,
                impl_owner,
                def,
                arguments,
                parameter,
            )
        };
        let substitute = Substitute::new(
            &mut self.checker.typed.types,
            &mut self.scratch.terms,
            graph,
            site,
            argument,
        );
        let opened = clause.apply_projection_bound(
            substitute,
            &mut self.scratch.call_substitution,
            lifetimes,
        )?;
        let slot = |region| match region {
            Region::Pending(id) => id
                .get()
                .checked_sub(first)
                .filter(|&index| index < clause.regions),
            _ => None,
        };
        let captured = self.checker.quantified_signature_captures(def).is_some();
        if let Some(closed) = closed {
            self.checker.typed.types.intern(closed);
        } else if call_output.is_none() {
            self.retain_quantified_static_view(opened, (first, clause.regions), captured);
        }
        match opened {
            Predicate::ProjectionEq(left, right) => {
                self.prove_quantified_equality(site, (left, right), scope, UNSATISFIED)?;
            }
            Predicate::Type(ty, shorter) => {
                let ty = self.normalize_scoped_requirement(site, ty, (None, 1))?;
                self.require_predicate(site, Predicate::Type(ty, shorter));
            }
            Predicate::Capability(ty, cap, requirement_origin) => {
                let result = self.normalize_scoped_requirement(site, ty, (None, 1))?;
                let requirement_origin =
                    self.quantified_storage_cause(result, clause.regions, cap, requirement_origin);
                self.require_capability(site, result, cap, requirement_origin)?;
            }
            _ => unreachable!(),
        }
        let comparison =
            call_output.and_then(|_| self.scratch.trait_work.proof.call_output_comparison());
        if let Some(comparison) = comparison.filter(|_| start.is_some()) {
            let proof = self.checker.typed.contracts.dispatch_proofs.len();
            self.retain_dispatch_proof(site, start)?;
            self.checker
                .typed
                .contracts
                .scoped_proofs
                .get_or_insert_with(Box::default)
                .push_comparison(proof, clause.regions, comparison)?;
        } else {
            self.retain_quantified_proof(site, start, clause.regions, None)?;
        }
        if let Some(input) = self
            .scratch
            .tuple_call_inputs
            .as_mut()
            .and_then(|inputs| inputs.remove(&site))
        {
            self.finish_term(input)?;
        }
        if call_output.is_some()
            && (comparison.is_some() || matches!(opened, Predicate::ProjectionEq(..)))
        {
            return Ok(());
        }
        if call_output.is_some()
            && let Some(signature) = signature
        {
            self.finish_term(signature)?;
        }
        if scoped_callable_capability(&self.checker.typed, clause) {
            return Ok(());
        }
        rewrite(
            &mut self.checker.typed.types,
            &mut self.scratch.substitutions,
            opened,
            &|region, nesting| match region {
                Region::Bound { depth, .. } if depth >= nesting => shift(region, 1),
                _ => slot(region).map_or(region, |index| Region::Bound {
                    depth: nesting,
                    index,
                }),
            },
        );
        Ok(())
    }

    fn call_output_comparison(
        &mut self,
        site: Site,
        projection: TypeId,
        binders: u32,
        (def, arguments): (DefId, &[Argument]),
    ) -> Result<Shape<TypeId>> {
        let (member, goal) = self.checker.projection_goal(projection);
        let types = &mut self.checker.typed.types;
        let [Argument::Type(tuple)] = types.arguments.get(goal.arguments) else {
            unreachable!()
        };
        let tuple = tuple.resolved_type()?;
        // Build the structural key used to compare call results. The original
        // goal still opens its universals before checking the actual equality.
        let lifetimes = &mut self.scratch.call_binders;
        lifetimes.clear();
        lifetimes.resize(binders as usize, Region::Static);
        let graph = self.checker.graph;
        let generics = &self.checker.generics;
        let trait_method = self.checker.typed.traits.method_traits.get(&def).copied();
        let impl_owner = self.checker.inherent.methods.get(&def).copied();
        let argument = |parameter| {
            function_argument(
                generics,
                trait_method,
                impl_owner,
                def,
                arguments,
                parameter,
            )
        };
        let terms = &mut self.scratch.terms;
        let work = &mut self.scratch.call_substitution;
        let apply = |types: &mut Types, terms: &mut Terms, work: &mut _, ty| {
            Substitute::new(types, terms, graph, site, argument)
                .with_region_arguments(lifetimes)
                .reuse(work, |substitute| {
                    let term = substitute.apply(ty)?;
                    substitute.finish_term(term)
                })
        };
        let subject = apply(types, terms, work, goal.subject)?;
        let subject = self
            .scratch
            .substitutions
            .callable_comparison_shape(types, subject);
        let tuple = apply(types, terms, work, tuple)?;
        let arguments = types.arguments.intern(&[Argument::Type(tuple.into())]);
        Ok(Shape::Projection(member, subject, List::EMPTY, arguments))
    }

    fn retain_quantified_static_view(
        &mut self,
        opened: Predicate,
        (first, count): (u32, u32),
        captured: bool,
    ) {
        let types = &mut self.checker.typed.types;
        let scratch = &mut self.scratch.substitutions;
        // Retain the closed comparison shape separately from the proof
        // below, which still uses the caller captures and fresh universals.
        let static_inputs = |region, _| {
            if matches!(region, Region::Pending(id) if (first..first + count).contains(&id.get()) || captured)
            {
                Region::Static
            } else {
                region
            }
        };
        if let Predicate::ProjectionEq(left, right) = opened
            && matches!(types.get(right), Shape::Function { binders: 1.., .. })
        {
            rewrite(types, scratch, Predicate::WellFormed(left), &static_inputs);
            scratch.with_erased_callable_binders(|scratch| {
                rewrite(
                    types,
                    scratch,
                    Predicate::WellFormed(right),
                    &|region, nesting| match region {
                        Region::Bound { depth, .. } if depth < nesting => Region::Static,
                        _ => static_inputs(region, nesting),
                    },
                );
            });
        } else {
            rewrite(types, scratch, opened, &static_inputs);
        }
    }

    pub(in crate::names::types::body) fn prove_quantified(
        &mut self,
        site: Site,
        clause: Clause,
    ) -> Result<()> {
        self.prove_quantified_clause(site, clause, false)
    }

    fn prove_quantified_clause(
        &mut self,
        site: Site,
        clause: Clause,
        retain_assumption: bool,
    ) -> Result<()> {
        self.checker.spend_trait_work(site)?;
        let start = self.dispatch_proof_position()?;
        let mut inline = [Region::Erased; 4];
        let mut wide = Vec::new();
        let lifetimes =
            self.open_quantified_lifetimes(site, clause.regions, (&mut inline, &mut wide))?;
        let origin = GoalOrigin::Quantified {
            sourced: false,
            retain_assumption,
        };
        self.prove_opened_quantified(site, clause, lifetimes, (origin, None))?;
        if clause.regions != 0 {
            self.retain_quantified_proof(site, start, clause.regions, None)?;
        }
        Ok(())
    }

    pub(in crate::names::types::body) fn prove_sourced_quantified_group(
        &mut self,
        source: Site,
        defining_body: Option<Site>,
        clauses: impl Iterator<Item = QuantifierId>,
    ) -> Result<()> {
        let start = self.dispatch_proof_position()?;
        let mut groups = self
            .scratch
            .trait_work
            .quantified_binders
            .take()
            .unwrap_or_default();
        groups.clear();
        let first_step = if start.is_some() {
            let scoped = self
                .checker
                .typed
                .contracts
                .scoped_proofs
                .get_or_insert_with(Box::default);
            Some(u32::try_from(scoped.steps.len())?)
        } else {
            None
        };
        for id in clauses {
            self.checker.spend_trait_work(source)?;
            let clause = self.checker.typed.quantified(id);
            let (scope, open) = groups.scope(self.regions.next.get(), clause.regions)?;
            let opened = open.then(|| {
                self.allocate_quantified_lifetimes(source, clause.regions);
                self.regions.next
            });
            let origin = GoalOrigin::Quantified {
                sourced: true,
                retain_assumption: false,
            };
            self.prove_opened_quantified(
                source,
                clause,
                groups.lifetimes(scope),
                (origin, defining_body),
            )?;
            if let Some(end) = self.dispatch_proof_position()? {
                self.checker
                    .typed
                    .contracts
                    .scoped_proofs
                    .as_mut()
                    .ok_or(Missing("scoped proofs"))?
                    .steps
                    .push(Step {
                        source,
                        end,
                        scope,
                        opened,
                    });
            }
        }
        let source_blocks = if let Some(first) = first_step {
            let scoped = self
                .checker
                .typed
                .contracts
                .scoped_proofs
                .as_mut()
                .ok_or(Missing("scoped proofs"))?;
            Some(SourceBlocks {
                groups: scoped.add_groups(&groups)?,
                steps: first..u32::try_from(scoped.steps.len())?,
            })
        } else {
            None
        };
        self.scratch.trait_work.quantified_binders = Some(groups);
        self.retain_quantified_proof(self.regions.root, start, 0, source_blocks)?;
        Ok(())
    }

    fn retain_quantified_proof(
        &mut self,
        source: Site,
        start: Option<Position>,
        universals: u32,
        source_blocks: Option<SourceBlocks>,
    ) -> FactResult<()> {
        if start.is_some() {
            let proof = self.checker.typed.contracts.dispatch_proofs.len();
            self.retain_dispatch_proof(source, start)?;
            self.checker
                .typed
                .contracts
                .scoped_proofs
                .get_or_insert_with(Box::default)
                .push(proof, universals, source_blocks)?;
        }

        Ok(())
    }

    fn open_quantified_lifetimes<'a>(
        &mut self,
        site: Site,
        universals: u32,
        storage: (&'a mut [Region; 4], &'a mut Vec<Region>),
    ) -> FactResult<&'a [Region]> {
        let first = self.regions.next.get();
        self.allocate_quantified_lifetimes(site, universals);
        let slots = item_region_slots(universals as usize, storage, Region::Erased);
        for (slot, region) in slots.iter_mut().zip(first..self.regions.next.get()) {
            *slot = Region::Pending(
                NonZeroU32::new(region).ok_or(Missing("representable nonzero slot"))?,
            );
        }
        Ok(slots)
    }

    fn allocate_quantified_lifetimes(&mut self, site: Site, universals: u32) {
        for _ in 0..universals {
            self.regions.fresh(
                &mut self.checker.typed.regions,
                site,
                RegionOrigin::QuantifiedUniversal(1),
            );
        }
    }

    fn prove_opened_quantified(
        &mut self,
        site: Site,
        clause: Clause,
        lifetimes: &[Region],
        (origin, defining_body): (GoalOrigin, Option<Site>),
    ) -> Result<()> {
        let sourced = matches!(origin, GoalOrigin::Quantified { sourced: true, .. });
        let retain_captures = self.checker.inspect_generics
            && defining_body.is_some()
            && matches!(clause.predicate, Predicate::Trait(_))
            && self.retain_opaque_quantified_aliases(clause);
        let predicate = clause.open_with_captures(
            &mut self.checker.typed.types,
            &mut self.scratch.substitutions,
            lifetimes,
            retain_captures,
        );
        let first_use = self.checker.typed.contracts.uses.len();
        if matches!(predicate, Predicate::Type(..) | Predicate::Region(..)) {
            self.prepare_trait_assumptions()?;
            if self
                .scratch
                .trait_work
                .assumptions
                .assumes_quantified_outlives(&self.checker.typed, clause)
            {
                return Ok(());
            }
        }
        match predicate {
            Predicate::Trait(application) => {
                let mut goal = Goal::from_application(&self.checker.typed.types, application);
                if clause.regions != 0 || sourced {
                    goal.origin = Some(origin);
                }
                let subject = self.checker.typed.types.get(application.subject);
                let written_opaque =
                    self.checker.opaque_readiness.is_some() && matches!(subject, Shape::Opaque(..));
                let result_debts = defining_body
                    .filter(|_| self.checker.for_lowir && !written_opaque)
                    .map(|body| (body, self.checker.typed.contracts.uses.len()));
                if !matches!(self.prove_body_trait(site, &goal)?, Outcome::Proven(_)) {
                    return Err(self.callable_proof_failure(site, UNSATISFIED));
                }
                if let Some((body, first)) = result_debts {
                    // Implementation outlives conditions constrain the
                    // defining body's result. Header and projection equations
                    // keep the source of the written bound.
                    for (_, source, predicate) in &mut self.checker.typed.contracts.uses[first..] {
                        if *source == site
                            && matches!(predicate, Predicate::Region(..) | Predicate::Type(..))
                        {
                            *source = body;
                        }
                    }
                }
            }
            Predicate::ProjectionEq(left, right) => {
                let family = self
                    .checker
                    .family(self.checker.projection_goal(left).0)
                    .is_some();
                let scope = if self.checker.inspect_generics
                    && defining_body.is_some()
                    && let [Region::Pending(first), ..] = lifetimes
                    && !family
                {
                    self.retain_quantified_static_view(
                        predicate,
                        (first.get(), clause.regions),
                        false,
                    );
                    ProjectionEqualityScope::CallableQuantified
                } else {
                    ProjectionEqualityScope::Declaration {
                        depth: u32::from(clause.regions != 0),
                        preserve_witness: sourced && self.checker.inspect_generics,
                    }
                };
                if self.checker.inspect_generics
                    && defining_body.is_some()
                    && self.opaque_return.is_some()
                    && family
                    && let [Region::Pending(first), ..] = lifetimes
                {
                    self.retain_quantified_static_view(
                        predicate,
                        (first.get(), clause.regions),
                        false,
                    );
                }
                self.prove_quantified_equality(site, (left, right), scope, UNSATISFIED)?;
            }
            Predicate::Capability(ty, cap, requirement_origin) => {
                let ty = if self.checker.is_call_output(ty) {
                    self.normalize_scoped_requirement(
                        site,
                        ty,
                        (None, u32::from(clause.regions != 0)),
                    )?
                } else {
                    ty
                };
                let requirement_origin =
                    self.quantified_storage_cause(ty, clause.regions, cap, requirement_origin);
                self.require_capability(site, ty, cap, requirement_origin)?;
                if let Predicate::Capability(projected, ..) = predicate
                    && self.checker.is_call_output(projected)
                {
                    let types = &mut self.checker.typed.types;
                    rewrite(
                        types,
                        &mut self.scratch.substitutions,
                        predicate,
                        &|region, nesting| {
                            (0_u32..)
                                .zip(lifetimes.iter())
                                .find_map(|(index, &opened)| {
                                    (opened == region).then_some(Region::Bound {
                                        depth: nesting,
                                        index,
                                    })
                                })
                                .unwrap_or(region)
                        },
                    );
                }
            }
            Predicate::Type(ty, shorter) => {
                let depth = u32::from(clause.regions != 0);
                let ty = self.normalize_scoped_requirement(site, ty, (None, depth))?;
                self.require_predicate(site, Predicate::Type(ty, shorter));
            }
            _ => self.require_predicate(site, predicate),
        }
        if clause.regions != 0 && self.checker.for_lowir {
            self.record_quantified_bound_inputs(site, predicate, lifetimes);
            if self.checker.graph.has_source_sysroot() {
                self.discharge_quantified_callable_input(site, predicate, first_use)?;
            }
        }
        Ok(())
    }

    fn record_quantified_bound_inputs(
        &mut self,
        site: Site,
        predicate: Predicate,
        lifetimes: &[Region],
    ) {
        let [Region::Pending(slot), ..] = *lifetimes else {
            return;
        };
        let types = &self.checker.typed.types;
        let regions = &mut self.checker.typed.regions;
        let body = self.regions.root;
        for ty in quantified_bound_inputs(types, predicate) {
            regions.push(RegionFact::BoundInput {
                body,
                source: site,
                ty,
                first: slot,
            });
        }
    }

    fn discharge_quantified_callable_input(
        &mut self,
        site: Site,
        predicate: Predicate,
        first: usize,
    ) -> Result<()> {
        let types = &self.checker.typed.types;
        let inputs = match predicate {
            Predicate::Trait(goal) if self.checker.graph.source_call_trait(goal.definition) => {
                goal.arguments
            }
            Predicate::ProjectionEq(left, _)
                if matches!(types.get(left), Shape::Projection(member, ..)
                if self.checker.graph.callable_output_member() == Some(member)) =>
            {
                self.checker.projection_goal(left).1.arguments
            }
            _ => return Ok(()),
        };
        let [Argument::Type(input)] = *types.arguments.get(inputs) else {
            return Ok(());
        };
        let Some(input) = input.concrete() else {
            return Ok(());
        };
        let uses = &self.checker.typed.contracts.uses;
        if !uses[first..]
            .iter()
            .any(|&(_, _, row)| matches!(row, Predicate::WellFormed(_)))
        {
            return Ok(());
        }
        let normalized = self.normalize_required_type(site, input)?;
        // A higher-ranked callable is tested on well-formed argument
        // tuples. Discharge only the formation of that tuple within this
        // proof. The receiver and other requirements are still obligations.
        let uses = &mut self.checker.typed.contracts.uses;
        let mut next = first;
        for index in first..uses.len() {
            let row = uses[index];
            if !matches!(row.2, Predicate::WellFormed(ty) if ty == input || ty == normalized) {
                uses[next] = row;
                next += 1;
            }
        }
        uses.truncate(next);
        Ok(())
    }

    fn quantified_storage_cause(
        &self,
        ty: TypeId,
        binders: u32,
        capability: Capability,
        cause: CapabilityCause,
    ) -> CapabilityCause {
        if self.checker.for_lowir
            && binders != 0
            && capability == Capability::Sized
            && matches!(self.checker.typed.types.get(ty), Shape::Aggregate(..))
        {
            CapabilityCause::QuantifiedStorage
        } else {
            cause
        }
    }

    fn retain_opaque_quantified_aliases(&mut self, clause: Clause) -> bool {
        let work = &self.scratch.trait_work;
        if !work.has_universal_aliases() {
            return false;
        }
        let typed = &mut self.checker.typed;
        let mut aliased = clause;
        aliased.predicate = rewrite(
            &mut typed.types,
            &mut self.scratch.substitutions,
            clause.predicate,
            &|region, nesting| match region {
                Region::Bound { depth, index } if depth == nesting + 1 => {
                    let alias = work.universal_alias(Region::Bound { depth: 0, index });
                    if matches!(alias, Region::Pending(_)) {
                        alias
                    } else {
                        region
                    }
                }
                _ => region,
            },
        );
        if aliased == clause {
            return false;
        }
        // The body uses its aliases, while the scoped proof keeps the
        // enclosing capture's written coordinate.
        typed.intern_quantified(aliased);
        true
    }

    fn prove_quantified_equality(
        &mut self,
        site: Site,
        equation: (TypeId, TypeId),
        scope: ProjectionEqualityScope,
        failure: &'static str,
    ) -> Result<()> {
        let opaque_family = self.checker.inspect_generics
            && self.opaque_return.is_some()
            && self
                .checker
                .family(self.checker.projection_goal(equation.0).0)
                .is_some();
        self.prepare_trait_assumptions()?;
        let work = &mut self.scratch.trait_work;
        if !work.proof.check_projection_equality_at(
            self.checker,
            site,
            &work.assumptions,
            equation,
            Some(self.regions.next),
            scope,
        )? {
            return Err(self.checker.error(site, failure));
        }
        work.proof
            .publish_witnesses(site, &mut self.regions, &mut self.checker.typed.regions);
        for (left, right) in work.proof.equalities.drain(..) {
            self.checker.typed.regions.push(RegionFact::equality(
                self.regions.root,
                site,
                left,
                right,
            ));
        }
        if opaque_family {
            work.proof.requirements.dedup();
        }
        self.checker.typed.contracts.uses.extend(
            work.proof
                .requirements
                .drain(..)
                .map(|predicate| (self.regions.root, site, predicate)),
        );
        Ok(())
    }

    pub(in crate::names::types::body) fn has_open_callable_quantifiers(&self) -> bool {
        self.checker.typed.contracts.quantifiers.get().is_some()
            && !self.scratch.generic_items.is_empty()
    }

    /// Infer open type or const arguments on generic callables from their
    /// higher-ranked (`for<'a>`) trait bounds before non-quantified trait
    /// solving fails or item arguments are finalized. The full higher-ranked
    /// proof still runs with real universal lifetimes in `finish_generic_items`.
    pub(in crate::names::types::body) fn infer_callable_quantified_traits(
        &mut self,
    ) -> Result<bool> {
        if !self.has_open_callable_quantifiers() {
            return Ok(false);
        }
        self.prepare_trait_assumptions()?;
        let mut progress = false;
        let mut solver = TraitProof::default();
        let mut clauses = Vec::new();
        for index in 0..self.scratch.generic_items.len() {
            let (site, item) = self.scratch.generic_items[index];
            let (item, Some(Shape::Item(def, _, arguments, _))) = self.shape(item) else {
                continue;
            };
            if !self.item_has_open_arguments(item, arguments) {
                continue;
            }
            self.collect_quantified_trait_clauses(site, def, &mut clauses);
            if clauses.is_empty() {
                continue;
            }
            for &clause in &clauses {
                if self.infer_from_quantified_trait(
                    site,
                    def,
                    item,
                    arguments,
                    clause,
                    &mut solver,
                )? {
                    progress = true;
                }
            }
        }
        Ok(progress)
    }

    fn item_has_open_arguments(&mut self, item: Term, arguments: store::List) -> bool {
        let args: Vec<_> = self
            .scratch
            .terms
            .item_arguments(&self.checker.typed.types, item, arguments)
            .to_vec();
        let terms = &mut self.scratch.terms;
        args.into_iter().any(|argument| match argument {
            Argument::Type(ty) => terms.find_root(ty).concrete().is_none(),
            Argument::Const(value) => {
                matches!(terms.const_root(value), super::ConstArgument::Infer(_))
            }
        })
    }

    fn collect_quantified_trait_clauses(&self, site: Site, def: DefId, out: &mut Vec<Clause>) {
        out.clear();
        let typed = &self.checker.typed;
        let specialized = self
            .scratch
            .generic_predicates
            .get(&(site, def))
            .map(Vec::as_slice);
        let elaborated = if specialized.is_none() {
            typed.traits.elaborated.get(&def)
        } else {
            None
        }
        .into_iter()
        .flatten()
        .filter_map(|&(_, predicate)| match predicate {
            Predicate::ForAll(id) => Some(id),
            _ => None,
        });
        for id in callable_quantifiers(typed, def, specialized)
            .chain(elaborated)
            .chain(
                typed
                    .traits
                    .inherited_callable_quantifiers(def)
                    .iter()
                    .copied(),
            )
        {
            let clause = typed.quantified(id);
            if clause.regions != 0 && matches!(clause.predicate, Predicate::Trait(_)) {
                out.push(clause);
            }
        }
    }

    fn infer_from_quantified_trait(
        &mut self,
        site: Site,
        def: DefId,
        item: Term,
        arguments: store::List,
        clause: Clause,
        solver: &mut TraitProof,
    ) -> Result<bool> {
        let mut actuals = self
            .scratch
            .terms
            .item_arguments(&self.checker.typed.types, item, arguments)
            .to_vec();
        let mut still_open = false;
        for argument in &mut actuals {
            match argument {
                Argument::Type(ty) => {
                    *ty = self.scratch.terms.root(*ty);
                    still_open |= self
                        .scratch
                        .terms
                        .finish_known(&mut self.checker.typed.types, *ty)
                        .map_err(|failure| self.checker.error(site, failure.message()))?
                        .is_none();
                }
                Argument::Const(value) => {
                    *value = self.scratch.terms.const_root(*value);
                    still_open |= matches!(value, super::ConstArgument::Infer(_));
                }
            }
        }
        if !still_open {
            return Ok(false);
        }
        let sentinel = self.regions.next.get();
        let Some(end) = sentinel.checked_add(clause.regions) else {
            return Ok(false);
        };
        let end_witness = NonZeroU32::new(end).ok_or(Missing("representable nonzero slot"))?;
        let mut inline = [Region::Erased; 4];
        let mut wide = Vec::new();
        let lifetimes = item_region_slots(
            clause.regions as usize,
            (&mut inline, &mut wide),
            Region::Erased,
        );
        for (slot, id) in lifetimes.iter_mut().zip(sentinel..end) {
            *slot =
                Region::Pending(NonZeroU32::new(id).ok_or(Missing("representable nonzero slot"))?);
        }
        let mark = self.scratch.terms.checkpoint();
        let types_mark = self.checker.typed.types.checkpoint();
        let revision = self.checker.type_publication_revision();
        let result = (|| -> Result<bool> {
            let Predicate::Trait(opened) = clause.open(
                &mut self.checker.typed.types,
                &mut self.scratch.substitutions,
                lifetimes,
            ) else {
                return Ok(false);
            };
            let Some(goal) = self.instantiate_quantified_inference_goal(
                site,
                def,
                opened,
                &actuals,
                (sentinel, end_witness),
                solver,
            )?
            else {
                return Ok(false);
            };
            solver.start_body();
            let outcome = solver.prove(
                self.checker,
                site,
                &mut self.scratch.terms,
                &self.scratch.trait_work.assumptions,
                &goal,
                None,
            )?;
            Ok(matches!(outcome, Outcome::Proven(_) | Outcome::Partial)
                && !self.scratch.terms.preserves_bindings(&mark)
                && !TraitProof::arguments_contain_sentinel(
                    &self.checker.typed,
                    &self.scratch.terms,
                    &mut self.scratch.region_types,
                    &actuals,
                    sentinel,
                ))
        })();
        let keep = matches!(result, Ok(true));
        self.scratch.terms.resolve_checkpoint(mark, keep);
        if !keep && revision == self.checker.type_publication_revision() {
            self.checker.typed.types.rewind(types_mark);
        }
        result
    }

    fn instantiate_quantified_inference_goal(
        &mut self,
        site: Site,
        def: DefId,
        opened: Application,
        actuals: &[Argument],
        (sentinel, end_witness): (u32, NonZeroU32),
        solver: &mut TraitProof,
    ) -> Result<Option<Goal>> {
        let owner = self.generic_owner(def);
        let mut goal = Goal::from_application(&self.checker.typed.types, opened);
        let Some(subject) = self.instantiate_quantified_inference_type(
            site,
            owner,
            goal.subject.resolved_type()?,
            actuals,
            (sentinel, end_witness),
            solver,
        )?
        else {
            return Ok(None);
        };
        goal.subject = subject;
        for argument in &mut goal.arguments {
            *argument = match *argument {
                Argument::Type(ty) => {
                    let Some(ty) = self.instantiate_quantified_inference_type(
                        site,
                        owner,
                        ty.resolved_type()?,
                        actuals,
                        (sentinel, end_witness),
                        solver,
                    )?
                    else {
                        return Ok(None);
                    };
                    Argument::Type(ty)
                }
                Argument::Const(super::ConstArgument::Parameter(param)) => self
                    .function_argument(owner, actuals, param)
                    .unwrap_or(*argument),
                Argument::Const(_) => *argument,
            };
        }
        Ok(Some(goal))
    }

    fn instantiate_quantified_inference_type(
        &mut self,
        site: Site,
        owner: DefId,
        ty: TypeId,
        actuals: &[Argument],
        (sentinel, end_witness): (u32, NonZeroU32),
        solver: &mut TraitProof,
    ) -> Result<Option<Term>> {
        let generics = &self.checker.generics;
        let method = self.checker.typed.traits.method_traits.get(&owner).copied();
        let implementation = self.checker.inherent.methods.get(&owner).copied();
        let has_projection = self.checker.typed.types.contains_projection(ty);
        let mut projections = Vec::new();
        let applied = {
            let mut substitute = Substitute::new(
                &mut self.checker.typed.types,
                &mut self.scratch.terms,
                self.checker.graph,
                site,
                |parameter| {
                    function_argument(generics, method, implementation, owner, actuals, parameter)
                },
            );
            if has_projection {
                substitute = substitute.collect_projections(&mut projections);
            }
            substitute.apply_callable(ty, false, &mut self.scratch.call_substitution)?
        };
        if !projections.is_empty() {
            return Ok(solver
                .normalize_quantified_inference_projections(
                    (self.checker, site, &mut self.scratch.terms),
                    &self.scratch.trait_work.assumptions,
                    projections,
                    (sentinel, Some(end_witness), &mut self.scratch.region_types),
                )?
                .then_some(applied));
        }
        if !has_projection {
            return Ok(Some(applied));
        }
        let Some(concrete) = self
            .scratch
            .terms
            .finish_known(&mut self.checker.typed.types, applied)
            .map_err(|failure| self.checker.error(site, failure.message()))?
        else {
            return Ok(None);
        };
        if !self.checker.typed.types.contains_projection(concrete) {
            return Ok(Some(concrete.into()));
        }
        if self.checker.typed.types.has_regions(concrete)
            && (self.scratch.region_types.any_free_region(
                &self.checker.typed,
                concrete,
                |region| matches!(region, Region::Pending(id) if id.get() >= sentinel),
            ) || self.scratch.region_types.exhausted)
        {
            return Ok(None);
        }
        solver.start_body();
        let normalized = solver.normalize_required_type(
            self.checker,
            site,
            &self.scratch.trait_work.assumptions,
            concrete,
            (end_witness, None, 0),
        )?;
        Ok(Some(normalized.into()))
    }
}
