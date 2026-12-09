//! Body-local deferred work waits for independently determined inputs before selection.
mod contracts;
pub(super) mod evidence;
mod inputs;
mod known;
mod normalization;
mod parents;
mod parked_callable_queries;
mod selection;
use super::{Checker, Error, Kind, NodeId, TermId};
use crate::support::hash::{HashMap, HashSet};
use crate::{
    sema::{alias_requirements::Expansion, annotations::Fields, generics::AnnotationArgument},
    types::{
        RegionId, TypeId,
        closure::ClosureId,
        infer::{
            arguments::Argument,
            deferred::{EquationId, Outcome, Relation},
            dependencies::WatchId,
        },
        lifetime_proof::{Obligations, ScopeId},
        parameters::{ParameterId, uses::Uses},
    },
};

struct Contract {
    expansion: Expansion,
    arguments: Vec<(ParameterId, Argument)>,
    regions: Vec<RegionId>,
}
enum Task {
    Contract(Contract),
    Normalize { input: TermId, output: TermId },
    Symbolic { input: TermId, output: TermId },
}
struct Query {
    node: NodeId,
    scope: ScopeId,
    task: Task,
    input_normalizations: bool,
    parent: Option<Box<parents::Parent>>,
}
pub(super) enum Advance {
    Ready(bool),
    Definition(super::Dependency),
}
enum Completion {
    Waiting(Query, bool),
    LendingChild(Query, ClosureId),
    Complete,
    Dependency(super::Requirement, Continuation),
}

