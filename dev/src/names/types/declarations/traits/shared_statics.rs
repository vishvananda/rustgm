use super::{
    Assumptions, Checker, FileId, Goal, HashSet, InitializerKind, List, Outcome, Result, Site,
    Terms, TraitProof,
};
use crate::names::external::AutoMarker;
use crate::names::source_bindings::Role;
use crate::syntax::configuration::BodyAttributeKind;

impl Checker<'_> {
    /// rustc's well-formedness check for a static that every thread can
    /// read: a static that is not `mut`, not foreign and not thread-local
    /// must have a `Sync` type, and a crate with its own language items
    /// must declare `sync` to prove it.
    pub(in crate::names::types) fn check_shared_statics(&mut self) -> Result<()> {
        let mut shared: Vec<_> = self
            .typed
            .initializers
            .iter()
            .filter(|initializer| matches!(initializer.kind, InitializerKind::Static))
            .map(|initializer| (initializer.source, initializer.ty))
            .collect();
        if shared.is_empty() {
            return Ok(());
        }
        let thread_local = self.thread_local_statics();
        shared.retain(|(source, _)| !thread_local.contains(source));
        let Some(&(first, _)) = shared.first() else {
            return Ok(());
        };
        let sync = self.graph.auto_marker_definition(AutoMarker::Sync);
        if sync.is_none() && self.graph.role(Role::Sized).is_some() {
            return Err(self.error(first, "requires `sync` lang_item"));
        }
        let mut proof = TraitProof::default();
        let mut terms = Terms::default();
        let assumptions = Assumptions::default();
        for (source, ty) in shared {
            terms.reset();
            let proven = if let Some(definition) = sync {
                let goal = Goal {
                    definition,
                    assumption_only: false,
                    origin: None,
                    subject: ty.into(),
                    lifetimes: List::EMPTY,
                    arguments: Vec::new(),
                };
                let outcome = proof.prove(self, source, &mut terms, &assumptions, &goal, None)?;
                matches!(outcome, Outcome::Proven(_))
            } else {
                // A crate over the built-in library that never names `Sync`
                // cannot implement it, so only the structural rules apply.
                proof.prove_unnamed_auto_trait(
                    self,
                    source,
                    &mut terms,
                    &assumptions,
                    (AutoMarker::Sync, ty),
                )?
            };
            if !proven {
                return Err(self.error(source, "shared static type must implement Sync"));
            }
        }
        Ok(())
    }

    fn thread_local_statics(&self) -> HashSet<Site> {
        let mut statics = HashSet::default();
        for (index, file) in self.graph.modules.files.iter().enumerate() {
            for &(owner, attribute) in &file.configuration.body_attributes {
                if matches!(attribute.kind, BodyAttributeKind::ThreadLocal)
                    && file.configuration.is_active(owner)
                    && let Some(node) = file.unwrap(owner)
                {
                    statics.insert(Site {
                        file: FileId::new(index),
                        node,
                    });
                }
            }
        }
        statics
    }
}
