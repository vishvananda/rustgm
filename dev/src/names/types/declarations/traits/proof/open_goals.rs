//! The goals a proof is inside, including those whose inputs are still
//! being inferred.
//!
//! A candidate whose condition repeats an enclosing goal with fresh
//! variables, such as `impl<A, B> Get<(A, B)> for V where V: Get<A>`
//! while proving `V: Get<?T>`, would otherwise reopen the same search at
//! every level. As in rustc's evaluation stack, such a goal is ambiguous:
//! it stays pending until later inference fixes its inputs.

use std::collections::hash_map::Entry;

use super::{
    Application, Argument, Assumptions, Checker, Class, ConstArgument, DefId, Goal, HashMap,
    Outcome, Result, Site, Term, Terms, TraitProof, TypeId, Types,
};

#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub(super) enum HeaderMode {
    #[default]
    Required,
    Shape,
    OpenDeref,
}

#[derive(Default, Clone, Copy)]
pub(super) struct HeaderInputs<'a> {
    pub(super) owner: Option<DefId>,
    pub(super) universals: u32,
    pub(super) retain_equalities: bool,
    pub(super) assumptions: Option<&'a Assumptions>,
    pub(super) mode: HeaderMode,
}

impl<'a> HeaderInputs<'a> {
    // A receiver can determine O in a callback argument (O, I::Part)
    // before a later call fixes I. Keep the matched header equations for
    // a single selected implementation, leaving the goal pending until
    // the projection and all premises are checked. No impl binder or
    // projected receiver may escape into the caller's inference terms.
    pub(super) fn infers_argument(
        self,
        checker: &Checker<'_>,
        terms: &Terms,
        goal: &Goal,
        header: Application,
    ) -> bool {
        use super::{GoalOrigin, Shape};
        let types = &checker.typed.types;
        self.mode == HeaderMode::Required
            && self.universals == 0
            && checker.for_lowir
            && !checker.inspect_traits
            && matches!(goal.origin, Some(GoalOrigin::Dispatch { .. }))
            && matches!(
                terms.shape(types, terms.find_root(goal.subject)),
                Some(Shape::Aggregate(..))
            )
            && !types.contains_projection(header.subject)
            && header.contains_projection(types)
    }

    pub(super) fn receiver_outcome(
        self,
        terms: &Terms,
        checkpoint: &crate::names::types::terms::Checkpoint,
    ) -> Outcome {
        debug_assert!(self.mode == HeaderMode::OpenDeref);
        // A provisional target may reuse the receiver's inference terms.
        // It cannot choose the types of those terms during lookup.
        if terms.preserves_bindings(checkpoint) {
            Outcome::Partial
        } else {
            Outcome::Deferred
        }
    }

    pub(super) fn implementation(
        (checker, source, terms): super::ProofContext<'_, '_>,
        goal: &Goal,
        implementation: super::Implementation,
        options: super::ProjectionHeader<'a>,
    ) -> Result<Self> {
        use crate::names::source_bindings::Role;
        // For a receiver Outer<Owned<?T>, ?T> the default element may be
        // S::Item. Match that projection provisionally so a consumer of
        // Deref::Target can infer T. No other proof may rely on the match
        // until the checked call has satisfied the full header and bounds.
        let mode = if goal.subject.concrete().is_none()
            && checker.for_lowir
            && !checker.inspect_traits
            && checker
                .typed
                .types
                .contains_projection(implementation.application.subject)
            && (checker.graph.role(Role::Deref) == Some(goal.definition)
                || checker.graph.role(Role::DerefMut) == Some(goal.definition))
            && terms
                .finish_known(&mut checker.typed.types, goal.subject)
                .map_err(|failure| checker.error(source, failure.message()))?
                .is_none()
        {
            HeaderMode::OpenDeref
        } else if options.shape_only {
            HeaderMode::Shape
        } else {
            HeaderMode::Required
        };
        Ok(Self {
            owner: Some(implementation.owner),
            universals: implementation.universals,
            retain_equalities: options.retain_equalities,
            assumptions: options.assumptions,
            mode,
        })
    }
}

