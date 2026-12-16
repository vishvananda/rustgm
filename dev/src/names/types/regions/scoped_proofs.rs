use super::{DispatchProof, HashMap, NonZeroU32, Range, Region, Site, TypedCrate};
use crate::names::types::FactResult;
use crate::source::output_index;

#[derive(Clone, Copy)]
pub(in crate::names::types) struct Position {
    pub(in crate::names::types) region: u32,
    pub(in crate::names::types) facts: u32,
    pub(in crate::names::types) requirements: u32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::names::types) struct EffectPosition {
    pub(in crate::names::types) facts: u32,
    pub(in crate::names::types) requirements: u32,
}

impl Position {
    pub(in crate::names::types) fn body(typed: &TypedCrate, region: u32) -> Self {
        Self {
            region,
            facts: typed.regions.len() as u32,
            requirements: typed.contracts.uses.len() as u32,
        }
    }

    pub(in crate::names::types) fn effects(self) -> EffectPosition {
        EffectPosition {
            facts: self.facts,
            requirements: self.requirements,
        }
    }
}

impl TypedCrate {
    pub(in crate::names::types) fn retain_dispatch_proof(
        &mut self,
        body: Site,
        source: Site,
        start: Position,
        next_region: u32,
    ) {
        let end = Position::body(self, next_region);
        self.contracts.dispatch_proofs.push(DispatchProof {
            body,
            source,
            owned: start.region..end.region,
            facts: start.facts..end.facts,
            requirements: start.requirements..end.requirements,
        });
    }
}

pub(in crate::names::types) struct Step {
    pub(in crate::names::types) source: Site,
    pub(in crate::names::types) end: Position,
    pub(in crate::names::types) scope: u32,
    pub(in crate::names::types) opened: Option<NonZeroU32>,
}

pub(in crate::names::types) struct SourceBlocks {
    pub(in crate::names::types) groups: Range<u32>,
    pub(in crate::names::types) steps: Range<u32>,
}

pub(in crate::names::types) struct Scope {
    pub(in crate::names::types) proof: u32,
    pub(in crate::names::types) universals: u32,
    layout: Option<NonZeroU32>,
}

#[cfg(test)]
const _: () = assert!(std::mem::size_of::<Scope>() == 12);

pub(in crate::names::types) enum Layout {
    Sourced(SourceBlocks),
    Signature(SourceBlocks),
    Implementation(ConditionLayout),
    Binder(Range<u32>),
    ExplicitBinder,
    CallerCaptureBinder,
    Comparisons(NonZeroU32),
}

pub(in crate::names::types) struct ConditionLayout {
    pub(in crate::names::types) groups: Range<u32>,
    pub(in crate::names::types) allocations: Range<u32>,
    pub(in crate::names::types) effects: Range<u32>,
}

#[derive(Clone, Copy)]
pub(in crate::names::types) struct ConditionGroup {
    pub(in crate::names::types) first: u32,
    pub(in crate::names::types) universals: u32,
    pub(in crate::names::types) parent: u32,
    pub(in crate::names::types) depth: u32,
    pub(in crate::names::types) first_effect: Option<NonZeroU32>,
}

#[derive(Default)]
pub(in crate::names::types) struct BinderGroups {
    pub(in crate::names::types) groups: Vec<ConditionGroup>,
    arities: HashMap<u32, u32>,
    lifetimes: Vec<Region>,
}

impl BinderGroups {
    pub(in crate::names::types) fn clear(&mut self) {
        self.groups.clear();
        self.arities.clear();
    }

    pub(in crate::names::types) fn scope(&mut self, first: u32, universals: u32) -> (u32, bool) {
        if self
            .groups
            .first()
            .is_some_and(|group| group.universals == universals)
        {
            return (1, false);
        }
        if let Some(&scope) = self.arities.get(&universals) {
            return (scope, false);
        }
        let scope = self.append(first, universals, 0);
        if scope != 1 {
            self.arities.insert(universals, scope);
        }
        (scope, true)
    }

    pub(in crate::names::types) fn append(
        &mut self,
        first: u32,
        universals: u32,
        parent: u32,
    ) -> u32 {
        let depth = if parent == 0 {
            1
        } else {
            self.groups[parent as usize - 1].depth + 1
        };
        self.groups.push(ConditionGroup {
            first,
            universals,
            parent,
            depth,
            first_effect: None,
        });
        self.groups.len() as u32
    }

    pub(in crate::names::types) fn lifetimes(&mut self, scope: u32) -> &[Region] {
        let group = self.groups[scope as usize - 1];
        self.lifetimes.clear();
        self.lifetimes.extend(
            (group.first..group.first + group.universals)
                .map(|slot| Region::Pending(NonZeroU32::new(slot).unwrap())),
        );
        &self.lifetimes
    }
}

#[derive(Clone, Copy)]
pub(in crate::names::types) struct Allocation {
    pub(in crate::names::types) scope: u32,
    pub(in crate::names::types) first: u32,
    pub(in crate::names::types) end: u32,
}

#[derive(Clone, Copy)]
pub(in crate::names::types) struct ConditionEffects {
    pub(in crate::names::types) start: EffectPosition,
    pub(in crate::names::types) end: EffectPosition,
    pub(in crate::names::types) next: Option<NonZeroU32>,
}

