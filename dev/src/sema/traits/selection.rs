//! Explicit declaration and validated views share trait proofs and lifetime obligations.
mod header_inputs;
mod instantiation;
mod known_premises;
mod memo;
mod range_inputs;
mod readiness;
mod resumed_queries;
pub(in crate::sema) use resumed_queries::select_prepared;
mod refutation;
pub(in crate::sema) use range_inputs::range_element;
pub(in crate::sema) use refutation::Refutation;
mod result_templates;
mod search;
use super::assumptions::{Assumptions, ScopedEvidence, ScopedSelection as Assumed};
use super::implementations::Availability;
use super::obligations::Obligations;
use crate::{
    resolve::model::DefId,
    sema::model::Declarations,
    types::{
        GenericArgs, RegionId, TypeId,
        infer::{self, Context, predicates::Predicate as Goal},
        parameters::{
            clauses::{Clause, QuantifiedId},
            environment::Environment,
            predicates::Predicate,
        },
    },
};
pub(in crate::sema) use instantiation::vacuous;
pub(in crate::sema) use known_premises::normalized as known_normalized;
#[cfg(test)]
pub(in crate::sema) use known_premises::opaque_normalized;
pub(in crate::sema) use memo::Memo;
pub(in crate::sema) use readiness::{has_known_subject, requires_resolved_inputs};
pub(in crate::sema) use result_templates::symbolic_result;
#[cfg(test)]
pub(in crate::sema) use search::callable_layouts;
#[cfg(test)]
pub(crate) use search::copy_trace;
pub(in crate::sema) use search::source_object_marker;
#[cfg(test)]
pub(in crate::sema) use search::specialization_layouts;
pub(in crate::sema) use search::{BodyCopy, copying_predicate, no_drop_predicate};
pub(in crate::sema) use search::{Conjunction, prove_conjunction};
pub(in crate::sema) use search::{
    NegativePremises, fn_pointer_refutes, may_overlap, may_overlap_with,
};
pub(in crate::sema) use search::{
    Pending, Progress, Reuse, begin, begin_borrowed, begin_canonical, begin_canonical_counted,
    begin_declaration_counted, begin_executable_counted, begin_projection,
    begin_quantified_borrowed, begin_refining, begin_refining_untouched, begin_scoped_refining,
};
pub(in crate::sema) use search::{automatic_predicate, freeze_bound};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Dependency {
    Header(DefId),
    ImplementationValidated(DefId),
    Fields(crate::types::ItemId),
    NominalContract(crate::types::ItemId),
    Opaque(crate::types::opaque::OpaqueId),
    SourceResultContracts(DefId),
}
pub(in crate::sema) enum Failure {
    Pending(Dependency),
    Invalid(String),
    /// A conditional negative completed the root application. Ordinary uses
    /// cannot pay its scoped debts; only a receiver probe consumes it.
    Conditional(Refutation),
}
impl From<String> for Failure {
    fn from(message: String) -> Self {
        Self::Invalid(message)
    }
}
impl Failure {
    pub(in crate::sema) fn message(self) -> String {
        match self {
            Self::Pending(_) => "trait selection requires pending implementation headers".into(),
            Self::Invalid(message) => message,
            Self::Conditional(_) => refutation::CONDITIONAL.into(),
        }
    }
}
impl Dependency {
    pub(in crate::sema) fn ready(self, facts: &Declarations) -> bool {
        match self {
            Self::Header(owner) => facts
                .generics
                .implementations
                .as_ref()
                .is_some_and(|registry| registry.header(owner).is_some()),
            Self::ImplementationValidated(owner) => facts
                .generics
                .implementations
                .as_ref()
                .is_some_and(|registry| registry.is_validated(owner)),
            Self::Fields(item) => facts.aggregates.get(item).is_some(),
            Self::NominalContract(item) => {
                facts.generics.nominal_contracts.contains(&DefId(item.0))
            }
            Self::SourceResultContracts(id) => {
                crate::sema::compiler_items::pointee::ready(facts, id)
                    || crate::sema::compiler_items::discriminant::ready(facts, id)
                    || crate::sema::compiler_items::field_protocol::ready(facts, id)
            }
            Self::Opaque(id) => facts
                .opaques
                .declarations
                .get(&id)
                .is_some_and(|declaration| declaration.hidden.is_some()),
        }
    }
}