/// One input of an open goal, freshened as rustc freshens a stack entry.
/// An inference variable in the newer goal matches any input of the
/// enclosing one, while a complete input matches only itself.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Input {
    Open,
    Numeric(Class),
    Known(TypeId),
    Constant(ConstArgument),
    Partial,
}

#[derive(Default)]
pub(super) struct ActiveGoals {
    /// Each complete goal in progress, with its proof and opaque depths.
    keyed: HashMap<Application, (u16, u16)>,
    /// Each enclosing incomplete goal's trait and the start of its inputs.
    open: Vec<(DefId, usize)>,
    inputs: Vec<Input>,
}

impl ActiveGoals {
    pub(super) fn entry(&mut self, key: Application) -> Entry<'_, Application, (u16, u16)> {
        self.keyed.entry(key)
    }

    pub(super) fn remove(&mut self, key: &Application) {
        self.keyed.remove(key);
    }

    pub(super) fn get(&self, key: &Application) -> Option<&(u16, u16)> {
        self.keyed.get(key)
    }

    pub(super) fn contains_key(&self, key: &Application) -> bool {
        self.keyed.contains_key(key)
    }

    /// Enter an incomplete goal. Returns false, and records nothing, when
    /// the goal repeats an enclosing open goal: proving it would only
    /// repeat that search with fresh variables.
    fn enter_open(&mut self, types: &Types, terms: &mut Terms, goal: &Goal) -> bool {
        let start = self.inputs.len();
        self.inputs.push(type_input(types, terms, goal.subject));
        for &argument in &goal.arguments {
            let input = match argument {
                Argument::Type(term) => type_input(types, terms, term),
                Argument::Const(value) => match terms.const_root(value) {
                    ConstArgument::Infer(_) => Input::Open,
                    value => Input::Constant(value),
                },
            };
            self.inputs.push(input);
        }
        if self.repeats_enclosing(goal.definition, start) {
            self.inputs.truncate(start);
            return false;
        }
        self.open.push((goal.definition, start));
        true
    }

    /// Whether the open goal whose inputs begin at `start` has a variable
    /// input and generalizes an enclosing open goal of the same trait.
    fn repeats_enclosing(&self, definition: DefId, start: usize) -> bool {
        let current = &self.inputs[start..];
        if !current
            .iter()
            .any(|input| matches!(input, Input::Open | Input::Numeric(_)))
        {
            return false;
        }
        let mut end = start;
        for &(enclosing, first) in self.open.iter().rev() {
            if enclosing == definition && generalizes(current, &self.inputs[first..end]) {
                return true;
            }
            end = first;
        }
        false
    }

    fn leave_open(&mut self) {
        if let Some((_, start)) = self.open.pop() {
            self.inputs.truncate(start);
        }
    }
}

impl TraitProof {
    // A bound specialized for one call of an opaque producer cannot
    // determine the generic arguments of another call of that producer.
    pub(super) fn open_opaque_match(
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        subject: Term,
        premise: TypeId,
    ) -> Result<bool> {
        use super::Shape;
        let types = &checker.typed.types;
        let Shape::Opaque(id, ..) = types.get(premise) else {
            return Ok(false);
        };
        let root = terms.find_root(subject);
        if root.concrete().is_some()
            || !matches!(terms.shape(types, root), Some(Shape::Opaque(actual, ..)) if id == actual)
        {
            return Ok(false);
        }
        Ok(terms
            .finish_known(&mut checker.typed.types, root)
            .map_err(|failure| checker.error(source, failure.message()))?
            .is_none())
    }

