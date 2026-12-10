//! Shared structural field plans retain raw projection roots, never caller permission.
mod dependencies;
mod graph;
use super::{model::Declarations, projections::Concrete};
use crate::support::hash::HashSet;
use crate::types::lifetime_proof::{Obligations, ScopeId};
use crate::types::{ItemId, TypeId};
pub(crate) use graph::Registry;
use graph::{Recipe, RecipeId};
#[cfg(test)]
#[path = "../../tests/invariants/stored_fields.rs"]
mod tests;

/// One caller body and root lifetime scope. Successful queries must retain their
/// supplied proof in that caller before completed recipes can be reused.
#[derive(Default)]
pub(crate) struct Preparation {
    complete: HashSet<RecipeId>,
    steps: usize,
}
/// A structural walk and caller proof keep their exact frontier across waits.
pub(crate) struct Query {
    graph: Option<graph::Build>,
    work: Vec<RecipeId>,
    seen: HashSet<RecipeId>,
    field: Option<(TypeId, TypeId)>,
    complete: bool,
}
pub(crate) enum Progress {
    Complete,
    Normalize(TypeId),
    Nominal(ItemId),
}
impl Query {
    pub fn new(root: TypeId) -> Self {
        Self::with(graph::Build::new(root))
    }
    fn with(graph: graph::Build) -> Self {
        Self {
            graph: Some(graph),
            work: Vec::new(),
            seen: HashSet::default(),
            field: None,
            complete: false,
        }
    }
    fn normalized(
        &mut self,
        facts: &mut Declarations,
        normal: TypeId,
        steps: usize,
    ) -> Result<(), &'static str> {
        if let Some(graph) = &mut self.graph {
            graph.normalized(facts, normal)?;
            facts
                .stored_fields
                .as_mut()
                .ok_or("missing storage registry")?
                .charge(steps)?;
        } else {
            let (_, expected) = self
                .field
                .take()
                .ok_or("storage proof has no pending field")?;
            if normal != expected {
                return Err("independent storage normalization changed a completed field");
            }
        }
        Ok(())
    }
}
/// A parameterized nominal's projected fields, as in core's `Atomic<*mut T>`,
/// normalize in a premise-free session. The nominal's declared bounds hold
/// wherever it is well formed, so a normal form that no caller premise selected
/// holds in each such scope. This producer discharges its proof closed; a
/// field that needs a caller premise stays an error. Its work, including a
/// failed attempt's, is added to the caller's counter.
pub(crate) fn prepare_premise_free(
    facts: &mut Declarations,
    root: TypeId,
    work: &mut usize,
) -> Result<(), String> {
    prepare_premise_free_with(facts, root, work, None)
}

pub(crate) fn prepare_premise_free_with(
    facts: &mut Declarations,
    root: TypeId,
    work: &mut usize,
    preparation: Option<&mut (dyn crate::sema::dispatch::Preparation + '_)>,
) -> Result<(), String> {
    prepare_with_policy(facts, root, work, preparation, true)
}

/// Ensure `root` and every transitive projected field it reaches have their
/// normalized storage shapes published in the shared registry, without
/// replaying already-published recipes when the caller drops its lifetime proof.
/// The registry accounts for both traversal and local projection work.
pub(crate) fn populate_concrete(
    facts: &mut Declarations,
    root: TypeId,
    first: impl FnOnce(&mut Declarations) -> Result<u32, &'static str>,
    nested: &mut usize,
) -> Result<(), &'static str> {
    let mut graph = graph::Build::new(root);
    let Some(mut raw) = concrete_field(facts, &mut graph)? else {
        return Ok(());
    };
    // Most roots only publish structural recipes. Observe their lifetime
    // frontier only if this graph actually needs a projection proof.
    let mut proof = Obligations::new(first(facts)?);
    let mut session = super::projections::concrete(&mut proof, ScopeId::ROOT)?;
    let result = (|| {
        loop {
            let (normal, steps) = session.normalize(facts, raw)?;
            graph.normalized(facts, normal)?;
            facts
                .stored_fields
                .as_mut()
                .ok_or("missing storage registry")?
                .charge(steps)?;
            let Some(next) = concrete_field(facts, &mut graph)? else {
                return Ok(());
            };
            raw = next;
        }
    })();
    *nested = nested.saturating_add(session.nested_work());
    result
}

fn concrete_field(
    facts: &mut Declarations,
    graph: &mut graph::Build,
) -> Result<Option<TypeId>, &'static str> {
    let mut registry = facts.stored_fields.take().unwrap_or_default();
    let progress = graph.advance(&mut registry, facts);
    facts.stored_fields = Some(registry);
    match progress? {
        graph::Progress::Complete(_) => Ok(None),
        graph::Progress::Nominal(_) => Err("missing aggregate field template"),
        graph::Progress::Normalize(raw) => Ok(Some(raw)),
    }
}