#[derive(Clone)]
pub(in crate::sema) enum Source {
    Equality,
    /// A language-provided bound, never a trait method or implementation target.
    Builtin,
    /// Universal source Pointee evidence; the requested member and its result
    /// obligations remain owned by the actual projection query.
    Pointee(crate::sema::compiler_items::pointee::Selection),
    Discriminant(crate::sema::compiler_items::discriminant::Selection),
    Field(crate::sema::compiler_items::field_protocol::Selection),
    /// A language callable implementation with its selected, scoped Output.
    Callable {
        output: TypeId,
    },
    AsyncCallable(Arc<super::callables::asynchronous::Selected>),
    /// Actual checked authored owner; formation debts remain in this proof.
    Future {
        future: TypeId,
    },
    LanguageOperation {
        descriptor: crate::sema::primitive_methods::Descriptor,
    },
    Assumption(Predicate),
    /// Original caller clause and this use's complete instantiated application.
    QuantifiedAssumption {
        clause: QuantifiedId,
        subject: TypeId,
        application: crate::types::traits::ApplicationId,
    },
    /// A declared result or object bound; projections retain their parent proof.
    ResultBound(Predicate),
    /// A quantified declared result or intrinsic object bound. Its complete
    /// originating clause is retained for provenance revalidation.
    QuantifiedResultBound {
        clause: QuantifiedId,
        subject: TypeId,
        application: crate::types::traits::ApplicationId,
    },
    Implementation {
        owner: DefId,
        arguments: GenericArgs,
    },
}
impl Source {
    /// These selections own a direct language result, separately from an impl
    /// definition or the normalizer's intrinsic metadata continuation.
    pub(in crate::sema) fn callable_result(&self) -> bool {
        matches!(
            self,
            Self::Callable { .. } | Self::Future { .. } | Self::AsyncCallable(_)
        )
    }
    fn result(evidence: &ScopedEvidence) -> Result<Self, infer::Error> {
        Ok(match Self::assumed(evidence)? {
            Self::Assumption(value) => Self::ResultBound(value),
            Self::QuantifiedAssumption {
                clause,
                subject,
                application,
            } => Self::QuantifiedResultBound {
                clause,
                subject,
                application,
            },
            _ => return Err(infer::Error::InvalidIdentity),
        })
    }
    fn assumed(evidence: &ScopedEvidence) -> Result<Self, infer::Error> {
        Ok(match evidence.clause {
            Clause::UnstableFeature(_) => return Err(infer::Error::InvalidIdentity),
            Clause::Predicate(predicate) => Self::Assumption(predicate),
            Clause::ForAll(clause) => {
                let Some((application, _)) = evidence.predicate.bound.trait_parts() else {
                    return Err(infer::Error::InvalidIdentity);
                };
                Self::QuantifiedAssumption {
                    clause,
                    subject: evidence.predicate.ty,
                    application,
                }
            }
        })
    }
}
/// Optional completion details occupy the old flag's padded word. Ordinary
/// complete evidence allocates nothing; provisional and structural data are cold.
#[derive(Default)]
pub(in crate::sema) struct Completion(Option<Box<Details>>);
struct Details {
    provisional: bool,
    sizes: Option<Box<crate::sema::nominals::sizes::Learned>>,
    chain: Option<Box<search::Chain>>,
}
impl Completion {
    pub fn new(
        provisional: bool,
        sizes: Option<Box<crate::sema::nominals::sizes::Learned>>,
        chain: Option<Box<search::Chain>>,
    ) -> Self {
        if !provisional && sizes.is_none() && chain.is_none() {
            return Self::default();
        }
        Self(Some(Box::new(Details {
            provisional,
            sizes,
            chain,
        })))
    }
    pub fn provisional(&self) -> bool {
        self.0.as_ref().is_some_and(|details| details.provisional)
    }
    pub fn take_chain(&mut self) -> Option<Box<search::Chain>> {
        let details = self.0.as_mut()?;
        if details.provisional {
            None
        } else {
            details.chain.take()
        }
    }
    pub fn take_sizes(&mut self) -> Option<Box<crate::sema::nominals::sizes::Learned>> {
        let details = self.0.as_mut()?;
        if details.provisional {
            None
        } else {
            details.sizes.take()
        }
    }
}
pub(in crate::sema) use search::Chain;
pub(in crate::sema) struct Evidence {
    pub completion: Completion,
    pub source: Source,
    pub proof: Obligations,
    pub sized: Vec<TypeId>,
}
pub(in crate::sema) enum Selection {
    Absent,
    Deferred,
    Proven(Evidence),
    Refuted(Refutation),
}
/// How deeply a trait proof is nested below its root: each normal-form query,
/// selection search and builtin nominal proof started on behalf of another
/// proof is one unit deeper than the proof that started it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(in crate::sema) struct Nesting(u16);
pub(crate) const NESTED_PROOF_DEPTH: &str = "nested trait proof depth budget exceeded";
#[cfg(test)]
thread_local! {
    static NESTED_OBSERVATION: std::cell::Cell<(u16, usize)> = const { std::cell::Cell::new((0, 0)) };
}
#[cfg(test)]
pub(in crate::sema) fn take_nested_observation() -> (u16, usize) {
    NESTED_OBSERVATION.with(std::cell::Cell::take)
}
#[cfg(test)]
pub(in crate::sema) fn record_nested_work(work: usize) {
    NESTED_OBSERVATION.with(|observation| {
        let (level, before) = observation.get();
        observation.set((level, before.saturating_add(work)));
    });
}
impl Nesting {
    /// The level of a proof that no other trait proof started.
    pub const ROOT: Self = Self(0);
    const LIMIT: Self = Self(93);
    pub fn checked(self) -> Result<Self, &'static str> {
        #[cfg(test)]
        NESTED_OBSERVATION.with(|observation| {
            let (level, work) = observation.get();
            observation.set((level.max(self.0), work));
        });
        if self > Self::LIMIT {
            return Err(NESTED_PROOF_DEPTH);
        }
        Ok(self)
    }
    /// The level of a proof this one starts.
    #[must_use]
    pub const fn nested(self) -> Self {
        Self(self.0.saturating_add(1))
    }
}
pub(in crate::sema) struct Caller<'a> {
    pub assumptions: &'a Assumptions,
    pub environment: Option<&'a Arc<Environment>>,
    /// First unused free region identity in the caller's eventual proof graph.
    pub first_region: u32,
    /// Alias normalization retains builtin premises whose implicit parameter bounds are unenforced.
    pub retain_sized: bool,
    /// The level of the search this caller starts.
    pub nesting: Nesting,
    /// A negative coherence query's other-header sizing premises, which every
    /// search proving its nested obligations decides rigid parameters by.
    pub placeholders: Option<&'a crate::types::parameters::shape::Placeholders>,
}
impl<'a> Caller<'a> {
    /// A root caller that retains no Sized debts and has no placeholder premises.
    pub(in crate::sema) const fn root(
        assumptions: &'a Assumptions,
        environment: Option<&'a Arc<Environment>>,
        first_region: u32,
    ) -> Self {
        Self {
            assumptions,
            environment,
            first_region,
            retain_sized: false,
            nesting: Nesting::ROOT,
            placeholders: None,
        }
    }
}
pub(in crate::sema) struct OwnedCaller {
    pub assumptions: Arc<Assumptions>,
    pub environment: Option<Arc<Environment>>,
    pub first_region: u32,
    pub retain_sized: bool,
    pub nesting: Nesting,
    pub placeholders: Option<crate::types::parameters::shape::Placeholders>,
}