    // A producer's direct public bound connects its open type arguments
    // to method arguments before the caller can form the opaque type.
    // The ordinary proof still needs the complete application, including
    // projections whose inputs can depend on those arguments.
    pub(in crate::names::types) fn infer_opaque_inputs(
        checker: &Checker<'_>,
        source: Site,
        terms: &mut Terms,
        goal: &Goal,
        root: Term,
    ) -> Result<bool> {
        use super::{Failure, List, Predicate, Relation, Shape};
        let types = &checker.typed.types;
        // A parameter can occur directly or within a tuple such as
        // `impl Parser<I, (A, T)>`. A later pattern supplies the tuple
        // fields. Captured lifetimes stay on the opaque result for the
        // complete proof.
        let Some(Shape::Opaque(id, _, _, captured)) = terms.shape(types, root) else {
            return Ok(false);
        };
        let decl = checker.typed.opaque_by_id(id);
        if decl.trait_result || goal.lifetimes != List::EMPTY {
            return Ok(false);
        }
        // The tuple in a producer's Fn bound also supplies the inputs
        // to a blanket impl's FnMut or FnOnce requirement. Never take a
        // higher-ranked input out of its binder for inference.
        let promise = checker
            .graph
            .source_call_kind(goal.definition)
            .and_then(|required| {
                let (signature, binders) = checker.contextual_call_signature(
                    decl.bounds.iter().map(|&(_, predicate)| predicate),
                    |ty| ty == decl.application,
                )?;
                (signature.kind() <= required).then_some((signature.kind(), binders))
            });
        let promised_kind = match promise {
            Some((kind, 0)) => Some(kind),
            Some(_) => return Ok(true),
            None => None,
        };
        let mut bounds = decl
            .bounds
            .iter()
            .filter_map(|(_, predicate)| match predicate {
                Predicate::Trait(application)
                    if application.subject == decl.application
                        && (application.definition == goal.definition
                            || promised_kind.is_some_and(|kind| {
                                checker.graph.source_call_kind(application.definition) == Some(kind)
                            })) =>
                {
                    Some(*application)
                }
                _ => None,
            });
        let Some(bound) = bounds.next() else {
            return Ok(promised_kind.is_some());
        };
        if bounds.next().is_some() {
            return Ok(promised_kind.is_some());
        }
        // A receiver can owe an associated equality before its
        // captured type settles, even when the trait takes no inputs.
        // Leave that public bound pending until the full application
        // can be checked with the producer's actual arguments.
        if goal.arguments.is_empty() {
            return Ok(bound.arguments == List::EMPTY && bound.lifetimes == List::EMPTY);
        }
        // An inherent method captures its impl's parameters before
        // its own. A bound can refer to both, e.g. Parser<Input, Result>.
        let inherited = decl
            .parent
            .map_or(0, |parent| checker.generics.range(parent).len());
        let capture = |terms: &Terms, parameter| {
            let args = terms.item_arguments(types, root, captured);
            let (outer, own) = args.split_at_checked(inherited)?;
            match checker
                .generics
                .argument(id.owner, own, parameter)
                .or_else(|| checker.generics.argument(decl.parent?, outer, parameter))
            {
                Some(Argument::Type(term)) => Some(term),
                _ => None,
            }
        };
        let checkpoint = terms.checkpoint();
        let mut matched = false;
        for (&formal, &actual) in types
            .arguments
            .get(bound.arguments)
            .iter()
            .zip(&goal.arguments)
        {
            let (Argument::Type(formal), Argument::Type(actual)) = (formal, actual) else {
                continue;
            };
            let mut next = Some((formal.resolved_type()?, actual));
            let mut pending = Vec::new();
            while let Some((formal, actual)) = next.take().or_else(|| pending.pop()) {
                let receiver = match types.get(formal) {
                    Shape::Parameter(parameter, _) => capture(terms, parameter),
                    Shape::Aggregate(def, index, List::EMPTY, arguments) => {
                        // An adapter can expose a wrapper such as
                        // Option<T> before all its inputs are known.
                        // Share the capture with the callback instead
                        // of waiting for a concrete opaque receiver.
                        let args = types.arguments.get(arguments);
                        let args = args
                            .iter()
                            .map(|arg| {
                                let Argument::Type(ty) = *arg else {
                                    return None;
                                };
                                let Shape::Parameter(param, _) = types.get(ty.concrete()?) else {
                                    return None;
                                };
                                Some(Argument::Type(capture(terms, param)?))
                            })
                            .collect::<Option<Vec<_>>>();
                        args.filter(|args| !args.is_empty())
                            .map(|args| terms.defer_nominal(def, index, List::EMPTY, &args))
                    }
                    Shape::Tuple(fields) => {
                        let actual = terms.find_root(actual);
                        let fields = types.lists.get(fields);
                        if let Some(Shape::Tuple(args)) = terms.shape(types, actual) {
                            if fields.len() == terms.list_len(types, actual, args) {
                                pending.extend(
                                    fields.iter().enumerate().map(|(i, &f)| {
                                        (f, terms.list_child(types, actual, args, i))
                                    }),
                                );
                            }
                            continue;
                        }
                        Self::open_output_tuple(terms, types, actual, fields, &capture)
                    }
                    _ => None,
                };
                let Some(receiver) = receiver else {
                    continue;
                };
                match terms.relate(types, receiver, actual, Relation::TraitEqual, true) {
                    Ok(()) => matched = true,
                    Err(failure) => {
                        terms.resolve_checkpoint(checkpoint, false);
                        if matches!(failure, Failure::Budget) {
                            return Err(checker.error(source, failure.message()));
                        }
                        return Ok(false);
                    }
                }
            }
        }
        terms.resolve_checkpoint(checkpoint, matched);
        Ok(matched || promised_kind.is_some())
    }

