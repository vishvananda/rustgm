use super::{ConstArgument, Dependency, Entry, Term, Terms};

enum Undo {
    Type(Term, Entry),
    Const(u32, ConstArgument),
}

fn is_binding_change(previous: Entry, next: Entry) -> bool {
    matches!(
        (previous, next),
        (Entry::Variable { .. } | Entry::Object(_), Entry::Link(_))
    ) || matches!(
        (previous, next),
        (Entry::Variable { class: before, .. }, Entry::Variable { class: after, .. })
            if before != after
    )
}

#[derive(Default)]
pub(super) struct Journal {
    depth: usize,
    entries: usize,
    consts: usize,
    changes: Vec<Undo>,
}

pub(in crate::names::types) struct Checkpoint {
    entries: usize,
    shapes: usize,
    consts: usize,
    lists: usize,
    arguments: usize,
    objects: (usize, usize),
    changes: usize,
}

impl Checkpoint {
    /// Whether `term` names an inference variable older than this checkpoint.
    pub(in crate::names::types) fn predates(&self, term: Term) -> bool {
        term.concrete().is_none() && (term.0 as usize) < self.entries
    }
}

impl Terms {
    pub(in crate::names::types) fn checkpoint(&mut self) -> Checkpoint {
        let journal = self.journal.ensure();
        if journal.depth == 0 {
            journal.entries = self.entries.len();
            journal.consts = self.consts.len();
        }
        journal.depth += 1;
        Checkpoint {
            entries: self.entries.len(),
            shapes: self.shapes.len(),
            consts: self.consts.len(),
            lists: self.lists.checkpoint(),
            arguments: self.arguments.checkpoint(),
            objects: self
                .objects
                .get()
                .map_or((0, 0), super::objects::ObjectTable::checkpoint),
            changes: journal.changes.len(),
        }
    }

    #[expect(
        clippy::needless_pass_by_value,
        reason = "resolving a transaction consumes its checkpoint to prevent a second commit or rollback"
    )]
    pub(in crate::names::types) fn resolve_checkpoint(
        &mut self,
        checkpoint: Checkpoint,
        commit: bool,
    ) {
        let journal = self.journal.indexed_mut();
        if !commit {
            for change in journal.changes.drain(checkpoint.changes..).rev() {
                match change {
                    Undo::Type(term, previous) => self.entries[term.0 as usize] = previous,
                    Undo::Const(index, previous) => self.consts[index as usize] = previous,
                }
            }
            self.entries.truncate(checkpoint.entries);
            self.shapes.truncate(checkpoint.shapes);
            self.consts.truncate(checkpoint.consts);
            self.lists.rewind(checkpoint.lists);
            self.arguments.rewind(checkpoint.arguments);
            if let Some(objects) = self.objects.get_mut() {
                objects.rewind(checkpoint.objects);
            }
        }
        journal.depth -= 1;
        if journal.depth == 0 {
            if commit {
                for change in &journal.changes {
                    match *change {
                        Undo::Type(term, previous) if (term.0 as usize) < checkpoint.entries => {
                            let next = self.entries[term.0 as usize];
                            if is_binding_change(previous, next) {
                                self.binding_revision += 1;
                                if let Some(numeric) = &mut self.numeric_observers {
                                    numeric.type_changed(term, previous, next);
                                }
                            }
                            if let Some(observers) = &mut self.observers {
                                observers.type_changed(term, previous, next);
                            }
                        }
                        Undo::Const(index, ConstArgument::Infer(previous))
                            if index == previous && (index as usize) < checkpoint.consts =>
                        {
                            if self.consts[index as usize] != ConstArgument::Infer(index) {
                                self.binding_revision += 1;
                            }
                            if let Some(observers) = &mut self.observers {
                                observers.changed(Dependency::Const(index));
                            }
                        }
                        _ => {}
                    }
                }
            }
            journal.changes.clear();
        }
    }

    /// Read primitive solutions for numeric variables that predate the
    /// preview. They cannot name its temporary terms or bound regions.
    pub(in crate::names::types) fn numeric_solutions(
        &self,
        checkpoint: &Checkpoint,
    ) -> impl Iterator<Item = (Term, super::TypeId)> {
        self.journal.indexed().changes[checkpoint.changes..]
            .iter()
            .filter_map(move |change| {
                let Undo::Type(
                    term,
                    Entry::Variable {
                        class: super::Class::Integer | super::Class::Float,
                        ..
                    },
                ) = *change
                else {
                    return None;
                };
                if !checkpoint.predates(term) {
                    return None;
                }
                Some((term, self.find_root(term).concrete()?))
            })
    }

    pub(in crate::names::types) fn preserves_bindings(&self, checkpoint: &Checkpoint) -> bool {
        self.journal.indexed().changes[checkpoint.changes..]
            .iter()
            .all(|change| match *change {
                Undo::Type(term, previous) if (term.0 as usize) < checkpoint.entries => {
                    matches!((previous, self.entries[term.0 as usize]),
                        (Entry::Variable { class, bottom, generic, .. },
                         Entry::Variable { class: next_class, bottom: next_bottom, generic: next_generic, .. })
                        if (class, bottom, generic) == (next_class, next_bottom, next_generic))
                }
                Undo::Const(index, previous) if (index as usize) < checkpoint.consts => {
                    self.consts[index as usize] == previous
                }
                _ => true,
            })
    }

    pub(super) fn prefer_caller_root(
        &self,
        left: u32,
        right: u32,
        constants: bool,
    ) -> Option<bool> {
        let journal = self.journal.get().filter(|journal| journal.depth != 0)?;
        let start = if constants {
            journal.consts
        } else {
            journal.entries
        };
        let left = (left as usize) < start;
        let right = (right as usize) < start;
        (left != right).then_some(left)
    }

    pub(super) fn set_entry(&mut self, term: Term, value: Entry) {
        let previous = self.entries[term.0 as usize];
        self.frame.record(term, previous);
        if let Some(journal) = self.journal.get_mut()
            && journal.depth != 0
        {
            journal.changes.push(Undo::Type(term, previous));
        } else {
            if is_binding_change(previous, value) {
                self.binding_revision += 1;
                if let Some(numeric) = &mut self.numeric_observers {
                    numeric.type_changed(term, previous, value);
                }
            }
            if let Some(observers) = &mut self.observers {
                observers.type_changed(term, previous, value);
            }
        }
        self.entries[term.0 as usize] = value;
    }

    pub(super) fn set_const(&mut self, index: u32, value: ConstArgument) {
        let previous = self.consts[index as usize];
        if let Some(journal) = self.journal.get_mut()
            && journal.depth != 0
        {
            journal.changes.push(Undo::Const(index, previous));
        } else if previous == ConstArgument::Infer(index) && previous != value {
            self.binding_revision += 1;
            if let Some(observers) = &mut self.observers {
                observers.changed(Dependency::Const(index));
            }
        }
        self.consts[index as usize] = value;
    }
}