#[cfg(test)]
const _: () = assert!(std::mem::size_of::<ConditionEffects>() == 20);

#[derive(Default)]
pub(in crate::names::types) struct ScopedProofs {
    pub(in crate::names::types) scopes: Vec<Scope>,
    pub(in crate::names::types) steps: Vec<Step>,
    layouts: Vec<Layout>,
    contiguous_binder: Option<NonZeroU32>,
    explicit_binder: Option<NonZeroU32>,
    caller_capture_binder: Option<NonZeroU32>,
    pub(in crate::names::types) binder_slots: Vec<u32>,
    pub(in crate::names::types) condition_groups: Vec<ConditionGroup>,
    pub(in crate::names::types) allocations: Vec<Allocation>,
    pub(in crate::names::types) condition_effects: Vec<ConditionEffects>,
}

impl ScopedProofs {
    pub(in crate::names::types) fn add_groups(&mut self, groups: &BinderGroups) -> Range<u32> {
        let start = self.condition_groups.len() as u32;
        self.condition_groups.extend_from_slice(&groups.groups);
        start..self.condition_groups.len() as u32
    }
    pub(in crate::names::types) fn push(
        &mut self,
        proof: usize,
        universals: u32,
        source_blocks: Option<SourceBlocks>,
    ) {
        self.push_layout(proof, universals, source_blocks.map(Layout::Sourced));
    }

    pub(in crate::names::types) fn push_implementation(
        &mut self,
        proof: usize,
        layout: ConditionLayout,
    ) {
        self.push_layout(proof, 0, Some(Layout::Implementation(layout)));
    }

    pub(in crate::names::types) fn push_signature(&mut self, proof: usize, layout: SourceBlocks) {
        self.push_layout(proof, 0, Some(Layout::Signature(layout)));
    }

    pub(in crate::names::types) fn push_comparison(
        &mut self,
        proof: usize,
        binders: u32,
        start: NonZeroU32,
    ) {
        self.push_layout(proof, binders, Some(Layout::Comparisons(start)));
    }

    pub(in crate::names::types) fn push_binder(
        &mut self,
        proof: usize,
        binders: u32,
        slots: &[u32],
    ) {
        if slots.iter().copied().eq(0..slots.len() as u32) {
            // The proof's region interval supplies the contiguous slots.
            // Reuse the layout across proofs with different interval sizes.
            let layout = *self.contiguous_binder.get_or_insert_with(|| {
                self.layouts.push(Layout::Binder(0..0));
                NonZeroU32::new(self.layouts.len() as u32).unwrap()
            });
            self.scopes.push(Scope {
                proof: proof as u32,
                universals: binders,
                layout: Some(layout),
            });
            return;
        }
        let first = self.binder_slots.len() as u32;
        self.binder_slots.extend_from_slice(slots);
        self.push_layout(
            proof,
            binders,
            Some(Layout::Binder(first..self.binder_slots.len() as u32)),
        );
    }

    pub(in crate::names::types) fn push_explicit_binder(&mut self, proof: usize, binders: u32) {
        // Captures already carry their own equalities. One layout serves
        // every such proof, independent of its binder count and effects.
        let layout = *self.explicit_binder.get_or_insert_with(|| {
            self.layouts.push(Layout::ExplicitBinder);
            NonZeroU32::new(self.layouts.len() as u32).unwrap()
        });
        self.scopes.push(Scope {
            proof: proof as u32,
            universals: binders,
            layout: Some(layout),
        });
    }

    pub(in crate::names::types) fn push_caller_capture_binder(
        &mut self,
        proof: usize,
        binders: u32,
    ) -> FactResult<()> {
        // The dispatch proves the use of captures that also belong to the
        // enclosing caller. Both retained views refer to the same facts.
        let layout = if let Some(layout) = self.caller_capture_binder {
            layout
        } else {
            self.layouts.push(Layout::CallerCaptureBinder);
            let layout = NonZeroU32::new(output_index(self.layouts.len())?)
                .ok_or(crate::source::Missing("caller capture layout"))?;
            self.caller_capture_binder = Some(layout);
            layout
        };
        self.scopes.push(Scope {
            proof: output_index(proof)?,
            universals: binders,
            layout: Some(layout),
        });
        Ok(())
    }

    fn push_layout(&mut self, proof: usize, universals: u32, layout: Option<Layout>) {
        let layout = layout.map(|layout| {
            self.layouts.push(layout);
            NonZeroU32::new(self.layouts.len() as u32).unwrap()
        });
        self.scopes.push(Scope {
            proof: proof as u32,
            universals,
            layout,
        });
    }

    pub(in crate::names::types) fn layout(&self, scope: &Scope) -> Option<&Layout> {
        scope.layout.map(|id| &self.layouts[id.get() as usize - 1])
    }
}

impl DispatchProof {
    pub(in crate::names::types) fn start(&self) -> Position {
        Position {
            region: self.owned.start,
            facts: self.facts.start,
            requirements: self.requirements.start,
        }
    }

    pub(in crate::names::types) fn end(&self) -> Position {
        Position {
            region: self.owned.end,
            facts: self.facts.end,
            requirements: self.requirements.end,
        }
    }
}
