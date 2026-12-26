use super::{
    Annotation, Application, Argument, Assumptions, Checker, Children, DefId, GenericKind, Graph,
    HashMap, HashSet, Item, ItemKind, LifetimeMode, List, Missing, Namespace, NodeId, Predicate,
    Region, Result, Shape, Site, Syntax, Term, Terms, TraitProof, TraitTable, TypeEnvironment,
    TypeFlavor, TypeId, Types, UNIT, generics, is_lifetime, regions,
};
use crate::names::Kind;
use crate::names::external::CallTrait;
use crate::names::types::regions::quantified::{self, Clause};
use crate::names::types::store::{ObjectBound, ObjectInputs};

const PRINCIPAL: &str = "object requires exactly one principal trait";
const MISSING_EQUALITY: &str = "object requires an equality for each associated type";

impl Types {
    pub(in crate::names::types) fn object_clause(
        &mut self,
        subject: TypeId,
        bound: ObjectBound,
    ) -> Option<Clause> {
        let (regions, predicate) = match bound {
            ObjectBound::Principal(definition, inputs) => (
                inputs.binders,
                Predicate::Trait(Application {
                    definition,
                    subject,
                    lifetimes: inputs.lifetimes,
                    arguments: inputs.arguments,
                }),
            ),
            ObjectBound::Marker(definition) => (
                0,
                Predicate::Trait(Application {
                    definition,
                    subject,
                    lifetimes: List::EMPTY,
                    arguments: List::EMPTY,
                }),
            ),
            ObjectBound::Equality(member, inputs, result) => {
                let projection = self.intern(Shape::Projection(
                    member,
                    subject,
                    inputs.lifetimes,
                    inputs.arguments,
                ));
                (inputs.binders, Predicate::ProjectionEq(projection, result))
            }
            ObjectBound::InheritedMarker(_)
            | ObjectBound::Supertrait(..)
            | ObjectBound::SelfOutlives(_) => return None,
        };
        Some(Clause { regions, predicate })
    }
}

#[derive(Default)]
pub(in crate::names::types) struct Interface {
    pub(in crate::names::types) required: Vec<DefId>,
    pub(in crate::names::types) methods: Vec<DefId>,
    pub(in crate::names::types) incompatible: Option<(DefId, &'static str)>,
}

pub(in crate::names::types) const INTERFACE_ERRORS: &[&str] = &[
    "unsupported supertrait",
    "requires Self: Sized",
    "uses Self as a supertrait argument",
    "uses Self outside an associated projection or receiver",
    "has a generic associated type",
    "has an associated constant",
    "method has an unsupported Self requirement",
    "has an associated function without a receiver",
    "has a dispatchable generic method",
    "has a dispatchable opaque result",
    "uses Self outside its receiver",
    UNDISPATCHABLE,
];

const UNDISPATCHABLE: &str = "has a receiver that cannot be dispatched";

/// How a trait method's receiver lets an object call it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ObjectReceiver {
    /// The method has no `self` parameter.
    Absent,
    /// `self` of type `Self`, which a borrowed object cannot move.
    Value,
    /// A pointer to `Self` that a vtable slot can receive.
    Dispatchable,
    /// A receiver that cannot be rebuilt from an object's pointer.
    Undispatchable,
}

/// How a type expression mentions the trait's erased `Self` parameter.
#[derive(Clone, Copy, PartialEq, Eq)]
enum SelfUse {
    /// Neither bare `Self` nor an erased `Self` outside a projection subject.
    Clean,
    /// Bare `Self` itself (valid only as a direct projection subject).
    Direct,
    /// Uses `Self` in a position that is invalid for a dyn-compatible trait.
    Erased,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Parent {
    application: Application,
    binders: u32,
}

impl Parent {
    fn inputs(self) -> ObjectInputs {
        ObjectInputs {
            binders: self.binders,
            lifetimes: self.application.lifetimes,
            arguments: self.application.arguments,
        }
    }
}

#[derive(Default)]
struct ObjectContract {
    required: Vec<(DefId, Parent)>,
    equalities: HashMap<(DefId, ObjectInputs), Term>,
    deferred: bool,
    deferred_incompatible: bool,
    markers: Vec<DefId>,
    parents: Vec<Parent>,
    lifetimes: Vec<Region>,
}

impl Annotation<'_, '_> {
    pub(in crate::names::types::declarations) fn check_deferred_object_alias(
        &mut self,
        site: Site,
        def: DefId,
        expanded: TypeId,
    ) -> Result<()> {
        if self.checker.generics.has_deferred_object_alias(def) {
            if let Some(enclosing) = self.projection_alias {
                self.checker
                    .generics
                    .record_deferred_object_alias(enclosing);
            } else {
                self.checker
                    .check_object_type_compatibility(site, expanded)?;
            }
        }
        Ok(())
    }

    pub(in crate::names::types::declarations) fn lower_single_trait_object(
        &mut self,
        site: Site,
        default: Option<Region>,
    ) -> Result<Term> {
        self.checker.lint_bare_trait_object(site)?;
        self.lower_object_bounds(site, default, std::iter::once(Some((site, None, site))))
    }

    pub(in crate::names::types::declarations) fn lower_object_type(
        &mut self,
        site: Site,
        bounds: Children,
        default: Option<Region>,
    ) -> Result<Term> {
        self.check_erased_self_defaults(site, bounds)?;
        let graph = self.checker.graph;
        let file = graph.modules.file(site.file);
        let span = file.span(site.node);
        let explicit = file
            .source
            .spelling(span)
            .strip_prefix("dyn")
            .is_some_and(|tail| {
                tail.chars()
                    .next()
                    .is_none_or(|ch| !crate::identifier::is_continue(ch))
            });
        if !explicit {
            self.checker.lint_bare_trait_object(site)?;
        }
        let bounds = file.arena.children(bounds).map(|node| {
            let bound = site.child(node);
            match graph.syntax(bound) {
                Syntax::Bound(false, quantifier, path, _) => {
                    Some((bound, quantifier, bound.child(path)))
                }
                _ => None,
            }
        });
        self.lower_object_bounds(site, default, bounds)
    }

    fn object_application(
        &mut self,
        path: Site,
        definition: DefId,
        unquantified: bool,
        builtin_callable: bool,
        open_inputs: &mut Option<(DefId, Vec<Argument>)>,
    ) -> Result<(Application, Vec<Site>)> {
        if self.local && unquantified && !builtin_callable && self.checker.for_lowir {
            let (goal, written) = self.trait_path_goal(path, UNIT, definition, true)?;
            let types = &mut self.checker.typed.types;
            let application = goal
                .resolve(types, self.terms)
                .map_err(|failure| self.checker.error(path, failure.message()))?;
            let application = if let Some(application) = application {
                application
            } else {
                // Build the full object contract with formal type arguments.
                // Applying the open arguments afterwards preserves sharing
                // with inherited bounds and later uses of the object.
                *open_inputs = Some((definition, goal.arguments));
                Application {
                    subject: UNIT,
                    definition,
                    lifetimes: goal.lifetimes,
                    arguments: self.checker.typed.traits.identities[&definition].arguments,
                }
            };
            Ok((application, written))
        } else {
            self.trait_path_application(path, UNIT, definition, unquantified)
        }
    }