/// The traits a source provider's language implements for these outer heads:
/// a function pointer's address trait and the built-in `Copy`/`Clone` rules
/// for tuples, closures and functions.
fn language_subject(
    facts: &Declarations,
    item: crate::types::ItemId,
    subject: super::heads::Subject,
) -> Result<bool, infer::Error> {
    use super::heads::{Head, Subject};
    use crate::support::bindings::LangItem;
    let Some(catalog) = facts.source_bindings.as_deref() else {
        return Ok(false);
    };
    let provides = |role| {
        catalog
            .language(role)
            .is_some_and(|role| role.definition.0 == item.0)
    };
    let copying = || provides(LangItem::Copy) || provides(LangItem::Clone);
    let provides_checked = |role| {
        catalog
            .role(role)
            .map(|binding| binding.is_some_and(|binding| binding.definition.0 == item.0))
            .map_err(|_| infer::Error::InvalidIdentity)
    };
    Ok(match subject {
        Subject::Rigid(Head::Function) => provides_checked(LangItem::FnPtrTrait)? || copying(),
        Subject::Rigid(Head::Tuple) => provides_checked(LangItem::Tuple)? || copying(),
        Subject::Rigid(Head::Closure(_) | Head::FunctionItem(_)) => copying(),
        _ => false,
    })
}

