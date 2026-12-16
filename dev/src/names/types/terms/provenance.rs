use crate::fasthash::{HashMap, HashSet};

use super::{Argument, ConstArgument, Entry, Failure, List, Term, Terms, TypeId, Types};

/// Source types for one substituted graph. A deferred projection's result
/// term can have a source type distinct from the term's inference binding.
#[derive(Default)]
pub(in crate::names::types) struct ProjectionProvenance {
    originals: HashMap<Term, TypeId>,
    arguments: Vec<Argument>,
    result_inputs: HashSet<Term>,
}

impl ProjectionProvenance {
    pub(in crate::names::types) fn clear(&mut self) {
        const RETAIN: usize = 256;
        if self.originals.capacity() > RETAIN
            || self.arguments.capacity() > RETAIN
            || self.result_inputs.capacity() > RETAIN
        {
            *self = Self::default();
        } else {
            self.originals.clear();
            self.arguments.clear();
            self.result_inputs.clear();
        }
    }

    pub(in crate::names::types) fn mark_result_input(&mut self, term: Term) {
        self.result_inputs.insert(term);
    }

    pub(in crate::names::types) fn is_result_input(&self, term: Term) -> bool {
        self.result_inputs.contains(&term)
    }

    pub(in crate::names::types) fn has_term_inputs(subject: Term, arguments: &[Argument]) -> bool {
        subject.concrete().is_none()
            || arguments
                .iter()
                .any(|arg| matches!(arg, Argument::Type(term) if term.concrete().is_none()))
    }

    pub(in crate::names::types) fn retain(&mut self, term: Term, original: TypeId) {
        self.originals.insert(term, original);
    }

    pub(in crate::names::types) fn inputs(
        &mut self,
        types: &mut Types,
        terms: &mut Terms,
        subject: Term,
        arguments: &[Argument],
    ) -> Result<Option<(TypeId, List)>, Failure> {
        if self.originals.is_empty() || !Self::has_term_inputs(subject, arguments) {
            return Ok(None);
        }
        self.arguments.clear();
        let Some(subject) = self.finish_original(types, terms, subject)? else {
            return Ok(None);
        };
        for &argument in arguments {
            let argument = match argument {
                Argument::Type(term) => {
                    let Some(ty) = self.finish_original(types, terms, term)? else {
                        return Ok(None);
                    };
                    ty.into()
                }
                Argument::Const(value) => match terms.const_root(value) {
                    ConstArgument::Infer(_) => return Ok(None),
                    value => Argument::Const(value),
                },
            };
            self.arguments.push(argument);
        }
        Ok(Some((subject, types.arguments.intern(&self.arguments))))
    }

    fn finish_original(
        &mut self,
        types: &mut Types,
        terms: &mut Terms,
        term: Term,
    ) -> Result<Option<TypeId>, Failure> {
        let term = self.root(terms, term);
        if let Some(ty) = term.concrete() {
            return Ok(Some(ty));
        }
        terms.pending.clear();
        terms.pending.push((term, false));
        while let Some((child, ready)) = terms.pending.pop() {
            let child = self.root(terms, child);
            if child.concrete().is_some() {
                continue;
            }
            terms.spend()?;
            if let Entry::Object(index) = terms.entries[child.0 as usize] {
                if ready {
                    match terms.finish_object(types, index, |terms, child| self.root(terms, child))
                    {
                        Ok(ty) => self.retain(child, ty),
                        Err(Failure::Unresolved) => return Ok(None),
                        Err(failure) => return Err(failure),
                    }
                } else {
                    terms.pending.push((child, true));
                    terms.walk.clear();
                    terms.push_object_children(index);
                    terms
                        .pending
                        .extend(terms.walk.iter().map(|&child| (child, false)));
                }
                continue;
            }
            let Some(shape) = terms.shape(types, child) else {
                return Ok(None);
            };
            if ready {
                match terms
                    .finish_shape(types, child, shape, |terms, child| self.root(terms, child))
                {
                    Ok(ty) => self.retain(child, ty),
                    Err(Failure::Unresolved) => return Ok(None),
                    Err(failure) => return Err(failure),
                }
            } else {
                terms.pending.push((child, true));
                terms.walk.clear();
                terms.push_children(types, child, shape);
                terms
                    .pending
                    .extend(terms.walk.iter().map(|&child| (child, false)));
            }
        }
        Ok(self.root(terms, term).concrete())
    }

    fn root(&self, terms: &mut Terms, term: Term) -> Term {
        self.originals
            .get(&term)
            .copied()
            .map_or_else(|| terms.root(term), Into::into)
    }
}