    fn lower_object_bounds(
        &mut self,
        site: Site,
        default: Option<Region>,
        bounds: impl Iterator<Item = Option<(Site, Option<Children>, Site)>>,
    ) -> Result<Term> {
        let mut principal = None;
        let mut open_inputs = None;
        let mut explicit = None;
        let mut markers = Vec::new();
        let mut equations = Vec::new();
        let mut constraints = Vec::new();
        let mut binder = None;
        let graph = self.checker.graph;
        let mut supplied = false;
        let mut alias_static = false;
        for bound in bounds {
            let Some((bound, quantifier, path)) = bound else {
                return Err(self.checker.error(site, PRINCIPAL));
            };
            if is_lifetime(self.checker, path) {
                if explicit.replace(path).is_some() || quantifier.is_some() {
                    return Err(self
                        .checker
                        .error(bound, "trait object cannot have multiple lifetime bounds"));
                }
                continue;
            }
            let quantifier = quantifier.filter(|&parameters| {
                self.checker
                    .children(bound, parameters)
                    .any(|parameter| graph.unwrapped(parameter).is_some())
            });
            let definition = self.checker.resolved_type(path).ok_or_else(|| {
                self.checker
                    .error(path, "object principal must be dyn compatible")
            })?;
            if self.checker.is_auto_trait(definition) {
                self.trait_application(path, UNIT, definition)?;
                markers.push(definition);
                continue;
            }
            if std::mem::replace(&mut supplied, true) {
                return Err(self.checker.error(path, PRINCIPAL));
            }
            if self.checker.graph.def(definition).kind == Kind::TraitAlias && quantifier.is_none() {
                let start = self.predicates.len();
                self.lower_trait_alias_bound(path, UNIT, definition, None)?;
                for (_, predicate) in self.predicates.drain(start..) {
                    match predicate {
                        Predicate::Trait(goal) if self.checker.is_auto_trait(goal.definition) => {
                            markers.push(goal.definition);
                        }
                        Predicate::Trait(goal) if principal.is_none() => {
                            principal = Some(Parent {
                                application: goal,
                                binders: 0,
                            });
                        }
                        Predicate::ProjectionEq(left, right) => {
                            equations.push((0, left, right.into()));
                        }
                        Predicate::Type(UNIT, Region::Static) => alias_static = true,
                        _ => return Err(self.checker.error(site, PRINCIPAL)),
                    }
                }
                continue;
            }
            let builtin_callable = graph.call_trait(definition).is_some();
            if builtin_callable && !self.checker.listing.callable_bounds {
                let frame = quantifier
                    .map(|parameters| self.checker.nominal_binder(bound, parameters))
                    .transpose()?;
                let application =
                    self.call_trait_application_with_binder(path, UNIT, definition, frame)?;
                principal = Some(Parent {
                    application,
                    binders: 0,
                });
                continue;
            }
            let output = if builtin_callable {
                Some(
                    graph
                        .callable_output_member()
                        .ok_or(Missing("callable output member"))?,
                )
            } else {
                self.check_call_bound_syntax(path, definition)?;
                self.source_call_bound_output(path, definition)
            };
            if let Some(output) = output {
                principal = Some(self.lower_source_object_callable(
                    bound,
                    path,
                    definition,
                    output,
                    quantifier,
                    &mut equations,
                )?);
                continue;
            }
            if !self.checker.typed.traits.schemas.contains_key(&definition) {
                let message = if self.checker.graph.def(definition).kind == Kind::BuiltinTrait {
                    "object principal must be dyn compatible"
                } else {
                    "bound requires a trait declaration"
                };
                return Err(self.checker.error(path, message));
            }
            if let Some(quantifier) = quantifier {
                let mut frame = self.checker.nominal_binder(bound, quantifier)?;
                frame.mode = LifetimeMode::Predicate;
                self.frames.push(frame);
            }
            // An omitted argument in `&mut dyn Trait` follows ordinary path
            // elision. Only the object lifetime defaults to the reference.
            let (application, written) = self.object_application(
                path,
                definition,
                quantifier.is_none(),
                builtin_callable,
                &mut open_inputs,
            )?;
            if quantifier.is_some() {
                binder = self.frames.pop();
            }
            principal = Some(Parent {
                application,
                binders: binder.as_ref().map_or(0, |frame| frame.next),
            });
            constraints = written;
        }
        if principal.is_none() && markers.is_empty() {
            return Err(self.checker.error(site, PRINCIPAL));
        }

        let defer_incompatible = self.projection_alias.is_some();
        let mut contract = if let Some(principal) = principal {
            self.checker
                .object_contract(site, principal, defer_incompatible)?
        } else {
            ObjectContract::default()
        };
        if contract.deferred_incompatible
            && let Some(alias) = self.projection_alias
        {
            self.checker.generics.record_deferred_object_alias(alias);
        }
        if alias_static {
            contract.lifetimes.push(Region::Static);
        }
        let lifetime = self.object_lifetime(site, explicit, default, &contract.lifetimes)?;
        let mut normalized = Vec::new();
        if let Some(principal) = principal {
            normalized.push(ObjectBound::Principal(
                principal.application.definition,
                principal.inputs(),
            ));
        }
        markers.sort_unstable();
        markers.dedup();
        normalized.extend(markers.into_iter().map(ObjectBound::Marker));
        contract.markers.sort_unstable();
        contract.markers.dedup();
        normalized.extend(
            contract
                .markers
                .iter()
                .copied()
                .map(ObjectBound::InheritedMarker),
        );
        normalized.extend(
            contract.parents.iter().map(|parent| {
                ObjectBound::Supertrait(parent.application.definition, parent.inputs())
            }),
        );
        for (binders, left, right) in equations {
            if let Shape::Projection(member, _, lifetimes, arguments) =
                self.checker.typed.types.get(left)
            {
                if right.concrete().is_none() {
                    contract.deferred = true;
                }
                contract.equalities.insert(
                    (
                        member,
                        ObjectInputs {
                            binders,
                            lifetimes,
                            arguments,
                        },
                    ),
                    right,
                );
            }
        }
        let has_binder_frame = binder.is_some();
        if let Some(frame) = binder {
            self.frames.push(frame);
        }
        let outer_binders = principal.map_or(0, |principal| principal.binders);
        let mut written = HashSet::default();
        for constraint in constraints {
            self.lower_object_equality(
                site,
                constraint,
                outer_binders,
                &mut contract,
                &mut written,
            )?;
        }
        if has_binder_frame {
            self.frames.pop();
        }
        if contract
            .required
            .iter()
            .any(|&(member, parent)| !contract.equalities.contains_key(&(member, parent.inputs())))
        {
            return Err(self.checker.error(site, MISSING_EQUALITY));
        }
        let mut bindings: Vec<_> = contract.equalities.into_iter().collect();
        bindings.sort_unstable_by_key(|&((member, inputs), _)| {
            (member, inputs.binders, inputs.lifetimes, inputs.arguments)
        });
        normalized.extend(
            bindings
                .into_iter()
                .map(|((member, inputs), result)| ObjectBound::Equality(member, inputs, result)),
        );
        let mut seen = HashSet::default();
        normalized.extend(
            contract
                .lifetimes
                .into_iter()
                .filter(|&region| seen.insert(region))
                .map(ObjectBound::SelfOutlives),
        );
        let object = self.publish_object_bounds(lifetime, normalized, contract.deferred)?;
        self.instantiate_object(site, object, open_inputs)
    }

    fn instantiate_object(
        &mut self,
        site: Site,
        object: Term,
        open_inputs: Option<(DefId, Vec<Argument>)>,
    ) -> Result<Term> {
        let Some((definition, arguments)) = open_inputs else {
            return Ok(object);
        };
        let Some(template) = object.concrete() else {
            return Err(self.checker.error(site, "type annotations needed"));
        };
        let generics = &self.checker.generics;
        generics::substitute::Substitute::new(
            &mut self.checker.typed.types,
            self.terms,
            self.checker.graph,
            site,
            |parameter| generics.argument(definition, &arguments, parameter),
        )
        .apply_once(template)
    }

    fn publish_object_bounds(
        &mut self,
        lifetime: Region,
        mut normalized: Vec<ObjectBound<Term>>,
        deferred: bool,
    ) -> Result<Term> {
        let types = &mut self.checker.typed.types;
        if normalized
            .iter()
            .any(|bound| bound.inputs().is_some_and(|inputs| inputs.binders != 0))
        {
            let mut substitutions = regions::substitute::Substituter::default();
            for bound in &mut normalized {
                *bound = lower_independent_object_bound(types, &mut substitutions, *bound);
            }
        }
        if deferred {
            // An inferred associated value shares the surrounding body's
            // terms. Keep its object inputs in the same arena as other
            // deferred objects until the pointee can constrain it.
            for bound in &mut normalized {
                *bound = bound.map(
                    |inputs| ObjectInputs {
                        arguments: self
                            .terms
                            .defer_object_arguments(types.arguments.get(inputs.arguments)),
                        ..inputs
                    },
                    |ty| ty,
                );
            }
            return Ok(self.terms.defer_object(lifetime, &normalized)?);
        }
        let normalized: Vec<_> = normalized
            .into_iter()
            .map(|bound| bound.map(|inputs| inputs, Term::canonical_type))
            .collect();
        let bounds = types.intern_object_bounds(&normalized);
        Ok(types.intern(Shape::Object(lifetime, bounds)).into())
    }

    fn lower_source_object_callable(
        &mut self,
        bound: Site,
        path: Site,
        definition: DefId,
        output: DefId,
        quantifier: Option<Children>,
        equations: &mut Vec<(u32, TypeId, Term)>,
    ) -> Result<Parent> {
        let previous = self.quantifier_frame;
        let depth = self.frames.len();
        if let Some(parameters) = quantifier {
            let mut frame = self.checker.nominal_binder(bound, parameters)?;
            frame.mode = LifetimeMode::Predicate;
            self.frames.push(frame);
            self.quantifier_frame = self.frames.len();
        } else {
            self.quantifier_frame = 0;
        }
        let start = self.predicates.len();
        let mut deferred_equations = Vec::new();
        let lowered = self.lower_object_call_trait_bound(
            (bound, path),
            UNIT,
            (definition, Some(output)),
            None,
            &mut deferred_equations,
        );
        self.quantifier_frame = previous;
        if lowered.is_err() {
            self.frames.truncate(depth);
        }
        lowered?;
        let binders = if quantifier.is_some() {
            self.frames
                .pop()
                .ok_or(Missing("callable object binder"))?
                .next
        } else {
            0
        };
        let mut principal = None;
        for (_, predicate) in self.predicates.drain(start..) {
            let (binders, predicate) = match predicate {
                Predicate::ForAll(clause) => {
                    let clause = self.checker.typed.quantified(clause);
                    (clause.regions, clause.predicate)
                }
                predicate => (binders, predicate),
            };
            match predicate {
                Predicate::Trait(application) => {
                    principal = Some(Parent {
                        application,
                        binders,
                    });
                }
                Predicate::ProjectionEq(left, right) => {
                    equations.push((binders, left, right.into()));
                }
                _ => unreachable!(),
            }
        }
        for (eq_binders, left, right) in deferred_equations {
            equations.push((eq_binders.unwrap_or(binders), left, right));
        }
        Ok(principal.ok_or(Missing("principal"))?)
    }

