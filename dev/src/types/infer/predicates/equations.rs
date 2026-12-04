//! Probe a complete trait goal without separating roots that share inference variables.
use super::{
    Argument, Canonical, CanonicalArgument, Context, Error, Predicate, Requirement, Store,
};
use crate::support::hash::HashSet;
use crate::types::parameters::predicates::Bound;

#[derive(Clone, Copy)]
enum Relation {
    Shape,
    Scoped,
}

impl Context {
    /// Commit a proved predicate's inputs and result to the originating graph.
    /// The caller must already have proved normalization and retain its evidence.
    /// Projection input equations here identify that query; they never infer inputs
    /// from an independently equal result.
    /// # Errors
    /// Rejects changed predicate kinds, malformed projections and failed equations.
    pub fn equate_proved_predicate(
        &mut self,
        store: &mut Store,
        goal: &Predicate,
        proof: Canonical,
    ) -> Result<(), Error> {
        if let Some(bound) = goal.builtin_bound() {
            if bound != proof.bound {
                return Err(Error::Mismatch);
            }
            return self.equate_canonical_input(store, goal.subject(), proof.ty, &[], None);
        }
        let Some(result) = goal.projection_result() else {
            return self.equate_trait_predicate(store, goal, proof);
        };
        let Bound::ProjectionEqual(expected) = proof.bound else {
            return Err(Error::Mismatch);
        };
        let Some(crate::types::Kind::Projection(application)) = store.kind(proof.ty) else {
            return Err(Error::InvalidIdentity);
        };
        let original = self.projection_application(store, goal.subject())?;
        self.equate_projection_inputs(store, &original, application)?;
        // The proved normal form is installed as `apply_normalization` installs
        // one: its rigid projection roots need no further normalization, so an
        // unresolved result binds to it. Projections in the result still block.
        let normal = self.known(store, expected)?;
        self.retain_opaque_results(store, normal)?;
        self.equate_canonical_input(store, result, expected, &[], None)
    }

    /// Existential header compatibility, with lifetime proof deliberately deferred.
    /// This overapproximation may establish disjointness, never body permissions.
    /// # Errors
    /// Rejects incompatible traits/arguments, malformed data and exhausted inference work.
    pub fn equate_predicate_shapes(
        &mut self,
        store: &Store,
        left: &Predicate,
        right: &Predicate,
    ) -> Result<(), Error> {
        self.relate_predicates(store, left, right, Relation::Shape)
    }

    /// Equate inferred goals with shared type/const variables on either side.
    /// Callable-local regions stay scoped; outer equalities remain proof obligations.
    /// Probe alternatives in isolated contexts before committing a selected header.
    /// # Errors
    /// Rejects mismatches, local lifetime capture, occurs cycles and exhausted work.
    pub fn equate_predicates(
        &mut self,
        store: &Store,
        left: &Predicate,
        right: &Predicate,
    ) -> Result<(), Error> {
        self.relate_predicates(store, left, right, Relation::Scoped)
    }

    fn relate_predicates(
        &mut self,
        store: &Store,
        left: &Predicate,
        right: &Predicate,
        relation: Relation,
    ) -> Result<(), Error> {
        if let (Requirement::Builtin(Bound::Auto(a)), Requirement::Builtin(Bound::Auto(b))) =
            (&left.requirement, &right.requirement)
        {
            if a != b {
                return Err(Error::Mismatch);
            }
            return self.relate_predicate_types(store, left.subject, right.subject, relation);
        }
        let (Some((left_item, left_effect, actual)), Some((right_item, right_effect, expected))) =
            (left.trait_parts(), right.trait_parts())
        else {
            return Err(Error::InvalidIdentity);
        };
        if left_item != right_item
            || actual.len() != expected.len()
            || (matches!(relation, Relation::Scoped) && left_effect != right_effect)
        {
            return Err(Error::Mismatch);
        }
        self.account_work(1 + actual.len())?;
        if matches!(relation, Relation::Scoped) {
            let subject = (Argument::Type(left.subject), Argument::Type(right.subject));
            if actual.is_empty() {
                return self.equate_input_pairs(store, std::slice::from_ref(&subject));
            }
            let inputs: Vec<_> = std::iter::once(subject)
                .chain(actual.iter().copied().zip(expected.iter().copied()))
                .collect();
            return self.equate_input_pairs(store, &inputs);
        }
        // A successful root pair remains equal under compatible later equations.
        // Share evidence only within this relation and its enclosing binder scope.
        let mut proved = (actual.len() > 1).then(HashSet::default);
        let mut relate = |context: &mut Self, left, right| {
            if let Some(proved) = &mut proved {
                let pair = (context.root(left)?, context.root(right)?);
                if !proved.insert(pair) {
                    return Ok(());
                }
            }
            context.relate_predicate_types(store, left, right, relation)
        };
        relate(self, left.subject, right.subject)?;
        for (&a, &b) in actual.iter().zip(expected) {
            match (a, b) {
                (Argument::Type(a), Argument::Type(b)) => {
                    relate(self, a, b)?;
                }
                (Argument::Const(a), Argument::Const(b)) => self.equate_consts(a, b)?,
                (Argument::Lifetime(a), Argument::Lifetime(b)) => {
                    if matches!(relation, Relation::Scoped) && a != b {
                        self.region_equalities.push((a, b));
                    }
                }
                _ => return Err(Error::Mismatch),
            }
        }
        Ok(())
    }

