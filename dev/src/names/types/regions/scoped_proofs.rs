use super::{DispatchProof, HashMap, NonZeroU32, Range, Region, Site, TypedCrate};
use crate::names::types::FactResult;
use crate::source::{Missing, output_index};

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
    pub(in crate::names::types) fn body(typed: &TypedCrate, region: u32) -> FactResult<Self> {
        Ok(Self {
            region,
            facts: output_index(typed.regions.len())?,
            requirements: output_index(typed.contracts.uses.len())?,
        })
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
    ) -> FactResult<()> {
        let end = Position::body(self, next_region)?;
        self.contracts.dispatch_proofs.push(DispatchProof {
            body,
            source,
            owned: start.region..end.region,
            facts: start.facts..end.facts,
            requirements: start.requirements..end.requirements,
        });
        Ok(())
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
    pub(in crate::names::types) first: NonZeroU32,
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

    pub(in crate::names::types) fn scope(
        &mut self,
        first: u32,
        universals: u32,
    ) -> FactResult<(u32, bool)> {
        if self
            .groups
            .first()
            .is_some_and(|group| group.universals == universals)
        {
            return Ok((1, false));
        }
        if let Some(&scope) = self.arities.get(&universals) {
            return Ok((scope, false));
        }
        let scope = self.append(first, universals, 0)?;
        if scope != 1 {
            self.arities.insert(universals, scope);
        }
        Ok((scope, true))
    }

    pub(in crate::names::types) fn append(
        &mut self,
        first: u32,
        universals: u32,
        parent: u32,
    ) -> FactResult<u32> {
        let depth = if parent == 0 {
            1
        } else {
            self.groups[parent as usize - 1]
                .depth
                .checked_add(1)
                .ok_or(Missing("binder nesting depth"))?
        };
        let first = NonZeroU32::new(first).ok_or(Missing("first binder region"))?;
        first
            .checked_add(universals)
            .ok_or(Missing("binder region range"))?;
        self.groups.push(ConditionGroup {
            first,
            universals,
            parent,
            depth,
            first_effect: None,
        });
        output_index(self.groups.len())
    }

    pub(in crate::names::types) fn lifetimes(&mut self, scope: u32) -> &[Region] {
        let group = self.groups[scope as usize - 1];
        self.lifetimes.clear();
        if group.universals != 0 {
            let first = group.first;
            let end = crate::arena_index::advance(first, group.universals);
            self.lifetimes.extend(Region::pending_between(first, end));
        }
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
    pub(in crate::names::types) fn add_groups(
        &mut self,
        groups: &BinderGroups,
    ) -> FactResult<Range<u32>> {
        let start = output_index(self.condition_groups.len())?;
        self.condition_groups.extend_from_slice(&groups.groups);
        Ok(start..output_index(self.condition_groups.len())?)
    }
    pub(in crate::names::types) fn push(
        &mut self,
        proof: usize,
        universals: u32,
        source_blocks: Option<SourceBlocks>,
    ) -> FactResult<()> {
        self.push_layout(proof, universals, source_blocks.map(Layout::Sourced))
    }

    pub(in crate::names::types) fn push_implementation(
        &mut self,
        proof: usize,
        layout: ConditionLayout,
    ) -> FactResult<()> {
        self.push_layout(proof, 0, Some(Layout::Implementation(layout)))
    }

    pub(in crate::names::types) fn push_signature(
        &mut self,
        proof: usize,
        layout: SourceBlocks,
    ) -> FactResult<()> {
        self.push_layout(proof, 0, Some(Layout::Signature(layout)))
    }

    pub(in crate::names::types) fn push_comparison(
        &mut self,
        proof: usize,
        binders: u32,
        start: NonZeroU32,
    ) -> FactResult<()> {
        self.push_layout(proof, binders, Some(Layout::Comparisons(start)))
    }

    pub(in crate::names::types) fn push_binder(
        &mut self,
        proof: usize,
        binders: u32,
        slots: &[u32],
    ) -> FactResult<()> {
        if slots.iter().copied().eq(0..output_index(slots.len())?) {
            // The proof's region interval supplies the contiguous slots.
            return self.push_layout(proof, binders, Some(Layout::Binder(0..0)));
        }
        let first = output_index(self.binder_slots.len())?;
        self.binder_slots.extend_from_slice(slots);
        let slots = first..output_index(self.binder_slots.len())?;
        self.push_layout(proof, binders, Some(Layout::Binder(slots)))
    }

    pub(in crate::names::types) fn push_explicit_binder(
        &mut self,
        proof: usize,
        binders: u32,
    ) -> FactResult<()> {
        self.push_layout(proof, binders, Some(Layout::ExplicitBinder))
    }

    pub(in crate::names::types) fn push_caller_capture_binder(
        &mut self,
        proof: usize,
        binders: u32,
    ) -> FactResult<()> {
        self.push_layout(proof, binders, Some(Layout::CallerCaptureBinder))
    }

    // Binder layouts without a slot payload are independent of proof
    // identity and arity. Store just one of each kind in the layout table.
    fn intern_layout(&mut self, layout: Layout) -> FactResult<NonZeroU32> {
        let cached = match &layout {
            Layout::Binder(slots) if slots.is_empty() => Some(&mut self.contiguous_binder),
            Layout::ExplicitBinder => Some(&mut self.explicit_binder),
            Layout::CallerCaptureBinder => Some(&mut self.caller_capture_binder),
            _ => None,
        };
        if let Some(&Some(id)) = cached.as_deref() {
            return Ok(id);
        }
        let id = NonZeroU32::MIN
            .checked_add(output_index(self.layouts.len())?)
            .ok_or(Missing("proof layout index"))?;
        self.layouts.push(layout);
        if let Some(slot) = cached {
            *slot = Some(id);
        }
        Ok(id)
    }

    fn push_layout(
        &mut self,
        proof: usize,
        universals: u32,
        layout: Option<Layout>,
    ) -> FactResult<()> {
        let proof = output_index(proof)?;
        let layout = layout.map(|value| self.intern_layout(value)).transpose()?;
        self.scopes.push(Scope {
            proof,
            universals,
            layout,
        });
        Ok(())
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