    fn object_lifetime(
        &mut self,
        site: Site,
        explicit: Option<Site>,
        default: Option<Region>,
        candidates: &[Region],
    ) -> Result<Region> {
        if let Some(explicit) = explicit {
            return self.lifetime(explicit, Some(explicit));
        }
        if candidates.contains(&Region::Static) {
            return Ok(Region::Static);
        }
        if let Some(default) = default {
            return Ok(default);
        }
        let eligible = |region| match region {
            Region::Bound { depth, index } => self
                .frames
                .iter()
                .rev()
                .nth(depth as usize)
                .is_some_and(|frame| {
                    self.signature_source.is_none()
                        || frame
                            .names
                            .values()
                            .any(|slot| slot.index == Some(index) && slot.predicate)
                }),
            _ => true,
        };
        let mut available = candidates
            .iter()
            .copied()
            .filter(|&region| eligible(region));
        if let Some(one) = available.next() {
            if available.any(|region| region != one) {
                return Err(self.checker.error(
                    site,
                    "ambiguous trait object lifetime requires an explicit bound",
                ));
            }
            return Ok(one);
        }
        // A function pointer in a local annotation still declares a
        // signature. Its owned object defaults to 'static, whereas an
        // explicit '_ follows the signature's lifetime elision rules.
        if self.local
            && !self.frames.last().is_some_and(|frame| {
                matches!(frame.mode, LifetimeMode::Input | LifetimeMode::Output)
            })
        {
            return self.lifetime(site, None);
        }
        Ok(Region::Static)
    }

    fn lower_object_equality(
        &mut self,
        site: Site,
        constraint: Site,
        outer_binders: u32,
        contract: &mut ObjectContract,
        written: &mut HashSet<(DefId, ObjectInputs)>,
    ) -> Result<()> {
        let Syntax::Constraint(name, Some(value), _) = self.checker.syntax(constraint) else {
            return Err(self.checker.error(
                constraint,
                "trait objects require associated type equalities",
            ));
        };
        let (_, name) = self.constraint_name(constraint.child(name))?;
        let mut found = contract
            .required
            .iter()
            .copied()
            .filter(|&(member, _)| self.checker.graph.def(member).name == name);
        let Some((member, parent)) = found.next() else {
            return Err(self
                .checker
                .error(constraint, "trait bound has no such associated type"));
        };
        if found.next().is_some() {
            return Err(self
                .checker
                .error(constraint, "ambiguous inherited associated type binding"));
        }
        let inputs = parent.inputs();
        if !written.insert((member, inputs)) {
            return Err(self.checker.error(
                site,
                "dynamic associated members must be unique and ordered",
            ));
        }
        let value = self.lower(constraint.child(value), 0)?;
        let Some(mut result) = value.concrete() else {
            if self.local && inputs.binders == 0 && outer_binders == 0 {
                contract.deferred = true;
                contract.equalities.insert((member, inputs), value);
                return Ok(());
            }
            return Err(self.checker.error(constraint, "type annotations needed"));
        };
        if inputs.binders != 0 && outer_binders == 0 {
            self.substitutions.reset();
            result = self.substitutions.rewrite(
                &mut self.checker.typed.types,
                result,
                0,
                &|region, nesting| match region {
                    Region::Bound { depth, .. } if depth >= nesting => {
                        regions::substitute::shift(region, 1)
                    }
                    _ => region,
                },
            );
        }
        if inputs.binders != 0 {
            self.checker
                .check_object_equality_regions(constraint, inputs, result)?;
        }
        contract.equalities.insert((member, inputs), result.into());
        Ok(())
    }
}

fn lower_independent_object_bound(
    types: &mut Types,
    substitutions: &mut regions::substitute::Substituter,
    bound: ObjectBound<Term>,
) -> ObjectBound<Term> {
    let Some(inputs) = bound.inputs().filter(|inputs| inputs.binders != 0) else {
        return bound;
    };
    // Rewrite the bound's inputs and any result under the same binder.
    let (definition, subject, open_result) = match bound {
        ObjectBound::Principal(definition, _) | ObjectBound::Supertrait(definition, _) => {
            (definition, UNIT, None)
        }
        ObjectBound::Equality(member, _, result) => match result.concrete() {
            Some(concrete) => (types.declaring_trait(member), concrete, None),
            None => (types.declaring_trait(member), UNIT, Some(result)),
        },
        _ => unreachable!(),
    };
    let clause = Clause {
        regions: inputs.binders,
        predicate: Predicate::Trait(Application {
            definition,
            subject,
            lifetimes: inputs.lifetimes,
            arguments: inputs.arguments,
        }),
    };
    match clause.independent(types, substitutions) {
        Some(Predicate::Trait(application)) => {
            if open_result.is_some() {
                return bound;
            }
            bound.map(
                |_| ObjectInputs {
                    binders: 0,
                    lifetimes: application.lifetimes,
                    arguments: application.arguments,
                },
                |_| application.subject.into(),
            )
        }
        None if inputs.binders > 1 => {
            // A bound slot's name and declaration order are immaterial.
            // Number only used locals, in input order, and apply the same
            // permutation to the associated result under this binder.
            let slots = std::cell::RefCell::new(HashMap::default());
            let rename = |region, nesting| {
                if let Region::Bound { depth, index } = region
                    && depth == nesting
                {
                    let mut slots = slots.borrow_mut();
                    let next = crate::arena_index::offset(slots.len());
                    Region::Bound {
                        depth,
                        index: *slots.entry(index).or_insert(next),
                    }
                } else {
                    region
                }
            };
            substitutions.reset();
            let lifetimes = substitutions.regions(types, inputs.lifetimes, 0, &rename);
            let arguments = substitutions.arguments(types, inputs.arguments, 0, &rename);
            let result = open_result
                .unwrap_or_else(|| substitutions.rewrite(types, subject, 0, &rename).into());
            let binders = crate::arena_index::offset(slots.into_inner().len());
            bound.map(
                |_| ObjectInputs {
                    binders,
                    lifetimes,
                    arguments,
                },
                |_| result,
            )
        }
        None => bound,
        _ => unreachable!(),
    }
}

impl ObjectContract {
    fn insert_equation(&mut self, types: &Types, binders: u32, left: TypeId, right: TypeId) {
        if let Shape::Projection(member, UNIT, lifetimes, arguments) = types.get(left) {
            self.equalities.insert(
                (
                    member,
                    ObjectInputs {
                        binders,
                        lifetimes,
                        arguments,
                    },
                ),
                right.into(),
            );
        }
    }
}

impl Checker<'_> {
    pub(in crate::names::types) fn portable_object_views(
        &mut self,
        source: Site,
        bounds: List,
    ) -> Result<Vec<List>> {
        let mut views = Vec::new();
        let count = self.typed.types.object_bound_list(bounds).len();
        let mut rows = Vec::new();
        for index in 0..count {
            let ObjectBound::Supertrait(definition, inputs) =
                self.typed.types.object_bound_list(bounds)[index]
            else {
                continue;
            };
            let root = Parent {
                application: Application {
                    definition,
                    subject: UNIT,
                    lifetimes: inputs.lifetimes,
                    arguments: inputs.arguments,
                },
                binders: inputs.binders,
            };
            let contract = self.object_contract(source, root, false)?;
            rows.clear();
            rows.push(ObjectBound::Principal(definition, inputs));
            rows.extend(contract.parents.iter().map(|parent| {
                ObjectBound::Supertrait(parent.application.definition, parent.inputs())
            }));
            // The view needs the same receiver ABI and inherited slot order.
            // Its lifetime and auto-trait permissions stay with the typed reference.
            views.push(self.typed.types.intern_object_bounds(&rows));
        }
        Ok(views)
    }