    fn relate_predicate_types(
        &mut self,
        store: &Store,
        left: super::TermId,
        right: super::TermId,
        relation: Relation,
    ) -> Result<(), Error> {
        match relation {
            Relation::Shape => self.equate_shape(store, left, right),
            Relation::Scoped => self.equate_scoped_terms(store, left, right),
        }
    }
    /// Import Self and every argument with one shared reachable-graph mapping.
    /// Failed candidate equations in this context cannot constrain the source.
    /// # Errors
    /// Rejects invalid identities, compact overflow and exhausted inference resources.
    pub fn import_predicate(
        &mut self,
        store: &Store,
        source: &mut Self,
        predicate: &Predicate,
    ) -> Result<Predicate, Error> {
        let mut mappings = super::super::import::Import::default();
        predicate.map_arguments(|arg| {
            self.step()?;
            mappings.argument(store, source, self, arg)
        })
    }

    /// Destructively equate a goal with one canonical assumption. Selection must
    /// probe alternatives in isolated contexts before committing these equations.
    /// Region equalities are obligations, not proof that two caller lifetimes agree.
    /// # Errors
    /// Rejects mismatched traits/arguments, invalid identities, occurs cycles and work limits.
    pub fn equate_trait_predicate(
        &mut self,
        store: &mut Store,
        predicate: &Predicate,
        assumption: Canonical,
    ) -> Result<(), Error> {
        self.equate_trait_predicate_inside(store, predicate, assumption, &[])
    }

    /// Commit selected input equations beneath the original enclosing binders.
    /// Ambient slots are rigid identities; only nested callable binders are alpha-renamed.
    /// # Errors
    /// Rejects input mismatch, capture of an ambient lifetime and exhausted work.
    pub fn equate_trait_predicate_inside(
        &mut self,
        store: &mut Store,
        predicate: &Predicate,
        assumption: Canonical,
        ambient: &[u32],
    ) -> Result<(), Error> {
        self.equate_trait_inputs(store, predicate, assumption, ambient, None)
    }

    /// Equate a goal with a premise that its own environment certified normal.
    /// A blocked pair whose goal side is a recorded rigid normal form and whose
    /// premise side is a projection subterm of that premise, with one associated
    /// item and layout, relates its inputs invariantly; its lifetimes become
    /// region equalities for the caller's region proof. Every other pair keeps
    /// the exact compare of [`Self::equate_trait_predicate`].
    /// # Errors
    /// Rejects mismatched traits/arguments, invalid identities, occurs cycles and work limits.
    pub fn equate_normal_premise(
        &mut self,
        store: &mut Store,
        predicate: &Predicate,
        assumption: Canonical,
    ) -> Result<(), Error> {
        let mut premise = super::normal_premises::Premise::new(assumption);
        self.equate_trait_inputs(store, predicate, assumption, &[], Some(&mut premise))
    }

    fn equate_trait_inputs(
        &mut self,
        store: &mut Store,
        predicate: &Predicate,
        assumption: Canonical,
        ambient: &[u32],
        premise: Option<&mut super::normal_premises::Premise>,
    ) -> Result<(), Error> {
        let Some((item, effect, arguments)) = predicate.trait_parts() else {
            return Err(Error::Mismatch);
        };
        let Some((id, constness)) = assumption.bound.trait_parts() else {
            return Err(Error::Mismatch);
        };
        if !constness.proves(effect) {
            return Err(Error::Mismatch);
        }
        let application = store.trait_application(id).ok_or(Error::InvalidIdentity)?;
        if application.item != item {
            return Err(Error::Mismatch);
        }
        self.equate_canonical_inputs(
            store,
            Some((predicate.subject, assumption.ty)),
            arguments,
            application.arguments,
            ambient,
            premise,
        )
    }