/// Prepare normalized storage for a body-local concrete type whose lifetime
/// obligations belong to its enclosing body contract rather than a closed scope.
pub(crate) fn prepare_body_storage_with(
    facts: &mut Declarations,
    root: TypeId,
    work: &mut usize,
    preparation: Option<&mut (dyn crate::sema::dispatch::Preparation + '_)>,
) -> Result<(), String> {
    prepare_with_policy(facts, root, work, preparation, false)
}

fn prepare_with_policy(
    facts: &mut Declarations,
    root: TypeId,
    work: &mut usize,
    preparation: Option<&mut (dyn crate::sema::dispatch::Preparation + '_)>,
    close_regions: bool,
) -> Result<(), String> {
    let before = facts.stored_field_work().steps;
    let mut proof = Obligations::new(facts.body_regions.probe_frontier()?);
    let mut session = super::projections::concrete(&mut proof, ScopeId::ROOT)?;
    let mut entry = Preparation::default();
    let result = entry.prepare_query_with(
        facts,
        Query::with(graph::Build::premise_free(root)),
        &mut session,
        preparation,
    );
    *work = work.saturating_add(
        facts
            .stored_field_work()
            .steps
            .saturating_sub(before)
            .saturating_add(entry.steps())
            .saturating_add(session.nested_work()),
    );
    drop(session);
    result?;
    if !close_regions {
        return Ok(());
    }
    super::discharge::closed(
        facts,
        &proof,
        "parameterized storage lifetime requirement is not satisfied",
    )
}
impl Preparation {
    /// Work retained by this caller, including its own projection folds.
    pub(crate) const fn steps(&self) -> usize {
        self.steps
    }
    fn charge(&mut self, count: usize) -> Result<(), &'static str> {
        self.steps = self
            .steps
            .checked_add(count)
            .filter(|steps| *steps <= 4_000_000)
            .ok_or("storage normalization work budget exceeded")?;
        Ok(())
    }
    /// Whether a published root needs no further field proof in this body.
    /// This is exactly the immediate completion of [`Self::prepare`], which
    /// then neither normalizes nor adds caller evidence.
    pub(crate) fn completed(
        &mut self,
        facts: &Declarations,
        root: TypeId,
    ) -> Result<bool, &'static str> {
        let Some(recipe) = facts.stored_fields.as_ref().and_then(|r| r.root(root)) else {
            return Ok(false);
        };
        if recipe == RecipeId::EMPTY || self.complete.contains(&recipe) {
            self.charge(1)?;
            return Ok(true);
        }
        Ok(false)
    }
    pub(crate) fn prepare(
        &mut self,
        facts: &mut Declarations,
        root: TypeId,
        session: &mut Concrete<'_>,
    ) -> Result<(), &'static str> {
        self.prepare_query(facts, Query::new(root), session)
    }
    fn prepare_query(
        &mut self,
        facts: &mut Declarations,
        query: Query,
        session: &mut Concrete<'_>,
    ) -> Result<(), &'static str> {
        self.prepare_query_with(facts, query, session, None)
    }
    fn prepare_query_with(
        &mut self,
        facts: &mut Declarations,
        mut query: Query,
        session: &mut Concrete<'_>,
        mut preparation: Option<&mut (dyn crate::sema::dispatch::Preparation + '_)>,
    ) -> Result<(), &'static str> {
        loop {
            match self.advance(facts, &mut query)? {
                Progress::Complete => return Ok(()),
                Progress::Nominal(_) => return Err("missing aggregate field template"),
                Progress::Normalize(raw) => {
                    let (normal, steps) = if let Some(service) = preparation.as_deref_mut() {
                        session.normalize_ready(facts, raw, None, &mut |facts, dependency| {
                            service
                                .prepare(facts, dependency)
                                .map_err(|_| "storage projection preparation failed")?;
                            Ok(true)
                        })?
                    } else {
                        session.normalize(facts, raw)?
                    };
                    self.normalized(facts, &mut query, normal, steps)?;
                }
            }
        }
    }
    pub(crate) fn normalized(
        &mut self,
        facts: &mut Declarations,
        query: &mut Query,
        normal: TypeId,
        steps: usize,
    ) -> Result<(), &'static str> {
        self.charge(steps)?;
        query.normalized(facts, normal, steps)
    }
    pub(crate) fn advance(
        &mut self,
        facts: &mut Declarations,
        query: &mut Query,
    ) -> Result<Progress, &'static str> {
        if query.complete {
            return Ok(Progress::Complete);
        }
        if let Some(graph) = &mut query.graph {
            // Restore the shared registry before a resolver or child declaration
            // runs. A query owns its traversal, never the global registry.
            let mut registry = facts.stored_fields.take().unwrap_or_default();
            let progress = graph.advance(&mut registry, facts);
            facts.stored_fields = Some(registry);
            match progress? {
                graph::Progress::Normalize(raw) => return Ok(Progress::Normalize(raw)),
                graph::Progress::Nominal(item) => return Ok(Progress::Nominal(item)),
                graph::Progress::Complete(recipe) => {
                    query.graph = None;
                    if recipe == RecipeId::EMPTY || self.complete.contains(&recipe) {
                        self.charge(1)?;
                        query.complete = true;
                        return Ok(Progress::Complete);
                    }
                    query.work.push(recipe);
                }
            }
        }
        if let Some((raw, _)) = query.field {
            return Ok(Progress::Normalize(raw));
        }
        let registry = facts
            .stored_fields
            .as_ref()
            .ok_or("missing storage proof registry")?;
        while let Some(id) = query.work.pop() {
            self.charge(1)?;
            if id == RecipeId::EMPTY || self.complete.contains(&id) || !query.seen.insert(id) {
                continue;
            }
            match registry.recipe(id)? {
                Recipe::Field { raw, normalized } => {
                    query.field = Some((*raw, *normalized));
                    return Ok(Progress::Normalize(*raw));
                }
                Recipe::Join(children) => {
                    self.charge(children.len())?;
                    query.work.extend(children.iter().rev().copied());
                }
            }
            if query.work.len().saturating_add(query.seen.len()) > 1_000_000 {
                return Err("storage proof pending graph budget exceeded");
            }
        }
        // A failed or suspended replay authorizes none of its visited prefix.
        self.complete.extend(query.seen.drain());
        query.complete = true;
        Ok(Progress::Complete)
    }
}