enum Continuation {
    Normalization(Box<normalization::Continuation>),
    Parent { query: Box<Query>, watch: WatchId },
}
impl Continuation {
    fn watch(&self) -> WatchId {
        match self {
            Self::Normalization(c) => c.watch,
            Self::Parent { watch, .. } => *watch,
        }
    }
    fn node(&self) -> NodeId {
        match self {
            Self::Normalization(c) => c.query.node,
            Self::Parent { query, .. } => query.node,
        }
    }
}
struct Data {
    source_environment: Option<std::sync::Arc<crate::types::parameters::environment::Environment>>,
    completed: Option<Box<crate::sema::projections::Completed>>,
    scopes: Obligations,
    continuation: Option<Continuation>,
    environment: std::cell::OnceCell<
        Option<std::sync::Arc<crate::types::parameters::environment::Environment>>,
    >,
    tasks: HashMap<WatchId, Query>,
    lending_waits: HashMap<ClosureId, Vec<Query>>,
    equations: HashMap<EquationId, NodeId>,
    normalizations: HashSet<(ScopeId, TermId)>,
    normalization_terms: HashSet<TermId>,
    normalization_waiters: HashMap<TermId, HashSet<WatchId>>,
    input_scopes: HashMap<(ScopeId, TermId), ScopeId>,
    normal_forms: HashMap<TypeId, TypeId>,
}
impl Default for Data {
    fn default() -> Self {
        Self {
            source_environment: None,
            completed: None,
            scopes: Obligations::new(1),
            continuation: None,
            environment: std::cell::OnceCell::new(),
            tasks: HashMap::default(),
            lending_waits: HashMap::default(),
            equations: HashMap::default(),
            normalizations: HashSet::default(),
            normalization_terms: HashSet::default(),
            normalization_waiters: HashMap::default(),
            input_scopes: HashMap::default(),
            normal_forms: HashMap::default(),
        }
    }
}
#[derive(Default)]
pub(super) struct Pending {
    data: Option<Box<Data>>,
}
impl Pending {
    pub(super) fn inherit_environment(
        &mut self,
        environment: std::sync::Arc<crate::types::parameters::environment::Environment>,
    ) -> Result<(), &'static str> {
        let data = self.data.get_or_insert_with(Default::default);
        if data.source_environment.is_some() || data.environment.get().is_some() {
            return Err("projection caller environment is already installed");
        }
        data.source_environment = Some(environment);
        Ok(())
    }
    /// Finishing the worklist does not remove the caller aliases introduced by
    /// projected field/call instantiation from subsequent shape equations.
    pub fn has_context(&self) -> bool {
        self.active()
            || self
                .data
                .as_ref()
                .is_some_and(|data| !data.normalizations.is_empty())
    }
    #[inline]
    pub fn has_continuation(&self) -> bool {
        self.data
            .as_ref()
            .is_some_and(|data| data.continuation.is_some())
    }
    pub fn active(&self) -> bool {
        self.data.as_ref().is_some_and(|data| {
            data.continuation.is_some()
                || !data.tasks.is_empty()
                || !data.lending_waits.is_empty()
                || !data.equations.is_empty()
        })
    }
    pub fn scope(&mut self, parent: ScopeId, count: u32) -> Result<ScopeId, &'static str> {
        self.data
            .get_or_insert_with(Default::default)
            .scopes
            .callable_scope(parent, count)
    }
    pub fn scope_depth(&self, scope: ScopeId) -> Result<u16, &'static str> {
        if scope == ScopeId::ROOT {
            return Ok(0);
        }
        self.data
            .as_ref()
            .ok_or("missing callable annotation scope")?
            .scopes
            .scope_depth(scope)
    }
    fn insert(&mut self, watch: WatchId, query: Query) {
        self.data
            .get_or_insert_with(Default::default)
            .tasks
            .insert(watch, query);
    }
}
impl Checker<'_> {
    /// Coercing the actual arms to a retained nominal expectation can
    /// constrain the inputs to a still-pending result projection.
    pub(super) fn projected_if_result(
        &mut self,
        node: NodeId,
        expected: TermId,
    ) -> Result<Option<TermId>, Error> {
        let Kind::If {
            then,
            otherwise: Some(otherwise),
            ..
        } = self.kind(node)
        else {
            return Ok(None);
        };
        for arm in [then, otherwise] {
            let term = self.term(arm)?;
            match self.state.infer.head(&self.facts.types, term) {
                Err(crate::types::infer::Error::Normalization) => return Ok(Some(expected)),
                Err(error) => return Err(self.error(arm, error)),
                Ok(_) => {}
            }
        }
        Ok(None)
    }

    pub(super) fn known_projection(&mut self, node: NodeId, ty: TypeId) -> Result<TermId, Error> {
        let ty = self.normalize_known_projection(node, ty)?;
        let term = self
            .state
            .infer
            .known(&self.facts.types, ty)
            .map_err(|e| self.error(node, e))?;
        self.state
            .infer
            .apply_normalization(&mut self.facts.types, term, ty)
            .map_err(|e| self.error(node, e))?;
        Ok(term)
    }
    pub(super) fn defer_contract(
        &mut self,
        node: NodeId,
        scope: ScopeId,
        expansion: Expansion,
        supplied: &[AnnotationArgument],
        fields: &Fields,
    ) -> Result<(), Error> {
        let mut uses = Uses::default();
        for (_, ty) in expansion
            .proof
            .type_roots()
            .chain(expansion.normalizations.iter().copied())
            .chain(expansion.sized.iter().copied())
        {
            uses.collect(&self.facts.types, ty)
                .map_err(|e| self.error(node, e))?;
        }
        self.state
            .infer
            .account_work(uses.steps)
            .map_err(|e| self.error(node, e))?;
        let mut ids = uses
            .parameters
            .into_iter()
            .chain(uses.constants)
            .collect::<Vec<_>>();
        ids.sort_unstable_by_key(|id| id.0);
        let mut types = Vec::new();
        let mut constants = Vec::new();
        let mut arguments = Vec::with_capacity(ids.len());
        for id in ids {
            if let Some(argument) = fields.parameters.binding(id) {
                match argument {
                    Argument::Type(term) => types.push(term),
                    Argument::Const(term) => constants.push(term),
                    Argument::Lifetime(_) => {
                        return Err(self.error(node, "invalid inferred proof parameter"));
                    }
                }
                arguments.push((id, argument));
            }
        }
        let watch = self
            .state
            .infer
            .watch_resolution(&types, &constants)
            .map_err(|e| self.error(node, e))?;
        let regions = supplied
            .iter()
            .filter_map(|arg| match arg {
                AnnotationArgument::Lifetime(region) => Some(*region),
                _ => None,
            })
            .collect();
        self.state.projections.insert(
            watch,
            Query {
                node,
                scope,
                task: Task::Contract(Contract {
                    expansion,
                    arguments,
                    regions,
                }),
                input_normalizations: false,
                parent: None,
            },
        );
        Ok(())
    }
    pub(super) fn defer_normalization(
        &mut self,
        node: NodeId,
        scope: ScopeId,
        term: TermId,
    ) -> Result<(), Error> {
        let roots = self
            .state
            .infer
            .normalization_roots(&self.facts.types, term, scope, |parent, count| {
                self.state
                    .projections
                    .scope(parent, count)
                    .map_err(|_| crate::types::infer::Error::InvalidIdentity)
            })
            .map_err(|e| self.error(node, e))?;
        for (scope, term) in roots {
            let term = self
                .state
                .infer
                .root(term)
                .map_err(|e| self.error(node, e))?;
            let data = self
                .state
                .projections
                .data
                .get_or_insert_with(Default::default);
            if !data.normalizations.insert((scope, term)) {
                continue;
            }
            data.normalization_terms.insert(term);
            let input = self
                .state
                .infer
                .retain_projection(&mut self.facts.types, term)
                .map_err(|e| self.error(node, e))?;
            let watch = self
                .state
                .infer
                .watch_normalization(input)
                .map_err(|e| self.error(node, e))?;
            self.state.projections.insert(
                watch,
                Query {
                    node,
                    scope,
                    task: Task::Normalize {
                        input,
                        output: term,
                    },
                    input_normalizations: false,
                    parent: None,
                },
            );
        }
        Ok(())
    }
    pub(super) fn deferred_equation(
        &mut self,
        node: NodeId,
        left: TermId,
        right: TermId,
        relation: Relation,
    ) -> Result<(), Error> {
        self.deferred_equation_in_scope(node, ScopeId::ROOT, left, right, relation)
    }
    pub(super) fn deferred_equation_in_scope(
        &mut self,
        node: NodeId,
        scope: ScopeId,
        left: TermId,
        right: TermId,
        relation: Relation,
    ) -> Result<(), Error> {
        let mut blocked_terms = Vec::new();
        if let Outcome::Pending(id) = self
            .state
            .infer
            .equate_deferred_blocked(
                &self.facts.types,
                left,
                right,
                relation,
                Some(&mut blocked_terms),
            )
            .map_err(|e| self.equation_error(node, left, right, e))?
        {
            self.state
                .projections
                .data
                .get_or_insert_with(Default::default)
                .equations
                .insert(id, node);
            self.defer_blocked_normalizations(node, scope, blocked_terms)?;
        }
        Ok(())
    }
    fn defer_blocked_normalizations(
        &mut self,
        node: NodeId,
        scope: ScopeId,
        terms: Vec<TermId>,
    ) -> Result<(), Error> {
        for term in terms {
            let root = self
                .state
                .infer
                .root(term)
                .map_err(|e| self.error(node, e))?;
            if self
                .state
                .projections
                .data
                .as_ref()
                .is_some_and(|data| data.normalization_terms.contains(&root))
            {
                continue;
            }
            self.defer_normalization(node, scope, root)?;
        }
        Ok(())
    }
    /// A checked body's rigid opaque result must satisfy its actual equality.
    /// Completed projection leaves distinguish that rejection from a raw
    /// operation still awaiting normalization, including inside aggregates.
    /// This diagnostic grants no relation or
    /// reusable negative evidence to implementation/coherence queries.
    pub(super) fn equation_error(
        &mut self,
        node: NodeId,
        left: TermId,
        right: TermId,
        error: crate::types::infer::Error,
    ) -> Error {
        use crate::types::infer::{Constructor, Error as InferError};
        if error == InferError::Normalization {
            let mut opaque = false;
            for term in [left, right] {
                let roots = self.state.infer.normalization_roots(
                    &self.facts.types,
                    term,
                    ScopeId::ROOT,
                    |scope, _| Ok(scope),
                );
                let roots = match roots {
                    Ok(roots) => roots,
                    Err(error) => return self.error(node, error),
                };
                for (_, root) in roots {
                    match self.state.infer.head(&self.facts.types, root) {
                        Ok(Some(Constructor::Projection(_))) => opaque = true,
                        Ok(_) => {}
                        Err(error) => return self.error(node, error),
                    }
                }
            }
            if opaque {
                return self.error(
                    node,
                    "body types require a provable associated-result equality",
                );
            }
        }
        self.error(node, error)
    }
    #[inline]
    pub(super) fn advance_projections(&mut self, body: NodeId) -> Result<bool, Error> {
        if !self.state.projections.active() && !self.state.notifications.waiting() {
            return Ok(false);
        }
        self.advance_pending_projections(body)
    }
    fn advance_pending_projections(&mut self, body: NodeId) -> Result<bool, Error> {
        loop {
            match self.poll_projections(body)? {
                Advance::Ready(progress) => return Ok(progress),
                Advance::Definition(dependency) => {
                    if self.prepare_projection_dependency(body, &dependency)? {
                        continue;
                    }
                    self.require_complete_body(Some(dependency))?;
                    return Ok(false);
                }
            }
        }
    }
    /// The term's head after pending projections advance as far as they can
    /// now. In declaration availability a projection that waits for an absent
    /// definition stays queued: the body loop polls it before its next work and
    /// suspends, so the definition is prepared before the body resumes. Here it
    /// only leaves a head unknown, and an unknown head selects no builtin rule.
    pub(super) fn settled_head(
        &mut self,
        node: NodeId,
        term: TermId,
    ) -> Result<Option<super::Constructor>, Error> {
        if matches!(
            self.availability,
            crate::sema::traits::implementations::Availability::Declarations
        ) {
            while let Advance::Definition(dependency) = self.poll_projections(node)? {
                if !self.prepare_projection_dependency(node, &dependency)? {
                    break;
                }
            }
        } else {
            self.advance_projections(node)?;
        }
        match self.state.infer.head(&self.facts.types, term) {
            Err(crate::types::infer::Error::Normalization) => Ok(None),
            result => result.map_err(|e| self.error(node, e)),
        }
    }
    /// Prepare a dependency that has an on-demand producer; `false` leaves it.
    fn prepare_projection_dependency(
        &mut self,
        body: NodeId,
        dependency: &super::Dependency,
    ) -> Result<bool, Error> {
        let prepared = match dependency.requirement {
            super::Requirement::SourceResultContracts(member) => {
                crate::sema::compiler_items::field_protocol::prepare_result_dependency(
                    self.report,
                    self.facts,
                    member,
                    self.availability,
                )?
            }
            super::Requirement::ImplHeader(owner) => {
                crate::sema::declarations::iteration::range_contracts::prepare_dependency(
                    self.report,
                    self.facts,
                    crate::sema::traits::selection::Dependency::Header(owner),
                    self.availability,
                )
                .map_err(|e| self.error(dependency.source.node, e))?
            }
            _ => false,
        };
        if prepared {
            self.state
                .infer
                .account_work(1)
                .map_err(|e| self.error(body, e))?;
        }
        Ok(prepared)
    }

    /// Empty polls avoid allocating the continuation and notification frame.
    #[inline]
    pub(super) fn poll_projections(&mut self, body: NodeId) -> Result<Advance, Error> {
        if !self.state.projections.active() && !self.state.notifications.waiting()
            || !self.state.projections.has_continuation()
                && !self.state.notifications.has_queued_projections()
                && !self.state.infer.has_pending_notifications()
        {
            return Ok(Advance::Ready(false));
        }
        self.poll_pending_projections(body)
    }
    #[inline(never)]
    fn poll_pending_projections(&mut self, body: NodeId) -> Result<Advance, Error> {
        let mut progress = false;
        if let Some(continuation) = self
            .state
            .projections
            .data
            .as_mut()
            .and_then(|data| data.continuation.take())
        {
            let watch = continuation.watch();
            let completion = match continuation {
                Continuation::Normalization(continuation) => {
                    self.resume_projection(*continuation)?
                }
                Continuation::Parent { query, watch } => {
                    let resolved = self
                        .state
                        .infer
                        .watch_resolved(watch)
                        .map_err(|e| self.error(query.node, e))?;
                    self.complete_projection(*query, resolved, watch)?
                }
            };
            match self.accept_projection(body, watch, completion)? {
                Advance::Ready(advanced) => progress |= advanced,
                dependency @ Advance::Definition(_) => return Ok(dependency),
            }
        }
        loop {
            while let Some(watch) = self
                .state
                .notifications
                .next_projection(&mut self.state.infer, &self.facts.types)
                .map_err(|e| self.error(body, e))?
            {
                let query = self
                    .state
                    .projections
                    .data
                    .as_mut()
                    .and_then(|d| d.tasks.remove(&watch))
                    .ok_or_else(|| self.error(body, "missing body normalization query"))?;
                let resolved = self
                    .state
                    .infer
                    .watch_resolved(watch)
                    .map_err(|e| self.error(body, e))?;
                let completion = self.complete_projection(query, resolved, watch)?;
                match self.accept_projection(body, watch, completion)? {
                    Advance::Ready(advanced) => progress |= advanced,
                    dependency @ Advance::Definition(_) => return Ok(dependency),
                }
            }
            let mut resumed = false;
            while let Some(id) = self
                .state
                .infer
                .ready_equation()
                .map_err(|e| self.error(body, e))?
            {
                let node = self
                    .state
                    .projections
                    .data
                    .as_ref()
                    .and_then(|d| d.equations.get(&id))
                    .copied()
                    .ok_or_else(|| self.error(body, "missing suspended body equation"))?;
                let mut blocked_terms = Vec::new();
                let outcome = self
                    .state
                    .infer
                    .resume_equation_blocked(&self.facts.types, id, Some(&mut blocked_terms))
                    .map_err(|e| self.error(node, e))?;
                if outcome == Outcome::Complete {
                    if let Some(data) = &mut self.state.projections.data {
                        data.equations.remove(&id);
                    }
                } else {
                    self.defer_blocked_normalizations(node, ScopeId::ROOT, blocked_terms)?;
                }
                resumed = true;
            }
            progress |= resumed;
            if !resumed {
                return Ok(Advance::Ready(progress));
            }
        }
    }
    fn accept_projection(
        &mut self,
        body: NodeId,
        watch: WatchId,
        completion: Completion,
    ) -> Result<Advance, Error> {
        match completion {
            Completion::Waiting(query, advanced) => {
                self.state.projections.insert(watch, query);
                Ok(Advance::Ready(advanced))
            }
            Completion::LendingChild(query, child) => {
                self.park_lending_projection(watch, query, child)?;
                Ok(Advance::Ready(false))
            }
            Completion::Complete => {
                self.state
                    .notifications
                    .clear_projection_hints(&mut self.state.infer, watch)
                    .map_err(|reason| self.error(body, reason))?;
                self.state
                    .infer
                    .cancel_watch(watch)
                    .map_err(|e| self.error(body, e))?;
                Ok(Advance::Ready(true))
            }
            Completion::Dependency(requirement, continuation) => {
                let source = self.key(continuation.node());
                self.state
                    .projections
                    .data
                    .get_or_insert_with(Default::default)
                    .continuation = Some(continuation);
                Ok(Advance::Definition(super::Dependency {
                    requirement,
                    source,
                }))
            }
        }
    }
    #[expect(
        clippy::too_many_lines,
        reason = "one progress dispatch keeps the retained input, shared output and exact scope proof together across suspended and published states"
    )]
    fn complete_projection(
        &mut self,
        mut query: Query,
        resolved: bool,
        watch: WatchId,
    ) -> Result<Completion, Error> {
        let node = query.node;
        if let Some(child) = self.pending_lending_projection(&query)? {
            return Ok(Completion::LendingChild(query, child));
        }
        let input = match query.task {
            Task::Normalize { output, .. } | Task::Symbolic { output, .. } => Some(output),
            Task::Contract(_) => None,
        };
        let resolved = match self.projection_readiness(&mut query, resolved, watch)? {
            inputs::Readiness::Waiting => return Ok(Completion::Waiting(query, false)),
            inputs::Readiness::Partial => false,
            inputs::Readiness::Resolved => true,
        };
        self.prepare_universals(node)?;
        if (query.parent.is_some() || self.range_parent_readiness(&query)?)
            && let Some(owner) = self.advance_projection_parent(&mut query, watch, resolved)?
        {
            return Ok(Completion::Dependency(
                super::Requirement::from(owner),
                Continuation::Parent {
                    query: Box::new(query),
                    watch,
                },
            ));
        }
        if resolved
            && matches!(
                query.parent.as_deref(),
                Some(parents::Parent::Waiting { .. })
            )
        {
            return Ok(Completion::Waiting(query, false));
        }
        let first = self
            .facts
            .body_regions
            .frontier(self.state.body)
            .map_err(|_| self.error(node, "body projection region space exhausted"))?;
        let mut proof = Obligations::new(first);
        let scope = self
            .state
            .projections
            .data
            .as_ref()
            .ok_or_else(|| self.error(node, "missing source proof scopes"))?
            .scopes
            .scope_plan()
            .enter(query.scope, &mut proof)
            .map_err(|e| self.error(node, e))?;
        let published = match query.task {
            Task::Symbolic { input, output } => Some((input, output)),
            Task::Normalize { .. } | Task::Contract(_) => None,
        };
        match query.task {
            Task::Contract(contract) => {
                self.complete_contract(node, scope, contract, &mut proof)?;
            }
            Task::Normalize { input: term, .. } | Task::Symbolic { input: term, .. }
                if !resolved =>
            {
                let expose = matches!(query.task, Task::Normalize { .. });
                let pending_parent = matches!(
                    query.parent.as_deref(),
                    Some(parents::Parent::Waiting { .. })
                );
                match self.select_projection(
                    node,
                    scope,
                    term,
                    &mut proof,
                    expose,
                    pending_parent,
                )? {
                    selection::Progress::Normalize(result) => {
                        return self.start_projection_normalization(
                            query,
                            watch,
                            proof,
                            scope,
                            normalization::Input::Selected(result),
                        );
                    }
                    selection::Progress::Complete => {
                        if let Task::Normalize { output, .. } = query.task {
                            let ty = self
                                .state
                                .infer
                                .resolved(&mut self.facts.types, term)
                                .map_err(|e| self.error(node, e))?;
                            self.state
                                .infer
                                .apply_normalization(&mut self.facts.types, output, ty)
                                .map_err(|e| self.error(node, e))?;
                        }
                    }
                    selection::Progress::Symbolic(result) => {
                        let Task::Normalize { input, output } = query.task else {
                            return Err(self.error(node, "symbolic result was already published"));
                        };
                        if self
                            .state
                            .infer
                            .is_projection_root(&self.facts.types, output)
                            .map_err(|e| self.error(node, e))?
                        {
                            self.state
                                .infer
                                .publish_projection(&self.facts.types, output, result)
                                .map_err(|e| self.error(node, e))?;
                        } else {
                            self.deferred_equation_in_scope(
                                node,
                                query.scope,
                                output,
                                result,
                                Relation::Equality,
                            )?;
                        }
                        query.task = Task::Symbolic { input, output };
                        proof
                            .retain_body(self.facts, self.state.body, self.key(node))
                            .map_err(|e| self.error(node, e))?;
                        self.defer_normalization(node, query.scope, result)?;
                        self.published_normalization(node, output)?;
                        return Ok(Completion::Waiting(query, true));
                    }
                    selection::Progress::InputsRefined => {
                        proof
                            .retain_body(self.facts, self.state.body, self.key(node))
                            .map_err(|e| self.error(node, e))?;
                        self.state
                            .infer
                            .retry_watch(watch)
                            .map_err(|e| self.error(node, e))?;
                        return Ok(Completion::Waiting(query, true));
                    }
                    selection::Progress::AwaitInputs => {
                        self.defer_input_normalizations(&mut query, term, watch)?;
                        return Ok(Completion::Waiting(query, false));
                    }
                    selection::Progress::AwaitChange => {
                        return self.refine_projection_parent(query, watch);
                    }
                    selection::Progress::AwaitResolution => {
                        self.state
                            .infer
                            .await_resolution(watch)
                            .map_err(|e| self.error(node, e))?;
                        return Ok(Completion::Waiting(query, false));
                    }
                }
            }
            Task::Normalize { input: term, .. } | Task::Symbolic { input: term, .. } => {
                let ty = self
                    .state
                    .infer
                    .resolved(&mut self.facts.types, term)
                    .map_err(|e| self.error(node, e))?;
                if matches!(
                    self.availability,
                    crate::sema::traits::implementations::Availability::Declarations
                ) {
                    return self.start_projection_normalization(
                        query,
                        watch,
                        proof,
                        scope,
                        normalization::Input::Resolved(ty),
                    );
                }
                let ty = self.normalize_body_type(node, &mut proof, scope, ty)?;
                let target = match query.task {
                    Task::Normalize { output, .. } => output,
                    _ => term,
                };
                self.state
                    .infer
                    .apply_normalization(&mut self.facts.types, target, ty)
                    .map_err(|e| self.error(node, e))?;
            }
        }
        if let Some((input, output)) = published {
            self.deferred_equation_in_scope(node, query.scope, input, output, Relation::Equality)?;
        }
        proof
            .retain_body(self.facts, self.state.body, self.key(node))
            .map_err(|e| self.error(node, e))?;
        if published.is_none()
            && let Some(input) = input
        {
            self.published_normalization(node, input)?;
        }
        Ok(Completion::Complete)
    }
    fn normalize_body_type(
        &mut self,
        node: NodeId,
        proof: &mut Obligations,
        scope: ScopeId,
        ty: TypeId,
    ) -> Result<TypeId, Error> {
        if self.facts.types.contains_projections(ty) == Some(false) {
            return Ok(ty);
        }
        // The body owns one immutable environment. A root-scope result with no
        // lifetime evidence can be reused without copying or freshening proof.
        let cacheable = scope == ScopeId::ROOT
            && proof.is_empty()
            && self.facts.types.has_free_regions(ty, 0) == Some(false);
        if cacheable
            && let Some(&result) = self
                .state
                .projections
                .data
                .as_ref()
                .and_then(|data| data.normal_forms.get(&ty))
        {
            return Ok(result);
        }
        let environment = self.resolved_projection_environment(node, ty)?;
        let reusable = cacheable
            // This cache belongs to the body's aliased caller environment.
            && self.facts.types.escaping_binders(ty) == Some(0)
            && matches!(
                self.availability,
                crate::sema::traits::implementations::Availability::Validated
            )
            && self.facts.types.nominal_sizes_sealed()
            && self.facts.types.contains_projected_sizes(ty) == Some(true);
        let completed = reusable.then(|| {
            self.state
                .projections
                .data
                .get_or_insert_with(Default::default)
                .completed
                .get_or_insert_with(Default::default)
                .as_mut()
        });
        let report = self.report;
        let availability = self.availability;
        let (result, steps) = crate::sema::projections::normalize_reusing_ready(
            self.facts,
            environment.as_ref(),
            proof,
            scope,
            ty,
            (self.availability, Some(self.state.body)),
            (completed, &mut |facts, dependency| {
                if let crate::sema::traits::selection::Dependency::SourceResultContracts(member) =
                    dependency
                    && crate::sema::compiler_items::field_protocol::prepare_result_dependency(
                        report,
                        facts,
                        member,
                        availability,
                    )
                    .map_err(|_| "Field result contract preparation failed")?
                {
                    return Ok(true);
                }
                crate::sema::declarations::iteration::range_contracts::prepare_dependency(
                    report,
                    facts,
                    dependency,
                    availability,
                )
            }),
        )
        .map_err(|e| self.projection_selection_failure(node, e))?;
        self.state
            .infer
            .account_work(steps)
            .map_err(|e| self.error(node, e))?;
        if cacheable && proof.is_empty() {
            self.state
                .projections
                .data
                .get_or_insert_with(Default::default)
                .normal_forms
                .insert(ty, result);
        }
        Ok(result)
    }
}
