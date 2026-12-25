use super::{Argument, ConstArgument, Entry, Failure, Shape, Term, Terms, Types};
use crate::fasthash::HashMap;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(in crate::names::types) enum Dependency {
    Type(u32),
    Const(u32),
}

#[derive(Default)]
pub(super) struct NumericObservers {
    next_token: u32,
    waiting: HashMap<u32, Vec<u32>>,
    ready: Vec<u32>,
}

impl NumericObservers {
    pub(super) fn type_changed(&mut self, term: Term, previous: Entry, next: Entry) {
        match (previous, next) {
            (Entry::Variable { .. } | Entry::Object(_), Entry::Link(_)) => {
                if let Some(watchers) = self.waiting.remove(&term.0) {
                    self.ready.extend(watchers);
                }
            }
            (Entry::Variable { class: before, .. }, Entry::Variable { class: after, .. })
                if before != after =>
            {
                if let Some(watchers) = self.waiting.get(&term.0) {
                    self.ready.extend_from_slice(watchers);
                }
            }
            _ => {}
        }
    }
}

#[derive(Default)]
pub(super) struct Observers {
    waiting: HashMap<Dependency, Vec<u32>>,
    ready: Vec<u32>,
    // A family producer may precede its consumer (a binding) or follow
    // it (a nested call). Track both ends as result classes merge.
    family_results: HashMap<Term, (usize, usize)>,
    parent: Option<Box<Observers>>,
}

impl Observers {
    pub(super) fn type_changed(&mut self, term: Term, previous: Entry, next: Entry) {
        let dependency = Dependency::Type(term.0);
        match (previous, next) {
            (Entry::Variable { .. } | Entry::Object(_), Entry::Link(target)) => {
                self.linked(dependency, Some((term, target)));
            }
            (Entry::Variable { class: before, .. }, Entry::Variable { class: after, .. })
                if before != after =>
            {
                // The variable is still a root. Wake the goals and leave their
                // subscriptions in place for the eventual binding.
                let mut scope = Some(self);
                while let Some(writable) = scope {
                    if let Some(watchers) = writable.waiting.get(&dependency) {
                        writable.ready.extend_from_slice(watchers);
                    }
                    scope = writable.parent.as_deref_mut();
                }
            }
            _ => {}
        }
    }

    pub(super) fn changed(&mut self, dependency: Dependency) {
        self.linked(dependency, None);
    }

    fn linked(&mut self, dependency: Dependency, link: Option<(Term, Term)>) {
        let mut scope = Some(self);
        while let Some(writable) = scope {
            if !writable.family_results.is_empty()
                && let Some((term, target)) = link
                && let Some(slot) = writable.family_results.remove(&term)
                && target.concrete().is_none()
            {
                let (first, last) = writable.family_results.entry(target).or_insert(slot);
                *first = (*first).min(slot.0);
                *last = (*last).max(slot.1);
            }
            if let Some(watchers) = writable.waiting.remove(&dependency) {
                writable.ready.extend(watchers);
            }
            scope = writable.parent.as_deref_mut();
        }
    }
}

impl Terms {
    pub(in crate::names::types) fn enter_observer_scope(&mut self) {
        if let Some(parent) = self.observers.take() {
            self.observers = Some(Box::new(Observers {
                parent: Some(parent),
                ..Observers::default()
            }));
        }
    }

    pub(in crate::names::types) fn leave_observer_scope(&mut self) {
        self.observers = self.observers.take().and_then(|watches| watches.parent);
    }

    pub(in crate::names::types) fn observe_family(&mut self, result: Term, slot: usize) {
        self.observers
            .get_or_insert_with(Box::default)
            .family_results
            .insert(result, (slot, slot));
    }

    pub(in crate::names::types) fn family_producer(
        &self,
        root: Term,
        consumer: usize,
    ) -> Option<usize> {
        let &(first, last) = self.observers.as_ref()?.family_results.get(&root)?;
        (first != last).then_some(if consumer == first { last } else { first })
    }

    pub(in crate::names::types) fn observe(&mut self, dependency: Dependency, id: u32) {
        self.observers
            .get_or_insert_with(Box::default)
            .waiting
            .entry(dependency)
            .or_default()
            .push(id);
    }

