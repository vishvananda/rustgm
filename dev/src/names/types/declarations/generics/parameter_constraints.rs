use crate::fasthash::{HashMap, HashSet};
use crate::names::types::{DefId, Region, TypeId, TypedCrate, regions::types::Walk};
use std::hash::Hash;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(in crate::names::types) enum ConstraintParameter {
    Generic(DefId),
    Lifetime(u32),
}

impl ConstraintParameter {
    /// Only the enclosing declaration's lifetimes participate in its
    /// parameter equations. A binder on a predicate introduces its own.
    pub(in crate::names::types) fn lifetimes(
        typed: &TypedCrate,
        walk: &mut Walk,
        ty: TypeId,
        depth: u32,
    ) -> Vec<Self> {
        if !typed.types.has_regions(ty) {
            return Vec::new();
        }
        walk.summary(typed, ty)
            .free
            .iter()
            .filter_map(|&region| match region {
                Region::Bound {
                    depth: binder,
                    index,
                } if depth == binder => Some(Self::Lifetime(index)),
                _ => None,
            })
            .collect()
    }
}

pub(in crate::names::types) struct ParameterConstraints<P> {
    waiting: HashMap<P, Vec<usize>>,
    ready: Vec<usize>,
    equations: Vec<Equation<P>>,
}

struct Equation<P> {
    predicate: u32,
    inputs: usize,
    outputs: Vec<P>,
}

impl<P> Default for ParameterConstraints<P> {
    fn default() -> Self {
        Self {
            waiting: HashMap::default(),
            ready: Vec::new(),
            equations: Vec::new(),
        }
    }
}

impl<P: Copy + Eq + Hash> ParameterConstraints<P> {
    pub(in crate::names::types) fn add(
        &mut self,
        predicate: u32,
        inputs: impl IntoIterator<Item = P>,
        outputs: Vec<P>,
        missing: &HashSet<P>,
    ) {
        let mut count = 0;
        let equation = self.equations.len();
        for parameter in inputs
            .into_iter()
            .filter(|parameter| missing.contains(parameter))
        {
            self.waiting.entry(parameter).or_default().push(equation);
            count += 1;
        }
        if count == 0 {
            self.ready.push(equation);
        }
        self.equations.push(Equation {
            predicate,
            inputs: count,
            outputs,
        });
    }

    pub(in crate::names::types) fn resolve(
        mut self,
        missing: &mut HashSet<P>,
        mut apply: impl FnMut(u32),
    ) {
        // Visit each output once and release only its dependent equations.
        let mut next = 0;
        while let Some(&index) = self.ready.get(next) {
            next += 1;
            let predicate = self.equations[index].predicate;
            let mut changed = false;
            for parameter in std::mem::take(&mut self.equations[index].outputs) {
                if missing.remove(&parameter) {
                    changed = true;
                    for dependent in self.waiting.remove(&parameter).into_iter().flatten() {
                        let equation = &mut self.equations[dependent];
                        equation.inputs -= 1;
                        if equation.inputs == 0 {
                            self.ready.push(dependent);
                        }
                    }
                }
            }
            if changed {
                apply(predicate);
            }
        }
    }
}