/// A negative outer-head result excludes a candidate without importing its graph.
/// A positive result still requires complete equations and implementation proof.
pub(in crate::sema) fn may_have_subject(
    facts: &Declarations,
    context: &mut Context,
    item: crate::types::ItemId,
    subject: infer::TermId,
    assumptions: Option<&Assumptions>,
) -> Result<bool, infer::Error> {
    if facts
        .source_bindings
        .as_deref()
        .map(|catalog| catalog.role(crate::support::bindings::LangItem::PointeeTrait))
        .transpose()
        .map_err(|_| infer::Error::InvalidIdentity)?
        .flatten()
        .is_some_and(|role| role.definition.0 == item.0)
    {
        // Exclusion only. The actual source selector still authenticates the
        // current declaration and retains the full goal; no Sized premise exists.
        return Ok(true);
    }
    if facts.associated.callable(DefId(item.0)).is_some() {
        return Ok(true);
    }
    if facts
        .cloning
        .as_deref()
        .is_some_and(|r| r.owns_trait(DefId(item.0)))
    {
        // Exclusion only. Exact marker bounds, Sized and all real candidates
        // remain mandatory; this never selects a concrete clone body.
        return Ok(true);
    }

    let subject = match super::heads::Subject::query(&facts.types, context, subject) {
        Ok(subject) => subject,
        Err(infer::Error::Normalization) => return Ok(true),
        Err(error) => return Err(error),
    };
    let Some(subject) = subject else {
        return Ok(true);
    };
    if language_subject(facts, item, subject)? {
        // Exclusion only: actual declaration completion and the full pointer,
        // element or capture evidence still belong to ordinary source selection.
        return Ok(true);
    }
    if (facts
        .associated
        .operation(DefId(item.0))
        .is_some_and(|(hook, _)| crate::sema::primitive_methods::supported(hook))
        || facts.associated.comparison(DefId(item.0)).is_some())
        && subject
            .heads()
            .any(|head| matches!(head, super::heads::Head::Primitive(_)))
    {
        // Exclusion only: the RHS and exact primitive descriptor are still
        // validated by ordinary complete trait selection.
        return Ok(true);
    }
    if matches!(
        facts.associated.comparison(DefId(item.0)),
        Some(
            crate::support::comparisons::Comparison::PartialEq
                | crate::support::comparisons::Comparison::Eq
                | crate::support::comparisons::Comparison::PartialOrd
                | crate::support::comparisons::Comparison::Ord
        )
    ) && matches!(
        subject,
        super::heads::Subject::Rigid(super::heads::Head::Array | super::heads::Head::Slice)
    ) {
        // Container shape permits a candidate; lengths, RHS and exact element
        // prerequisite remain mandatory in ordinary complete selection.
        return Ok(true);
    }
    if facts.associated.comparison(DefId(item.0)).is_some()
        && matches!(
            subject,
            super::heads::Subject::Rigid(super::heads::Head::Reference(_))
        )
    {
        return Ok(true);
    }
    if facts.associated.comparison(DefId(item.0)).is_some()
        && matches!(subject, super::heads::Subject::Rigid(super::heads::Head::Nominal(owner))
            if facts.associated.comparison_ordering() == Some(owner)
                || facts.equality_derives.get(&owner).is_some_and(|properties| properties.partial_eq))
    {
        // Only an exclusion filter; canonical schema and complete RHS proof
        // remain owned by ordinary comparison selection.
        return Ok(true);
    }
    if let Some(possible) = result_subject(facts, item, subject) {
        return Ok(possible);
    }
    Ok(
        assumptions.is_some_and(|a| a.may_have_subject(item, subject))
            || facts
                .generics
                .implementations
                .as_ref()
                .is_some_and(|registry| registry.may_have_subject(item, subject)),
    )
}