    pub(in crate::names::types) fn ready_observers(&mut self, ready: &mut Vec<u32>) {
        if let Some(observers) = &mut self.observers {
            std::mem::swap(ready, &mut observers.ready);
        }
    }

    pub(in crate::names::types) fn stop_observing(&mut self) {
        // Drop the watcher lists after their last consumer.
        if let Some(watches) = &mut self.observers
            && watches.parent.is_some()
        {
            watches.family_results.clear();
            watches.waiting.clear();
            watches.ready.clear();
        } else {
            self.observers = None;
        }
    }

    pub(in crate::names::types) fn alloc_numeric_token(&mut self) -> u32 {
        let numeric = self.numeric_observers.get_or_insert_with(Box::default);
        let token = numeric.next_token;
        numeric.next_token = numeric.next_token.wrapping_add(1);
        token
    }

    pub(in crate::names::types) fn observe_numeric(&mut self, dependency: Dependency, token: u32) {
        if let Dependency::Type(root) = dependency {
            self.numeric_observers
                .get_or_insert_with(Box::default)
                .waiting
                .entry(root)
                .or_default()
                .push(token);
        }
    }

    pub(in crate::names::types) fn mark_numeric_ready(&mut self, token: u32) {
        self.numeric_observers
            .get_or_insert_with(Box::default)
            .ready
            .push(token);
    }

    pub(in crate::names::types) fn has_ready_numeric(&self) -> bool {
        self.numeric_observers
            .as_deref()
            .is_some_and(|numeric| !numeric.ready.is_empty())
    }

    pub(in crate::names::types) fn take_ready_numeric(&mut self, out: &mut Vec<u32>) {
        out.clear();
        if let Some(numeric) = &mut self.numeric_observers {
            std::mem::swap(out, &mut numeric.ready);
        }
    }

    pub(in crate::names::types) fn requeue_numeric_ready(&mut self, token: u32) {
        if let Some(numeric) = &mut self.numeric_observers {
            numeric.ready.push(token);
        }
    }

    pub(in crate::names::types) fn clear_numeric_observers(&mut self) {
        self.numeric_observers = None;
    }

    pub(in crate::names::types) fn dependencies(
        &mut self,
        types: &Types,
        arguments: impl Iterator<Item = Argument>,
        dependencies: &mut Vec<Dependency>,
    ) -> Result<(), Failure> {
        self.walk.clear();
        self.generation = self.generation.wrapping_add(1);
        if self.generation == 0 {
            self.seen.fill(0);
            self.generation = 1;
        }
        for argument in arguments {
            match argument {
                Argument::Type(term) => self.walk.push(term),
                Argument::Const(value) => self.const_dependency(value, dependencies),
            }
        }
        while let Some(term) = self.walk.pop() {
            let term = self.root(term);
            if term.concrete().is_some() {
                continue;
            }
            let index = term.0 as usize;
            if index >= self.seen.len() {
                self.seen.resize(self.entries.len(), 0);
            }
            if std::mem::replace(&mut self.seen[index], self.generation) == self.generation {
                continue;
            }
            self.spend()?;
            if let Some(shape) = self.shape(types, term) {
                self.push_children(types, term, shape);
                match shape {
                    Shape::DependentArray(_, length) => self.const_dependency(
                        ConstArgument::from_array_parameter(length),
                        dependencies,
                    ),
                    Shape::Aggregate(_, _, _, arguments)
                    | Shape::Item(_, _, arguments, _)
                    | Shape::Closure(_, _, arguments, _) => {
                        for index in 0..self.arguments.get(arguments).len() {
                            if let Argument::Const(value) = self.arguments.get(arguments)[index] {
                                self.const_dependency(value, dependencies);
                            }
                        }
                    }
                    _ => {}
                }
            } else if let Entry::Object(index) = self.entries[index] {
                self.object_dependencies(index, dependencies);
            } else {
                dependencies.push(Dependency::Type(term.0));
            }
        }
        dependencies.sort_unstable();
        dependencies.dedup();
        Ok(())
    }

    pub(super) fn const_dependency(
        &mut self,
        value: ConstArgument,
        dependencies: &mut Vec<Dependency>,
    ) {
        if let ConstArgument::Infer(index) = self.const_root(value) {
            dependencies.push(Dependency::Const(index));
        }
    }
}