    // A discarded success value has no pattern from which to learn
    // its tuple shape before never-type fallback. Share the producer's
    // type arguments, leaving the complete public bound to be proved.
    fn open_output_tuple(
        terms: &mut Terms,
        types: &Types,
        actual: Term,
        fields: &[TypeId],
        capture: &impl Fn(&Terms, DefId) -> Option<Term>,
    ) -> Option<Term> {
        use super::{Class, List, Shape, store};
        if terms.variable_class(actual) != Some(Class::Any) {
            return None;
        }
        if fields.is_empty() {
            return Some(store::UNIT.into());
        }
        let fields = fields
            .iter()
            .map(|&ty| match types.get(ty) {
                Shape::Parameter(parameter, _) => capture(terms, parameter),
                Shape::Primitive(_) | Shape::Tuple(List::EMPTY) => Some(ty.into()),
                _ => None,
            })
            .collect::<Option<Vec<_>>>()?;
        Some(terms.defer_structure(Shape::Tuple(List::EMPTY), &fields))
    }

    /// Select a goal, unless it is incomplete and repeats an enclosing
    /// incomplete goal; that one stays ambiguous.
    pub(super) fn select_open(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        assumptions: &Assumptions,
        goal: &Goal,
        key: Option<Application>,
    ) -> Result<Outcome> {
        let open = key.is_none();
        if open && !self.active.enter_open(&checker.typed.types, terms, goal) {
            return Ok(Outcome::Deferred);
        }
        let result =
            self.select_with_normalized_inputs(checker, source, terms, assumptions, goal, key);
        if open {
            self.active.leave_open();
        }
        result
    }
}

fn type_input(types: &Types, terms: &Terms, term: Term) -> Input {
    let root = terms.find_root(term);
    if let Some(ty) = root.concrete() {
        Input::Known(ty)
    } else if terms.shape(types, root).is_none() {
        match terms.variable_class(root) {
            Some(class @ (Class::Integer | Class::Float)) => Input::Numeric(class),
            _ => Input::Open,
        }
    } else {
        // A partly inferred structure matches no enclosing input here, so
        // the search continues into its components.
        Input::Partial
    }
}

/// Whether every input of `current` is a variable or equals the enclosing
/// goal's input in the same position.
fn generalizes(current: &[Input], enclosing: &[Input]) -> bool {
    current.len() == enclosing.len()
        && current
            .iter()
            .zip(enclosing)
            .all(|(&current, &enclosing)| match current {
                Input::Open => true,
                Input::Partial => false,
                Input::Numeric(_) | Input::Known(_) | Input::Constant(_) => current == enclosing,
            })
}