/// Declaration indexes describe possible result bounds, never proof of a use.
/// A projection without a declared bound can still have an explicit caller
/// assumption or an ordinary implementation, so it keeps those other indexes.
fn result_subject(
    facts: &Declarations,
    item: crate::types::ItemId,
    subject: super::heads::Subject,
) -> Option<bool> {
    use super::heads::{Head, Subject};
    use crate::types::outlives::ResultId;
    let result = match subject {
        Subject::Rigid(Head::Opaque(id)) => {
            return Some(super::results::may_have_trait(
                facts,
                ResultId::Opaque(id),
                item,
            ));
        }
        Subject::Rigid(Head::Projection(id)) => ResultId::Associated(id),
        Subject::Rigid(Head::Dynamic(_)) => return Some(true),
        _ => return None,
    };
    super::results::may_have_trait(facts, result, item).then_some(true)
}

pub(in crate::sema) fn select(
    facts: &mut Declarations,
    context: &mut Context,
    goal: &Goal,
    caller: Caller<'_>,
) -> Result<Selection, String> {
    select_from(
        facts,
        context,
        goal,
        caller,
        Availability::Validated,
        false,
        None,
    )
}

/// Provisional declaration proofs cannot authorize executable operations. Every
/// header's contract, members and body must pass the ordinary validation pipeline.
pub(in crate::sema) fn select_declaration(
    facts: &mut Declarations,
    context: &mut Context,
    goal: &Goal,
    caller: Caller<'_>,
) -> Result<Selection, String> {
    select_from(
        facts,
        context,
        goal,
        caller,
        Availability::Declarations,
        false,
        None,
    )
}

pub(in crate::sema) fn select_available(
    facts: &mut Declarations,
    context: &mut Context,
    goal: &Goal,
    caller: Caller<'_>,
    availability: Availability,
) -> Result<Selection, String> {
    select_from(facts, context, goal, caller, availability, false, None)
}

pub(in crate::sema) fn select_available_checked(
    facts: &mut Declarations,
    context: &mut Context,
    goal: &Goal,
    caller: Caller<'_>,
    availability: Availability,
) -> Result<Selection, Failure> {
    select_from_checked(facts, context, goal, caller, availability, false, None)
}

/// Optional reads may keep formation obligations while classifying a move.
pub(in crate::sema) fn classify_body_copy(
    facts: &mut Declarations,
    context: &mut Context,
    goal: &Goal,
    caller: Caller<'_>,
) -> Result<BodyCopy, Failure> {
    if goal.trait_arguments().is_some() {
        match select_assumption(&mut facts.types, context, goal, &caller) {
            Ok(Selection::Absent) | Err(infer::Error::Normalization) => {}
            Ok(proof) => return Ok(BodyCopy::Selection(proof)),
            Err(error) => return Err(Failure::Invalid(inference(error))),
        }
    }
    search::classify_body_copy(facts, context, goal, caller)
}

/// A method receiver step asks only whether its candidate applies. When a
/// conditional negative is the application's only completed candidate, its
/// unpaid scoped debts decide only whether that negative applies: no positive
/// candidate exists either way. This consumer receives the retained refutation
/// and publishes no negative fact or cached absence.
pub(in crate::sema) fn select_applicable(
    facts: &mut Declarations,
    context: &mut Context,
    goal: &Goal,
    caller: Caller<'_>,
    availability: Availability,
) -> Result<Selection, String> {
    match select_from_checked(facts, context, goal, caller, availability, false, None) {
        Err(Failure::Conditional(refutation)) => Ok(Selection::Refuted(refutation)),
        result => result.map_err(Failure::message),
    }
}

