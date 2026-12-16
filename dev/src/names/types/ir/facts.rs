use std::num::NonZeroU32;

use super::super::{Adjustment, NodeLink, Operation, TypedCrate};
use super::{DefId, NodeId, TypeId};

#[derive(Default)]
pub(super) struct Facts {
    slots: Vec<Option<NonZeroU32>>,
    loaded: Option<u32>,
    nodes: Vec<(NodeId, NodeFacts)>,
    adjustment_next: Vec<Option<NonZeroU32>>,
    adjustment_base: usize,
}

#[derive(Clone, Copy)]
enum NodeFact {
    Definition(DefId),
    Control(NodeId),
    Scalar(u32),
    Operation(u32),
}

#[derive(Clone, Copy, Default)]
struct NodeFacts {
    // These facts describe disjoint syntax kinds. Adjustments can apply to
    // any of them, including a node with no other side fact.
    fact: Option<NodeFact>,
    adjustment: Option<NonZeroU32>,
}

impl Facts {
    fn slot(&mut self, node: NodeId) -> &mut NodeFacts {
        if node.index() >= self.slots.len() {
            self.slots.resize(node.index() + 1, None);
        }
        let index = self.slots[node.index()].get_or_insert_with(|| {
            let slot = crate::arena_index::slot(self.nodes.len());
            self.nodes.push((node, NodeFacts::default()));
            slot
        });
        &mut self.nodes[(index.get() - 1) as usize].1
    }

    fn get(&self, node: NodeId) -> NodeFacts {
        self.slots
            .get(node.index())
            .copied()
            .flatten()
            .map_or_else(NodeFacts::default, |id| {
                self.nodes[(id.get() - 1) as usize].1
            })
    }

    pub(super) fn load_reused(&mut self, typed: &TypedCrate, body: u32) {
        if self.loaded != Some(body) {
            self.load(typed, body);
        }
    }

    pub(super) fn load(&mut self, typed: &TypedCrate, body: u32) {
        self.loaded = Some(body);
        for (node, _) in self.nodes.drain(..) {
            self.slots[node.index()] = None;
        }
        let start = typed.body_facts[body as usize];
        let end = typed.body_facts[body as usize + 1];
        for &(site, link) in &typed.links[start.links as usize..end.links as usize] {
            let fact = match link {
                NodeLink::Binding(def) | NodeLink::Data(def) => NodeFact::Definition(def),
                NodeLink::Control(target) => NodeFact::Control(target),
                NodeLink::Callable(_)
                | NodeLink::ClosurePointer(_)
                | NodeLink::BoundCallable(_)
                | NodeLink::Closure(_)
                | NodeLink::Direct(_)
                | NodeLink::ObjectConversion(_)
                | NodeLink::InlineConstant(_)
                | NodeLink::ImportedConstant(..) => continue,
            };
            self.slot(site.node).fact = Some(fact);
        }
        for index in start.scalars..end.scalars {
            self.slot(typed.scalars[index as usize].site.node).fact = Some(NodeFact::Scalar(index));
        }
        for index in start.operations..end.operations {
            self.slot(typed.operations[index as usize].0.node).fact =
                Some(NodeFact::Operation(index));
        }
        self.adjustment_base = start.adjustments as usize;
        self.adjustment_next.clear();
        self.adjustment_next
            .resize((end.adjustments - start.adjustments) as usize, None);
        for index in (start.adjustments..end.adjustments).rev() {
            let slot = self.slot(typed.adjustments[index as usize].0.node);
            let next = slot
                .adjustment
                .replace(crate::arena_index::slot(index as usize));
            self.adjustment_next[(index - start.adjustments) as usize] = next;
        }
    }

    pub(super) fn adjustments(&self, node: NodeId) -> Option<NonZeroU32> {
        self.get(node).adjustment
    }

    pub(super) fn next_adjustment(
        &self,
        typed: &TypedCrate,
        next: &mut Option<NonZeroU32>,
    ) -> Option<(Adjustment<TypeId>, TypeId)> {
        let index = (next.take()?.get() - 1) as usize;
        *next = self.adjustment_next[index - self.adjustment_base];
        let (_, adjustment, ty) = typed.adjustments[index];
        Some((adjustment, ty))
    }

    pub(super) fn definition(&self, node: NodeId) -> Option<DefId> {
        match self.get(node).fact {
            Some(NodeFact::Definition(def)) => Some(def),
            _ => None,
        }
    }

    pub(super) fn target(&self, node: NodeId) -> NodeId {
        let Some(NodeFact::Control(target)) = self.get(node).fact else {
            unreachable!()
        };
        target
    }

    pub(super) fn scalar(&self, node: NodeId) -> Option<u32> {
        match self.get(node).fact {
            Some(NodeFact::Scalar(index)) => Some(index),
            _ => None,
        }
    }

    pub(super) fn operation(&self, typed: &TypedCrate, node: NodeId) -> Operation<TypeId> {
        let Some(NodeFact::Operation(index)) = self.get(node).fact else {
            unreachable!("expected a checked operator at {node:?}");
        };
        typed.operations[index as usize].1
    }

    pub(super) fn predicate_edges(&self, typed: &TypedCrate, node: NodeId) -> bool {
        matches!(self.operation_at(typed, node), Some(Operation::Predicate))
    }

    pub(super) fn operation_at(
        &self,
        typed: &TypedCrate,
        node: NodeId,
    ) -> Option<Operation<TypeId>> {
        match self.get(node).fact {
            Some(NodeFact::Operation(index)) => Some(typed.operations[index as usize].1),
            _ => None,
        }
    }
}