    fn object_contract(
        &mut self,
        source: Site,
        root: Parent,
        defer_incompatible: bool,
    ) -> Result<ObjectContract> {
        let mut contract = ObjectContract::default();
        let mut seen = HashSet::default();
        let mut pending = vec![root];
        while let Some(parent) = pending.pop() {
            if !seen.insert(parent) {
                continue;
            }
            self.spend_trait_work(source)?;
            let goal = parent.application;
            if self.is_auto_trait(goal.definition) {
                contract.markers.push(goal.definition);
                continue;
            }
            if parent != root {
                contract.parents.push(parent);
            }
            if defer_incompatible {
                self.prepare_object_interface(goal.definition)?;
                if self
                    .typed
                    .traits
                    .object_interfaces
                    .as_ref()
                    .ok_or(Missing("object interfaces"))?[&goal.definition]
                    .incompatible
                    .is_some()
                {
                    contract.deferred_incompatible = true;
                }
            } else {
                self.check_object_interface(source, goal.definition)?;
            }
            let interfaces = self
                .typed
                .traits
                .object_interfaces
                .as_ref()
                .ok_or(Missing("object interfaces"))?;
            contract.required.extend(
                interfaces[&goal.definition]
                    .required
                    .iter()
                    .map(|&member| (member, parent)),
            );
            if let Some(kind) = self.graph.call_trait(goal.definition) {
                if let Some(next) = CallTrait::ALL.get(kind as usize + 1) {
                    let definition = self
                        .graph
                        .call_traits
                        .as_ref()
                        .ok_or(Missing("call traits"))?
                        .definitions[*next as usize];
                    pending.push(Parent {
                        application: Application { definition, ..goal },
                        ..parent
                    });
                }
                continue;
            }
            self.require_trait_environment(goal.definition)?;
            let schema = self.typed.traits.schemas[&goal.definition];
            let formal = self.typed.traits.identities[&goal.definition].subject;
            let lifetimes = self.typed.types.region_lists.get(goal.lifetimes).to_vec();
            let arguments = self.typed.types.arguments.get(goal.arguments).to_vec();
            let predicates = self.owner_predicates(goal.definition).to_vec();
            let parents = self
                .typed
                .traits
                .supertraits
                .get(&goal.definition)
                .cloned()
                .unwrap_or_default();
            let mut environment = TypeEnvironment::new(
                self,
                source,
                (schema.self_def, UNIT),
                goal.definition,
                &lifetimes,
                &arguments,
            );
            for (_, inherited) in parents {
                pending.push(Parent {
                    application: environment.application(inherited)?,
                    ..parent
                });
            }
            for (_, predicate) in predicates {
                match predicate {
                    Predicate::ForAll(id) => {
                        let clause = environment.quantified_clause(id)?;
                        let clause = merge_binders(environment.checker, parent.binders, clause);
                        match clause.predicate {
                            Predicate::Trait(application) if application.subject == UNIT => {
                                pending.push(Parent {
                                    application,
                                    binders: clause.regions,
                                });
                            }
                            Predicate::ProjectionEq(left, right) => {
                                contract.insert_equation(
                                    &environment.checker.typed.types,
                                    clause.regions,
                                    left,
                                    right,
                                );
                            }
                            _ => {}
                        }
                    }
                    Predicate::Type(subject, region) if subject == formal => {
                        match environment.region(region) {
                            Region::Bound { depth: 0, .. } if parent.binders != 0 => {}
                            Region::Bound { depth, index } if parent.binders != 0 => {
                                contract.lifetimes.push(Region::Bound {
                                    depth: depth - 1,
                                    index,
                                });
                            }
                            region => contract.lifetimes.push(region),
                        }
                    }
                    Predicate::Trait(inherited) if inherited.subject == formal => {
                        pending.push(Parent {
                            application: environment.application(inherited)?,
                            ..parent
                        });
                    }
                    Predicate::ProjectionEq(left, right) => {
                        let left = environment.ty(left)?;
                        let right = environment.ty(right)?;
                        contract.insert_equation(
                            &environment.checker.typed.types,
                            parent.binders,
                            left,
                            right,
                        );
                    }
                    _ => {}
                }
            }
        }
        Ok(contract)
    }

    fn check_object_equality_regions(
        &self,
        site: Site,
        inputs: ObjectInputs,
        result: TypeId,
    ) -> Result<()> {
        let mut walk = regions::types::Walk::default();
        let regions = self.typed.types.region_lists.get(inputs.lifetimes);
        let mut used = HashSet::default();
        used.extend(regions.iter().copied());
        for &argument in self.typed.types.arguments.get(inputs.arguments) {
            if let Argument::Type(ty) = argument {
                used.extend(
                    walk.summary(&self.typed, ty.resolved_type()?)
                        .free
                        .iter()
                        .copied(),
                );
            }
        }
        if walk.summary(&self.typed, result).free.iter().any(|region| {
            matches!(region, Region::Bound { depth: 0, .. }) && !used.contains(region)
        }) {
            return Err(self.error(
                site,
                "object associated result lifetime is unconstrained by its parent inputs",
            ));
        }
        Ok(())
    }

