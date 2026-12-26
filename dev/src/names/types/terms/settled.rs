//! Track the creator terms a closure body binds, including open captured
//! storage. The two bodies share type inference but use different names
//! for lifetimes. A creator link must never bypass the translation back to
//! the creator's lifetime frame.

use crate::fasthash::HashMap;
use crate::on_demand::OnDemand;

use super::{Entry, Term, Terms};

/// Remember only the first binding of each older term that changes. In
/// particular, no table is allocated if the body only binds its own terms.
#[derive(Default)]
pub(in crate::names::types) struct Frame {
    first_local: u32,
    previous: OnDemand<HashMap<Term, Entry>>,
}

impl Frame {
    pub(super) fn record(&mut self, term: Term, entry: Entry) {
        if term.0 < self.first_local {
            self.previous.ensure().entry(term).or_insert(entry);
        }
    }
}

impl Terms {
    pub(in crate::names::types) fn enter_closure_frame(&mut self) -> Frame {
        let first_local = crate::arena_index::offset(self.entries.len());
        std::mem::replace(
            &mut self.frame,
            Frame {
                first_local,
                previous: OnDemand::default(),
            },
        )
    }

    pub(in crate::names::types) fn is_enclosing_frame_term(&self, term: Term) -> bool {
        let root = self.find_root(term);
        if root.concrete().is_some() || self.frame.first_local == 0 {
            return false;
        }
        root.0 < self.frame.first_local
            || self
                .frame
                .previous
                .get()
                .is_some_and(|changes| changes.keys().any(|&outer| self.find_root(outer) == root))
    }

    /// Include the bindings the body made outside its contextual signature.
    /// A speculative binding that was rolled back has no link to export.
    pub(in crate::names::types) fn include_creator_bindings(&self, holes: &mut Vec<Term>) {
        let Some(changes) = self.frame.previous.get() else {
            return;
        };
        let before = holes.len();
        holes.extend(changes.iter().filter_map(|(&term, &previous)| {
            (!matches!(previous, Entry::Link(_))
                && matches!(self.entries[term.0 as usize], Entry::Link(_)))
            .then_some(term)
        }));
        if before != holes.len() {
            holes.sort_unstable_by_key(|term| term.0);
            holes.dedup();
        }
    }

    /// Undo path compression across the frame boundary. A creator alias
    /// should keep reaching the binding we export, even if the body resolved
    /// it all the way to a concrete type with body-local region names.
    pub(in crate::names::types) fn leave_closure_frame(&mut self, outer: Frame) {
        let mut frame = std::mem::replace(&mut self.frame, outer);
        let Some(changes) = frame.previous.take() else {
            return;
        };
        for (term, previous) in *changes {
            let Entry::Link(now) = self.entries[term.0 as usize] else {
                continue;
            };
            self.frame.record(term, previous);
            if let Entry::Link(old) = previous
                && old != now
            {
                self.set_entry(term, previous);
            }
        }
    }
}