/// The requesting normalizer retains every input's formation and lifetime proof.
/// Only this root uses that authority; newly discovered impl conditions still
/// normalize independently within the search's immutable caller scope.
pub(in crate::sema) fn select_normalized(
    facts: &mut Declarations,
    context: &mut Context,
    goal: &Goal,
    caller: Caller<'_>,
    availability: Availability,
) -> Result<Selection, String> {
    select_from(facts, context, goal, caller, availability, true, None)
}

/// Reuse belongs to this fixed caller and mode; only fully proved concrete
/// children without lifetime or builtin debts may cross individual searches.
pub(in crate::sema) fn select_reusing(
    facts: &mut Declarations,
    context: &mut Context,
    goal: &Goal,
    caller: Caller<'_>,
    mode: (Availability, bool),
    reuse: &mut Reuse,
) -> Result<Selection, String> {
    select_from(facts, context, goal, caller, mode.0, mode.1, Some(reuse))
}

fn select_from(
    facts: &mut Declarations,
    context: &mut Context,
    goal: &Goal,
    caller: Caller<'_>,
    availability: Availability,
    normalized_inputs: bool,
    reuse: Option<&mut Reuse>,
) -> Result<Selection, String> {
    select_from_checked(
        facts,
        context,
        goal,
        caller,
        availability,
        normalized_inputs,
        reuse,
    )
    .map_err(Failure::message)
}

fn select_from_checked(
    facts: &mut Declarations,
    context: &mut Context,
    goal: &Goal,
    caller: Caller<'_>,
    availability: Availability,
    normalized_inputs: bool,
    reuse: Option<&mut Reuse>,
) -> Result<Selection, Failure> {
    if crate::sema::query_census::active() {
        let mode = availability as u32 | (u32::from(normalized_inputs) << 4);
        crate::sema::query_census::root(&facts.types, context, goal, &caller, mode);
    }
    if goal.projection_result().is_some() || goal.builtin_bound().is_some() {
        // Builtin permissions use the caller's ordinary ability environment;
        // they cannot enter the user-trait assumption index.
        return search::prove_checked(
            facts,
            context,
            goal,
            caller,
            availability,
            normalized_inputs && goal.projection_result().is_none(),
            reuse,
        );
    }
    match select_assumption(&mut facts.types, context, goal, &caller) {
        Ok(Selection::Absent) => {}
        Ok(proof) => return Ok(proof),
        Err(infer::Error::Normalization) => {
            return search::prove_checked(
                facts,
                context,
                goal,
                caller,
                availability,
                normalized_inputs,
                reuse,
            );
        }
        Err(error) => return Err(Failure::Invalid(inference(error))),
    }
    search::prove_checked(
        facts,
        context,
        goal,
        caller,
        availability,
        normalized_inputs,
        reuse,
    )
}

/// A bound-selected method cannot replace that bound with an unrelated impl.
pub(in crate::sema) fn select_assumption(
    store: &mut crate::types::Store,
    context: &mut Context,
    goal: &Goal,
    caller: &Caller<'_>,
) -> Result<Selection, infer::Error> {
    match caller
        .assumptions
        .select_scoped(store, context, goal, caller.first_region)?
    {
        Assumed::Proven(proof) => {
            let source = Source::assumed(&proof)?;
            let mut obligations = Obligations::new(proof.regions.start);
            obligations.regions.end = proof.regions.end;
            Ok(Selection::Proven(Evidence {
                completion: Completion::default(),
                source,
                proof: obligations,
                sized: Vec::new(),
            }))
        }
        Assumed::Deferred => Ok(Selection::Deferred),
        Assumed::Absent => Ok(Selection::Absent),
    }
}

fn inference(error: infer::Error) -> String {
    error.to_string()
}