    pub(in crate::names::types::declarations) fn check_object_type_compatibility(
        &mut self,
        source: Site,
        root: TypeId,
    ) -> Result<()> {
        let mut work = vec![root];
        let mut seen = HashSet::default();
        while let Some(ty) = work.pop() {
            if !seen.insert(ty) {
                continue;
            }
            match self.typed.types.get(ty) {
                Shape::Object(_, bounds) => {
                    let entries = self.typed.types.object_bound_list(bounds).to_vec();
                    for entry in entries {
                        match entry {
                            ObjectBound::Principal(def, inputs)
                            | ObjectBound::Supertrait(def, inputs) => {
                                self.check_object_interface(source, def)?;
                                for &arg in self.typed.types.arguments.get(inputs.arguments) {
                                    if let Argument::Type(arg_ty) = arg
                                        && let Some(arg_ty) = arg_ty.concrete()
                                    {
                                        work.push(arg_ty);
                                    }
                                }
                            }
                            ObjectBound::Equality(_, inputs, result) => {
                                work.push(result);
                                for &arg in self.typed.types.arguments.get(inputs.arguments) {
                                    if let Argument::Type(arg_ty) = arg
                                        && let Some(arg_ty) = arg_ty.concrete()
                                    {
                                        work.push(arg_ty);
                                    }
                                }
                            }
                            ObjectBound::Marker(_)
                            | ObjectBound::InheritedMarker(_)
                            | ObjectBound::SelfOutlives(_) => {}
                        }
                    }
                }
                Shape::Aggregate(_, _, _, args)
                | Shape::Opaque(_, _, _, args)
                | Shape::Item(_, _, args, _) => {
                    for &arg in self.typed.types.arguments.get(args) {
                        if let Argument::Type(arg_ty) = arg
                            && let Some(arg_ty) = arg_ty.concrete()
                        {
                            work.push(arg_ty);
                        }
                    }
                }
                Shape::Projection(_, subject, _, args) => {
                    work.push(subject);
                    for &arg in self.typed.types.arguments.get(args) {
                        if let Argument::Type(arg_ty) = arg
                            && let Some(arg_ty) = arg_ty.concrete()
                        {
                            work.push(arg_ty);
                        }
                    }
                }
                Shape::Reference(_, _, child)
                | Shape::Pointer(_, child)
                | Shape::Slice(child)
                | Shape::Array(child, _)
                | Shape::DependentArray(child, _) => work.push(child),
                Shape::Tuple(children) => {
                    work.extend(self.typed.types.lists.get(children));
                }
                Shape::Function {
                    parameters, result, ..
                } => {
                    work.extend(self.typed.types.lists.get(parameters));
                    work.push(result);
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn check_object_interface(&mut self, source: Site, definition: DefId) -> Result<()> {
        self.prepare_object_interface(definition)?;
        if let Some((def, reason)) = self
            .typed
            .traits
            .object_interfaces
            .as_ref()
            .ok_or(Missing("object interfaces"))?[&definition]
            .incompatible
        {
            let ordinal =
                super::super::super::store::declaration_number(def, &self.typed.generic_parameters);
            return Err(self.error(
                source,
                format!("trait is not dyn compatible: definition {ordinal}: {reason}"),
            ));
        }
        Ok(())
    }

    pub(in crate::names::types) fn prepare_object_interface(
        &mut self,
        definition: DefId,
    ) -> Result<()> {
        let cache = self
            .typed
            .traits
            .object_interfaces
            .get_or_insert_with(Box::default);
        if !cache.contains_key(&definition) {
            let interface = self.object_interface(definition)?;
            self.typed
                .traits
                .object_interfaces
                .as_mut()
                .ok_or(Missing("object interfaces"))?
                .insert(definition, interface);
        }
        Ok(())
    }

    pub(in crate::names::types) fn multiple_upcast_supertraits(
        &mut self,
        definition: DefId,
        compatible: &mut HashMap<DefId, bool>,
    ) -> Result<bool> {
        let mut direct = self.direct_upcast_supertraits(definition)?;
        direct.sort_unstable_by_key(|&(binders, application)| {
            (
                application.definition,
                binders,
                application.lifetimes.raw(),
                application.arguments.raw(),
            )
        });
        direct.dedup();
        if direct.len() < 2 {
            return Ok(false);
        }
        let mut seen = HashSet::default();
        let mut pending = vec![definition];
        while let Some(def) = pending.pop() {
            if !seen.insert(def) {
                continue;
            }
            match compatible.get(&def) {
                Some(true) => continue,
                Some(false) => {
                    compatible.insert(definition, false);
                    return Ok(false);
                }
                None => {}
            }
            self.prepare_object_interface(def)?;
            if self
                .typed
                .traits
                .object_interfaces
                .as_ref()
                .ok_or(Missing("object interfaces"))?[&def]
                .incompatible
                .is_some()
            {
                compatible.insert(def, false);
                compatible.insert(definition, false);
                return Ok(false);
            }
            if def == definition {
                pending.extend(direct.iter().map(|&(_, parent)| parent.definition));
            } else {
                pending.extend(
                    self.direct_upcast_supertraits(def)?
                        .into_iter()
                        .map(|(_, parent)| parent.definition),
                );
            }
        }
        compatible.extend(seen.into_iter().map(|def| (def, true)));
        Ok(true)
    }

    pub(super) fn direct_upcast_supertraits(
        &mut self,
        definition: DefId,
    ) -> Result<Vec<(u32, Application)>> {
        use crate::names::source_bindings::Role;

        self.require_trait_environment(definition)?;
        let Some(identity) = self.typed.traits.identities.get(&definition) else {
            return Ok(Vec::new());
        };
        let subject = identity.subject;
        let parents = self
            .typed
            .traits
            .supertraits
            .get(&definition)
            .into_iter()
            .flatten();
        let predicates = self
            .owner_predicates(definition)
            .iter()
            .filter_map(|&(_, predicate)| match predicate {
                Predicate::Trait(parent) => Some((0, parent)),
                Predicate::ForAll(id) => {
                    let clause = self.typed.quantified(id);
                    match clause.predicate {
                        Predicate::Trait(parent) => Some((clause.regions, parent)),
                        _ => None,
                    }
                }
                _ => None,
            });
        let sizing = [
            self.graph.role(Role::PointeeSized),
            self.graph.role(Role::MetaSized),
        ];
        Ok(parents
            .map(|&(_, parent)| (0, parent))
            .chain(predicates)
            .filter(|&(_, parent)| {
                parent.subject == subject
                    && !self.is_auto_trait(parent.definition)
                    && !sizing.contains(&Some(parent.definition))
            })
            .collect())
    }

    fn object_interface(&mut self, definition: DefId) -> Result<Interface> {
        let mut interface = Interface::default();
        if self.graph.call_trait(definition).is_some() && (self.for_lowir || self.listing.types) {
            interface.methods.push(definition);
            return Ok(interface);
        }
        let Some(&schema) = self.typed.traits.schemas.get(&definition) else {
            interface.incompatible = Some((definition, "unsupported supertrait"));
            return Ok(interface);
        };
        let Some(source) = self.graph.def(definition).site else {
            interface.incompatible = Some((definition, "unsupported supertrait"));
            return Ok(interface);
        };
        let graph = self.graph;
        let arena = &graph.modules.file(source.file).arena;
        let item = self.item(source);
        let ItemKind::Trait { bounds, items, .. } = item.kind else {
            unreachable!()
        };
        let (where_clause, generics) = (item.where_clause, item.generics);
        if self.has_object_sized_bound(source, bounds)
            || self.object_sized_opt_out(source, item, schema.self_def)
        {
            interface.incompatible = Some((definition, "requires Self: Sized"));
            return Ok(interface);
        }
        for node in arena.children(bounds) {
            if self.object_uses_erased_self(source.child(node), schema.self_def, true)? {
                interface.incompatible = Some((definition, "uses Self as a supertrait argument"));
                return Ok(interface);
            }
        }
        for clause in arena.children(where_clause) {
            let clause = source.child(clause);
            let Syntax::Where(_, _, clause_bounds) = self.syntax(clause) else {
                continue;
            };
            for bound in arena.children(clause_bounds) {
                if self.object_uses_erased_self(clause.child(bound), schema.self_def, true)? {
                    interface.incompatible = Some((
                        definition,
                        "uses Self outside an associated projection or receiver",
                    ));
                    return Ok(interface);
                }
            }
        }
        for parameter in arena.children(generics) {
            let Some(parameter) = graph.unwrapped(source.child(parameter)) else {
                continue;
            };
            let Syntax::Generic(id) = self.syntax(parameter) else {
                continue;
            };
            let generic = &graph.modules.file(parameter.file).arena.items.generics[id as usize];
            let param_arena = &graph.modules.file(parameter.file).arena;
            for bound in param_arena.children(generic.bounds) {
                if self.object_uses_erased_self(parameter.child(bound), schema.self_def, true)? {
                    interface.incompatible = Some((
                        definition,
                        "uses Self outside an associated projection or receiver",
                    ));
                    return Ok(interface);
                }
            }
        }
        let mut items = arena.children(items);
        let mut parents = Vec::new();
        loop {
            let Some(node) = items.next() else {
                let Some(parent) = parents.pop() else {
                    break;
                };
                items = parent;
                continue;
            };
            let Some(member) = graph.unwrapped(source.child(node)) else {
                continue;
            };
            let Syntax::Item(record, _) = self.syntax(member) else {
                continue;
            };
            // The record lives in the graph, so the receiver check below can
            // load impls while it is borrowed.
            let item = &graph.modules.file(member.file).arena.items.records[record.0 as usize];
            if let ItemKind::MacroInvocation(node) = item.kind
                && let Syntax::Expansion(expanded, _) = self.syntax(member.child(node))
            {
                parents.push(std::mem::replace(&mut items, arena.children(expanded)));
                continue;
            }
            let Some(name) = item.name else { continue };
            let file = self.graph.modules.file(member.file);
            let name = self
                .graph
                .names
                .find(file.source.spelling(name))
                .ok_or(Missing("find"))?;
            let opt_out = self.object_sized_opt_out(member, item, schema.self_def);
            let generics = self.children(member, item.generics).len() != 0;
            match &item.kind {
                ItemKind::TypeAlias(..) if !opt_out => {
                    let def = self
                        .typed
                        .traits
                        .results()?
                        .declaration(definition, name)
                        .ok_or(Missing("trait declaration"))?;
                    if generics {
                        interface.incompatible = Some((def, "has a generic associated type"));
                        break;
                    }
                    interface.required.push(def);
                }
                ItemKind::Const(..) => {
                    interface.incompatible = Some((definition, "has an associated constant"));
                    break;
                }
                ItemKind::Function {
                    parameters,
                    result,
                    qualifiers,
                    ..
                } if !opt_out => {
                    let def = self
                        .graph
                        .binding(crate::names::Key {
                            context: 0,
                            scope: self
                                .graph
                                .def(definition)
                                .members
                                .ok_or(Missing("members"))?,
                            name,
                            namespace: Namespace::Value,
                        })
                        .map_or(definition, |binding| binding.def);
                    if self.graph.policy_flag(def, crate::names::api_policy::FINAL) {
                        interface.methods.push(def);
                        continue;
                    }
                    let receiver = self.object_receiver(member, *parameters, schema.self_def)?;
                    if let Some(reason) = self.object_method_incompatibility(
                        member,
                        item,
                        (*parameters, *result),
                        receiver,
                        qualifiers.asynchronous,
                        schema.self_def,
                    )? {
                        interface.incompatible = Some((def, reason));
                        break;
                    }
                    let consuming_callable = receiver == ObjectReceiver::Value
                        && self.graph.source_call_kind(definition) == Some(CallTrait::Once);
                    if receiver == ObjectReceiver::Dispatchable || consuming_callable {
                        if self.object_method_requires_erased_self(
                            member,
                            item.where_clause,
                            schema.self_def,
                        )? {
                            interface.incompatible =
                                Some((def, "method has an unsupported Self requirement"));
                            break;
                        }
                        interface.methods.push(def);
                    }
                }
                _ => {}
            }
        }
        Ok(interface)
    }

    fn object_method_requires_erased_self(
        &mut self,
        source: Site,
        where_clause: Children,
        self_def: DefId,
    ) -> Result<bool> {
        let arena = &self.graph.modules.file(source.file).arena;
        for node in arena.children(where_clause) {
            let Syntax::Where(_, subject, bounds) = arena.node(node).kind else {
                continue;
            };
            let site = source.child(node);
            let subject = site.child(subject);
            let direct = self.resolved_type(subject) == Some(self_def);
            if !direct && self.object_uses_erased_self(subject, self_def, false)? {
                return Ok(true);
            }
            for bound in arena.children(bounds).map(|bound| site.child(bound)) {
                if self.object_uses_erased_self(bound, self_def, false)? {
                    return Ok(true);
                }
                let Syntax::Bound(false, _, path, _) = self.syntax(bound) else {
                    continue;
                };
                let path = bound.child(path);
                if !direct || is_lifetime(self, path) {
                    continue;
                }
                let Some(definition) = self.resolved_type(path) else {
                    continue;
                };
                if self.is_auto_trait(definition) {
                    continue;
                }
                if self.graph.def(definition).kind == Kind::TraitAlias {
                    let (_, clauses) = self.trait_alias_clauses(definition)?;
                    if clauses.iter().all(|&(_, predicate)| match predicate {
                        Predicate::Trait(goal) => self.is_auto_trait(goal.definition),
                        Predicate::Type(_, _) => true,
                        _ => false,
                    }) {
                        continue;
                    }
                }
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn has_object_sized_bound(&self, source: Site, bounds: Children) -> bool {
        self.children(source, bounds).any(|bound| {
            let Syntax::Bound(false, None, path, _) = self.syntax(bound) else {
                return false;
            };
            let path = bound.child(path);
            matches!(
                self.capability(path),
                Some(generics::SIZED | generics::COPY | generics::CLONE)
            ) || self.bound_implies_sized_self(path)
        })
    }

    fn object_sized_opt_out(&self, source: Site, item: &Item, self_def: DefId) -> bool {
        self.children(source, item.where_clause).any(|predicate| {
            matches!(self.syntax(predicate), Syntax::Where(None, subject, bounds)
                if self.resolved_type(predicate.child(subject)) == Some(self_def)
                    && self.has_object_sized_bound(predicate, bounds))
        })
    }

    fn object_method_incompatibility(
        &mut self,
        source: Site,
        item: &Item,
        (parameters, result): (Children, Option<NodeId>),
        receiver: ObjectReceiver,
        asynchronous: bool,
        self_def: DefId,
    ) -> Result<Option<&'static str>> {
        match receiver {
            ObjectReceiver::Value => return Ok(None),
            ObjectReceiver::Absent => {
                return Ok(Some("has an associated function without a receiver"));
            }
            ObjectReceiver::Undispatchable => return Ok(Some(UNDISPATCHABLE)),
            ObjectReceiver::Dispatchable => {}
        }
        let graph = self.graph;
        let arena = &graph.modules.file(source.file).arena;
        if self.children(source, item.generics).any(|parameter| {
            let Some(parameter) = self.graph.unwrapped(parameter) else {
                return false;
            };
            let Syntax::Generic(id) = self.syntax(parameter) else {
                return false;
            };
            !matches!(
                self.graph.modules.file(parameter.file).arena.items.generics[id as usize].kind,
                GenericKind::Lifetime
            )
        }) {
            return Ok(Some("has a dispatchable generic method"));
        }
        if asynchronous
            || result.is_some_and(|ty| {
                matches!(self.syntax(source.child(ty)), Syntax::TraitType(true, _))
            })
        {
            return Ok(Some("has a dispatchable opaque result"));
        }
        if let Some(ty) = result
            && self.object_uses_erased_self(source.child(ty), self_def, false)?
        {
            return Ok(Some("uses Self outside its receiver"));
        }
        for parameter in arena
            .children(parameters)
            .filter_map(|node| graph.unwrapped(source.child(node)))
            .skip(1)
        {
            let Syntax::Parameter(_, Some(ty)) = self.syntax(parameter) else {
                continue;
            };
            if self.object_uses_erased_self(parameter.child(ty), self_def, false)? {
                return Ok(Some("uses Self outside its receiver"));
            }
        }
        Ok(None)
    }

    /// Classifies a trait method's receiver as rustc's dyn-compatibility
    /// check does. `self` and `self: Self` move the value and need no slot.
    /// A dispatchable receiver is a reference or raw pointer to `Self`, or a
    /// pointer to `Self` whose type has a `DispatchFromDyn` impl, such as
    /// `Box<Self>`, `Rc<Self>` or `Arc<Self>`, possibly inside `Pin`. Any
    /// other receiver, such as `&Box<Self>`, cannot be rebuilt from an
    /// object's pointer.
    fn object_receiver(
        &mut self,
        source: Site,
        parameters: Children,
        self_def: DefId,
    ) -> Result<ObjectReceiver> {
        let Some(parameter) = self
            .children(source, parameters)
            .find_map(|site| self.graph.unwrapped(site))
        else {
            return Ok(ObjectReceiver::Absent);
        };
        let Syntax::Parameter(pattern, annotation) = self.syntax(parameter) else {
            return Ok(ObjectReceiver::Absent);
        };
        let pattern = parameter.child(pattern);
        match self.syntax(pattern) {
            Syntax::Receiver(..) => Ok(ObjectReceiver::Dispatchable),
            Syntax::ReferencePattern(_, binding) if self.name(pattern.child(binding)) == "self" => {
                Ok(ObjectReceiver::Dispatchable)
            }
            Syntax::Binding { .. } if self.name(pattern) == "self" => match annotation {
                None => Ok(ObjectReceiver::Value),
                Some(ty) => self.object_receiver_type(parameter.child(ty), self_def),
            },
            _ => Ok(ObjectReceiver::Absent),
        }
    }

    fn object_receiver_type(&mut self, mut site: Site, self_def: DefId) -> Result<ObjectReceiver> {
        use crate::names::source_bindings::Role;
        let mut pinned = false;
        loop {
            while let Syntax::Group(inner)
            | Syntax::Expansion(_, Some(inner))
            | Syntax::Attributed(_, _, inner) = self.syntax(site)
            {
                site = site.child(inner);
            }
            if let Syntax::Type(
                TypeFlavor::Ref
                | TypeFlavor::RefMut
                | TypeFlavor::PointerConst
                | TypeFlavor::PointerMut,
                children,
            ) = self.syntax(site)
            {
                let referent = self
                    .children(site, children)
                    .next_back()
                    .ok_or(Missing("syntax child"))?;
                return Ok(if self.resolved_type(referent) == Some(self_def) {
                    ObjectReceiver::Dispatchable
                } else {
                    ObjectReceiver::Undispatchable
                });
            }
            let Some(head) = self.resolved_type(site) else {
                return Ok(ObjectReceiver::Undispatchable);
            };
            if head == self_def {
                return Ok(if pinned {
                    ObjectReceiver::Undispatchable
                } else {
                    ObjectReceiver::Value
                });
            }
            let Some(pointee) = super::super::path_argument_sites(self, site, false)?
                .and_then(|mut arguments| arguments.find(|&argument| !is_lifetime(self, argument)))
            else {
                return Ok(ObjectReceiver::Undispatchable);
            };
            // The receiver's pointer must rebuild itself from an object's
            // pointer. `Pin` does that through the pointer it wraps.
            let Some(dispatch) = self.graph.role(Role::DispatchFromDyn) else {
                return Ok(ObjectReceiver::Undispatchable);
            };
            if !self.has_nominal_candidate(site, dispatch, head)? {
                return Ok(ObjectReceiver::Undispatchable);
            }
            if Some(head) == self.graph.role(Role::Pin) {
                pinned = true;
                site = pointee;
                continue;
            }
            return Ok(if self.resolved_type(pointee) == Some(self_def) {
                ObjectReceiver::Dispatchable
            } else {
                ObjectReceiver::Undispatchable
            });
        }
    }

    fn object_uses_erased_self(
        &mut self,
        root: Site,
        self_def: DefId,
        in_trait_bound: bool,
    ) -> Result<bool> {
        let mut active = Vec::new();
        Ok(self.classify_erased_self(
            root,
            &[(self_def, SelfUse::Direct)],
            in_trait_bound,
            &mut active,
        )? != SelfUse::Clean)
    }

    fn is_free_type_alias(&self, def: DefId) -> bool {
        let entry = self.graph.def(def);
        if entry.kind != Kind::Alias || self.typed.types.projection_header(def).is_some() {
            return false;
        }
        if self
            .typed
            .traits
            .results
            .as_ref()
            .is_some_and(|results| results.impl_owner(entry.scope).is_some())
        {
            return false;
        }
        entry.site.is_none_or(|site| {
            matches!(self.syntax(site), Syntax::Item(..))
                && matches!(self.item(site).kind, ItemKind::TypeAlias(_, Some(_)))
        })
    }

    fn classify_erased_self(
        &mut self,
        mut site: Site,
        env: &[(DefId, SelfUse)],
        in_trait_bound: bool,
        active: &mut Vec<DefId>,
    ) -> Result<SelfUse> {
        while let Syntax::Group(inner)
        | Syntax::Attributed(_, _, inner)
        | Syntax::Expansion(_, Some(inner)) = self.syntax(site)
        {
            site = site.child(inner);
        }
        if let Some(&(base_def, _)) = self.associated_types.get(&site) {
            return self.classify_shorthand_projection(site, base_def, env, in_trait_bound, active);
        }
        if let Some(def) = self.resolved_type(site) {
            if let Some(&(_, use_)) = env.iter().find(|&&(param, _)| param == def) {
                return Ok(if in_trait_bound && use_ != SelfUse::Clean {
                    SelfUse::Erased
                } else {
                    use_
                });
            }
            if self.is_free_type_alias(def) && !active.contains(&def) && active.len() < 32 {
                return self.classify_alias_self_use(site, def, env, in_trait_bound, active);
            }
        }
        self.classify_syntax_self_use(site, env, in_trait_bound, active)
    }

    fn classify_shorthand_projection(
        &mut self,
        site: Site,
        base_def: DefId,
        env: &[(DefId, SelfUse)],
        in_trait_bound: bool,
        active: &mut Vec<DefId>,
    ) -> Result<SelfUse> {
        if let Some(&(_, use_)) = env.iter().find(|&&(param, _)| param == base_def)
            && (use_ == SelfUse::Erased || (in_trait_bound && use_ != SelfUse::Clean))
        {
            return Ok(SelfUse::Erased);
        }
        let graph = self.graph;
        let arena = &graph.modules.file(site.file).arena;
        if let Syntax::Path(_, segments) = self.syntax(site) {
            for node in arena.children(segments) {
                let segment = site.child(node);
                let Syntax::Applied(_, arguments, result, _) = self.syntax(segment) else {
                    continue;
                };
                if self.any_child_uses_self(segment, arguments, env, in_trait_bound, active)? {
                    return Ok(SelfUse::Erased);
                }
                if let Some(result) = result
                    && self.classify_erased_self(
                        segment.child(result),
                        env,
                        in_trait_bound,
                        active,
                    )? != SelfUse::Clean
                {
                    return Ok(SelfUse::Erased);
                }
            }
        }
        Ok(SelfUse::Clean)
    }

    fn classify_syntax_self_use(
        &mut self,
        site: Site,
        env: &[(DefId, SelfUse)],
        in_trait_bound: bool,
        active: &mut Vec<DefId>,
    ) -> Result<SelfUse> {
        let graph = self.graph;
        let arena = &graph.modules.file(site.file).arena;
        match self.syntax(site) {
            // A shorthand projection resolves on the whole path. Its
            // leading Self is still an erased trait-bound input.
            Syntax::Name if in_trait_bound && active.is_empty() && self.name(site) == "Self" => {
                Ok(SelfUse::Erased)
            }
            Syntax::Qualified(subject, qualification, member) => {
                let subject_use =
                    self.classify_erased_self(site.child(subject), env, in_trait_bound, active)?;
                if subject_use == SelfUse::Erased
                    || (in_trait_bound && subject_use != SelfUse::Clean)
                {
                    return Ok(SelfUse::Erased);
                }
                if let Some(qualification) = qualification
                    && self.classify_erased_self(
                        site.child(qualification),
                        env,
                        in_trait_bound,
                        active,
                    )? != SelfUse::Clean
                {
                    return Ok(SelfUse::Erased);
                }
                if self.classify_erased_self(site.child(member), env, in_trait_bound, active)?
                    != SelfUse::Clean
                {
                    return Ok(SelfUse::Erased);
                }
                Ok(SelfUse::Clean)
            }
            Syntax::Type(_, list) | Syntax::Path(_, list) | Syntax::TraitType(_, list) => {
                if self.any_child_uses_self(site, list, env, in_trait_bound, active)? {
                    Ok(SelfUse::Erased)
                } else {
                    Ok(SelfUse::Clean)
                }
            }
            Syntax::Bound(_, _, path, _) => {
                if self.classify_erased_self(site.child(path), env, in_trait_bound, active)?
                    == SelfUse::Clean
                {
                    Ok(SelfUse::Clean)
                } else {
                    Ok(SelfUse::Erased)
                }
            }
            Syntax::Applied(_, arguments, result, _) => {
                if self.any_child_uses_self(site, arguments, env, in_trait_bound, active)? {
                    return Ok(SelfUse::Erased);
                }
                if let Some(result) = result
                    && self.classify_erased_self(site.child(result), env, in_trait_bound, active)?
                        != SelfUse::Clean
                {
                    return Ok(SelfUse::Erased);
                }
                Ok(SelfUse::Clean)
            }
            Syntax::Constraint(member, value, bounds) => {
                if self.classify_erased_self(site.child(member), env, in_trait_bound, active)?
                    != SelfUse::Clean
                {
                    return Ok(SelfUse::Erased);
                }
                if let Some(value) = value
                    && self.classify_erased_self(site.child(value), env, in_trait_bound, active)?
                        != SelfUse::Clean
                {
                    return Ok(SelfUse::Erased);
                }
                if self.any_child_uses_self(site, bounds, env, in_trait_bound, active)? {
                    Ok(SelfUse::Erased)
                } else {
                    Ok(SelfUse::Clean)
                }
            }
            Syntax::FunctionType(id) => {
                let function = &arena.items.function_types[id as usize];
                if let Some(result) = function.result
                    && self.classify_erased_self(site.child(result), env, in_trait_bound, active)?
                        != SelfUse::Clean
                {
                    return Ok(SelfUse::Erased);
                }
                for node in arena.children(function.parameters) {
                    let Some(parameter) = graph.unwrapped(site.child(node)) else {
                        continue;
                    };
                    let Some((_, _, ty)) = self.syntax(parameter).field() else {
                        continue;
                    };
                    if self.classify_erased_self(
                        parameter.child(ty),
                        env,
                        in_trait_bound,
                        active,
                    )? != SelfUse::Clean
                    {
                        return Ok(SelfUse::Erased);
                    }
                }
                Ok(SelfUse::Clean)
            }
            _ => Ok(SelfUse::Clean),
        }
    }

    fn any_child_uses_self(
        &mut self,
        site: Site,
        list: Children,
        env: &[(DefId, SelfUse)],
        in_trait_bound: bool,
        active: &mut Vec<DefId>,
    ) -> Result<bool> {
        let graph = self.graph;
        let arena = &graph.modules.file(site.file).arena;
        for node in arena.children(list) {
            if self.classify_erased_self(site.child(node), env, in_trait_bound, active)?
                != SelfUse::Clean
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn classify_alias_self_use(
        &mut self,
        site: Site,
        def: DefId,
        env: &[(DefId, SelfUse)],
        in_trait_bound: bool,
        active: &mut Vec<DefId>,
    ) -> Result<SelfUse> {
        if self.graph.def(def).site.is_none() && self.typed.definitions[def.index()].is_none() {
            self.demand_imported_declaration(def, site)?;
        }
        if self.typed.types.projection_header(def).is_some() {
            return self.classify_syntax_self_use(site, env, in_trait_bound, active);
        }
        let written = super::super::path_argument_sites(self, site, false)?
            .map(|args| {
                args.filter(|&arg| !is_lifetime(self, arg))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let params: Vec<_> = self.generics.parameters[self.generics.range(def)]
            .iter()
            .map(|param| (param.def, param.kind, param.default))
            .collect();
        let mut alias_env = Vec::with_capacity(params.len());
        for (index, (param_def, param_kind, param_default)) in params.iter().copied().enumerate() {
            if matches!(param_kind, GenericKind::Const) {
                if let Some(&arg) = written.get(index)
                    && self.classify_erased_self(arg, env, in_trait_bound, active)?
                        != SelfUse::Clean
                {
                    return Ok(SelfUse::Erased);
                }
                continue;
            }
            if let Some(&arg) = written.get(index) {
                let arg_use = self.classify_erased_self(arg, env, in_trait_bound, active)?;
                alias_env.push((param_def, arg_use));
            } else if let Some(default_site) = param_default {
                let default_use =
                    self.classify_erased_self(default_site, &alias_env, in_trait_bound, active)?;
                alias_env.push((param_def, default_use));
            } else if let Some(&Argument::Type(default_term)) =
                self.generics.defaults.get(&param_def)
                && let Some(default_ty) = default_term.concrete()
            {
                let default_use =
                    self.classify_erased_self_type(default_ty, &alias_env, in_trait_bound, 0);
                alias_env.push((param_def, default_use));
            }
        }
        for &extra in written.get(params.len()..).unwrap_or_default() {
            if self.classify_erased_self(extra, env, in_trait_bound, active)? != SelfUse::Clean {
                return Ok(SelfUse::Erased);
            }
        }
        active.push(def);
        let result = if let Some(alias_site) = self.graph.def(def).site {
            let ItemKind::TypeAlias(_, Some(body)) = self.item(alias_site).kind else {
                unreachable!()
            };
            self.classify_erased_self(alias_site.child(body), &alias_env, in_trait_bound, active)
        } else if let Some(body_ty) = self.typed.definitions[def.index()] {
            Ok(self.classify_erased_self_type(body_ty, &alias_env, in_trait_bound, 0))
        } else if alias_env.iter().any(|&(_, use_)| use_ != SelfUse::Clean) {
            Ok(SelfUse::Erased)
        } else {
            Ok(SelfUse::Clean)
        };
        active.pop();
        result
    }

    fn classify_erased_self_type(
        &self,
        ty: TypeId,
        env: &[(DefId, SelfUse)],
        in_trait_bound: bool,
        depth: u8,
    ) -> SelfUse {
        if depth >= 64 {
            return SelfUse::Erased;
        }
        let next = depth + 1;
        let types = &self.typed.types;
        let args_use_self = |args: List| {
            types.arguments.get(args).iter().any(|&arg| {
                matches!(arg, Argument::Type(term)
                if term.concrete().is_some_and(|arg_ty| {
                    self.classify_erased_self_type(arg_ty, env, in_trait_bound, next)
                        != SelfUse::Clean
                }))
            })
        };
        let child_uses_self = |child: TypeId| {
            self.classify_erased_self_type(child, env, in_trait_bound, next) != SelfUse::Clean
        };
        match types.get(ty) {
            Shape::Parameter(param, _) => {
                return env.iter().find(|&&(def, _)| def == param).map_or(
                    SelfUse::Clean,
                    |&(_, use_)| {
                        if in_trait_bound && use_ != SelfUse::Clean {
                            SelfUse::Erased
                        } else {
                            use_
                        }
                    },
                );
            }
            Shape::Projection(_, subject, _, args) => {
                let subject_use =
                    self.classify_erased_self_type(subject, env, in_trait_bound, next);
                return if subject_use == SelfUse::Erased
                    || (in_trait_bound && subject_use != SelfUse::Clean)
                    || args_use_self(args)
                {
                    SelfUse::Erased
                } else {
                    SelfUse::Clean
                };
            }
            _ => {}
        }
        let uses_self = match types.get(ty) {
            Shape::Array(child, _)
            | Shape::DependentArray(child, _)
            | Shape::Slice(child)
            | Shape::Pointer(_, child)
            | Shape::Reference(_, _, child)
            | Shape::Pattern(child, _) => child_uses_self(child),
            Shape::Tuple(children) => types
                .lists
                .get(children)
                .iter()
                .copied()
                .any(child_uses_self),
            Shape::Function {
                parameters, result, ..
            } => {
                child_uses_self(result)
                    || types
                        .lists
                        .get(parameters)
                        .iter()
                        .copied()
                        .any(child_uses_self)
            }
            Shape::Aggregate(_, _, _, args)
            | Shape::Opaque(_, _, _, args)
            | Shape::Future(_, _, args)
            | Shape::Coroutine(_, args) => args_use_self(args),
            Shape::Generator(_, child, args) | Shape::Item(_, child, args, _) => {
                child_uses_self(child) || args_use_self(args)
            }
            Shape::Closure(_, signature, args, captures) => {
                child_uses_self(signature) || child_uses_self(captures) || args_use_self(args)
            }
            Shape::Object(_, bounds) => types.object_bound_list(bounds).iter().any(|&bound| {
                bound
                    .inputs()
                    .is_some_and(|inputs| args_use_self(inputs.arguments))
                    || bound.result().is_some_and(child_uses_self)
            }),
            Shape::Never
            | Shape::Primitive(_)
            | Shape::Foreign(_)
            | Shape::Parameter(..)
            | Shape::Projection(..) => false,
        };
        if uses_self {
            SelfUse::Erased
        } else {
            SelfUse::Clean
        }
    }
}

impl TraitTable {
    pub(in crate::names::types) fn object_methods(&self, definition: DefId) -> &[DefId] {
        self.object_interfaces
            .as_ref()
            .and_then(|interfaces| interfaces.get(&definition))
            .map_or(&[], |interface| interface.methods.as_slice())
    }

    pub(in crate::names::types) fn object_slots<'a>(
        &'a self,
        graph: &'a Graph,
        types: &'a Types,
        bounds: List,
    ) -> impl Iterator<Item = (DefId, DefId, ObjectInputs, usize)> + 'a {
        types
            .object_bound_list(bounds)
            .iter()
            .enumerate()
            .filter_map(|(parent, &bound)| match bound {
                ObjectBound::Principal(def, inputs) | ObjectBound::Supertrait(def, inputs) => {
                    Some((def, inputs, parent))
                }
                _ => None,
            })
            .flat_map(move |(def, inputs, parent)| {
                self.object_methods(def)
                    .iter()
                    .copied()
                    .filter(|&method| !graph.policy_flag(method, crate::names::api_policy::FINAL))
                    .map(move |method| (method, def, inputs, parent))
            })
    }
}

impl Types {
    pub(super) fn object_associated_result(
        &self,
        member: DefId,
        goal: Application,
    ) -> Option<TypeId> {
        let Shape::Object(_, bounds) = self.get(goal.subject) else {
            return None;
        };
        let inputs = ObjectInputs {
            binders: 0,
            lifetimes: goal.lifetimes,
            arguments: goal.arguments,
        };
        self.object_bound_list(bounds)
            .iter()
            .find_map(|&bound| match bound {
                ObjectBound::Equality(def, actual, result) if def == member && actual == inputs => {
                    Some(result)
                }
                _ => None,
            })
    }
}

impl Checker<'_> {
    pub(in crate::names::types) fn object_method_applicable(
        &mut self,
        source: Site,
        method: DefId,
        definition: DefId,
        concrete: TypeId,
        inputs: ObjectInputs,
        (solver, terms): (&mut TraitProof, &mut Terms),
    ) -> Result<bool> {
        if self.owner_predicates(method).is_empty() {
            return Ok(true);
        }
        let arguments = self.typed.types.arguments.get(inputs.arguments).to_vec();
        let lifetimes = self.typed.types.region_lists.get(inputs.lifetimes).to_vec();
        let self_def = self.typed.traits.schemas[&definition].self_def;
        let mut environment =
            TypeEnvironment::new(self, source, (self_def, concrete), method, &lifetimes, &[]);
        environment.inherited = Some((definition, &arguments));
        let assumptions = Assumptions::default();
        let mut proof = regions::Proof::default();
        proof.start_default_scope(0);
        for index in 0..environment.checker.owner_predicates(method).len() {
            let (_, predicate) = environment.checker.owner_predicates(method)[index];
            match environment.predicate(predicate)? {
                goal @ (Predicate::Trait(_)
                | Predicate::ProjectionEq(..)
                | Predicate::ForAll(_)) => {
                    terms.reset();
                    if !solver.prove_type_requirement(
                        environment.checker,
                        source,
                        terms,
                        &assumptions,
                        goal,
                        &mut proof,
                    )? {
                        return Ok(false);
                    }
                }
                Predicate::Capability(ty, capability, _) => {
                    if !solver.object_slot_capability(
                        environment.checker,
                        source,
                        ty,
                        capability,
                    )? {
                        return Ok(false);
                    }
                }
                // The invocation keeps its lifetime contract, including
                // requirements on the method's own lifetime parameters.
                Predicate::Type(..) | Predicate::Region(..) | Predicate::WellFormed(_) => {}
            }
        }
        Ok(true)
    }
}

impl TraitProof {
    pub(super) fn object_evidence(types: &Types, key: Application) -> bool {
        let Shape::Object(_, bounds) = types.get(key.subject) else {
            return false;
        };
        types
            .object_bound_list(bounds)
            .iter()
            .any(|&bound| match bound {
                ObjectBound::Principal(definition, inputs)
                | ObjectBound::Supertrait(definition, inputs) => {
                    definition == key.definition
                        && inputs.binders == 0
                        && inputs.lifetimes == key.lifetimes
                        && inputs.arguments == key.arguments
                }
                ObjectBound::Marker(definition) | ObjectBound::InheritedMarker(definition) => {
                    definition == key.definition
                        && key.lifetimes == List::EMPTY
                        && key.arguments == List::EMPTY
                }
                ObjectBound::Equality(..) | ObjectBound::SelfOutlives(_) => false,
            })
    }
}

fn merge_binders(checker: &mut Checker<'_>, outer: u32, clause: Clause) -> Clause {
    if outer == 0 || clause.regions == 0 {
        return Clause {
            regions: outer + clause.regions,
            ..clause
        };
    }
    let mut substitute = regions::substitute::Substituter::default();
    let predicate = quantified::rewrite(
        &mut checker.typed.types,
        &mut substitute,
        clause.predicate,
        &|region, nesting| match region {
            Region::Bound { depth, index } if depth == nesting => Region::Bound {
                depth,
                index: index + outer,
            },
            Region::Bound { depth, index } if depth > nesting => Region::Bound {
                depth: depth - 1,
                index,
            },
            _ => region,
        },
    );
    Clause {
        regions: outer + clause.regions,
        predicate,
    }
}