    pub(in crate::types::infer) fn equate_canonical_inputs(
        &mut self,
        store: &mut Store,
        subject: Option<(super::TermId, super::TypeId)>,
        inferred: &[Argument],
        arguments: crate::types::GenericArgs,
        ambient: &[u32],
        mut premise: Option<&mut super::normal_premises::Premise>,
    ) -> Result<(), Error> {
        let count = store
            .arguments(arguments)
            .ok_or(Error::InvalidIdentity)?
            .len();
        if count != inferred.len() {
            return Err(Error::Mismatch);
        }
        self.account_work(usize::from(subject.is_some()) + count)?;
        let mut proved = (count > 1).then(HashSet::default);
        let mut equate = |context: &mut Self, store: &mut Store, term, ty| {
            if let Some(proved) = &mut proved
                && !proved.insert((context.root(term)?, ty))
            {
                return Ok(());
            }
            context.equate_canonical_input(store, term, ty, ambient, premise.as_deref_mut())
        };
        if let Some((term, ty)) = subject {
            equate(self, store, term, ty)?;
        }
        for (index, &inferred) in inferred.iter().enumerate() {
            let canonical = store
                .arguments(arguments)
                .and_then(|mut arguments| arguments.nth(index))
                .ok_or(Error::InvalidIdentity)?;
            match (inferred, canonical) {
                (Argument::Type(term), CanonicalArgument::Type(ty)) => {
                    equate(self, store, term, ty)?;
                }
                (Argument::Const(term), CanonicalArgument::Const(id)) => {
                    let known = self.known_const(store, id)?;
                    self.equate_consts(term, known)?;
                }
                (Argument::Lifetime(a), CanonicalArgument::Lifetime(b)) => {
                    self.equate_regions_inside(a, b, ambient)?;
                }
                _ => return Err(Error::Mismatch),
            }
        }
        Ok(())
    }
    // Equal canonical operations are congruent. This never guesses their inputs
    // from result equality, and unchanged opaque inputs do not need a normal form.
    fn equate_canonical_input(
        &mut self,
        store: &mut Store,
        term: super::TermId,
        canonical: super::TypeId,
        ambient: &[u32],
        premise: Option<&mut super::normal_premises::Premise>,
    ) -> Result<(), Error> {
        self.step()?;
        let term = self.root(term)?;
        if self.settled_type(term) == Some(canonical) {
            return Ok(());
        }
        let projected = store
            .contains_projections(canonical)
            .ok_or(Error::InvalidIdentity)?;
        if projected {
            match self.resolved(store, term) {
                Ok(original) if original == canonical => return Ok(()),
                Ok(_) | Err(Error::Unresolved) => {}
                Err(error) => return Err(error),
            }
        }
        let known = self.known(store, canonical)?;
        let compare_projected = ambient.is_empty()
            && projected
            && !store
                .contains_callables(canonical)
                .ok_or(Error::InvalidIdentity)?;
        let function_item = matches!(
            store.kind(canonical),
            Some(crate::types::Kind::FunctionItem { .. })
        );
        if !compare_projected && !function_item && !self.has_rigid_marks() {
            return self.equate_scoped_inside(store, term, known, ambient);
        }
        let mut blocked = Vec::new();
        self.equate_scoped_graph(
            store,
            term,
            known,
            ambient,
            Some(super::super::scoped::Blocked::Pairs(&mut blocked)),
        )?;
        for &(left, right) in &blocked {
            let (left, right) = (self.root(left)?, self.root(right)?);
            // A finished projection has a rigid identity. A premise with a
            // different concrete head cannot prevent trying an implementation.
            if self.rigid_against(store, left, right)? || self.rigid_against(store, right, left)? {
                return Err(Error::Mismatch);
            }
        }
        if compare_projected {
            // A hole may name a complete canonical projection. Only comparisons
            // between results wait; they never infer a projection's inputs.
            if let Some(premise) = premise {
                return self.relate_normal_premise(store, blocked, Some(premise));
            }
            for (left, right) in blocked {
                if self.resolved(store, left)? != self.resolved(store, right)? {
                    return Err(Error::Normalization);
                }
            }
            return Ok(());
        }
        if blocked.is_empty() {
            return Ok(());
        }
        if !function_item {
            return Err(Error::Normalization);
        }
        match self.resolved(store, term) {
            Ok(original) if original == canonical => Ok(()),
            Ok(_) | Err(Error::Unresolved) => Err(Error::Normalization),
            Err(error) => Err(error),
        }
    }
}
