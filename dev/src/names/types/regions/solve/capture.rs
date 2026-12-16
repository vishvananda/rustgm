use super::{Adjacency, Edge, Equivalence, NONE, Node, WORK, postorder};
use crate::fasthash::HashMap;
use std::ops::Range;

pub(in crate::names::types::regions) struct Member {
    pub(in crate::names::types::regions) region: u32,
    pub(in crate::names::types::regions) choices: Range<usize>,
}

pub(in crate::names::types::regions) enum CaptureFailure {
    NoChoice(usize),
    Invariant(&'static str),
    Budget,
}

#[derive(Default)]
pub(in crate::names::types) struct CaptureSolver {
    equivalence: Equivalence,
    incoming: Adjacency,
    outgoing: Adjacency,
    edges: Vec<Edge>,
    fixed: Vec<u32>,
    selected: Vec<u32>,
    first: Vec<u32>,
    next: Vec<u32>,
    order: Vec<u32>,
    stack: Vec<(u32, u32)>,
    walk: Walk,
    known: Assumptions,
    choices: Vec<u32>,
    allowed: Vec<u32>,
    upper: Vec<u32>,
    lower: Vec<u32>,
}

impl CaptureSolver {
    pub(in crate::names::types::regions) fn choose(
        &mut self,
        nodes: &[Node],
        assumptions: &[Edge],
        requirements: &[Edge],
        members: &[Member],
        names: &[u32],
        result: &mut Vec<u32>,
    ) -> Result<(), CaptureFailure> {
        self.equivalence
            .prepare(nodes.len(), assumptions, requirements, true);
        let components = &self.equivalence.components;
        reset(&mut self.fixed, nodes.len());
        for (node, &kind) in nodes.iter().enumerate() {
            if !matches!(kind, Node::Variable(_)) {
                let anchor = &mut self.fixed[components[node] as usize];
                *anchor =
                    (*anchor).min(u32::try_from(node).map_err(|_| {
                        CaptureFailure::Invariant("capture graph exceeds node range")
                    })?);
            }
        }
        self.selected.clone_from(&self.fixed);

        reset(&mut self.first, nodes.len());
        self.next.clear();
        self.next.resize(members.len(), NONE);
        for (index, member) in members.iter().enumerate().rev() {
            let root = components[member.region as usize] as usize;
            self.next[index] = std::mem::replace(
                &mut self.first[root],
                u32::try_from(index)
                    .map_err(|_| CaptureFailure::Invariant("capture group exceeds member range"))?,
            );
        }

        self.edges.clear();
        self.edges.extend(requirements.iter().filter_map(|edge| {
            let longer = components[edge.longer as usize];
            let shorter = components[edge.shorter as usize];
            (longer != shorter && shorter != 1).then_some(Edge { longer, shorter })
        }));
        self.incoming.load(nodes.len(), &self.edges, true);
        self.outgoing.load(nodes.len(), &self.edges, false);
        // Resolve shorter members first so their choices bound dependent
        // members that must outlive them.
        self.walk.reset(nodes.len());
        self.order.clear();
        for member in members {
            postorder(
                components[member.region as usize],
                &self.outgoing,
                &|edge| self.edges[edge as usize],
                &mut self.walk.seen,
                &mut self.order,
                &mut self.stack,
            );
        }
        self.walk.seen.fill(NONE);

        self.known.reset(nodes.len(), assumptions);
        result.clear();
        result.resize(members.len(), 0);
        for position in 0..self.order.len() {
            let node = self.order[position] as usize;
            if self.first[node] == NONE {
                continue;
            }
            let choice = self.select(self.order[position], assumptions, members, names)?;
            self.selected[node] = choice;
            let components = &self.equivalence.components;
            for index in group(self.first[node], &self.next) {
                // When equivalent captures have different names, publish
                // the name permitted by this opaque declaration.
                result[index] = names[members[index].choices.clone()]
                    .iter()
                    .copied()
                    .find(|&region| components[region as usize] == components[choice as usize])
                    .ok_or(CaptureFailure::Invariant(
                        "selected capture is absent from its declaration",
                    ))?;
            }
        }
        Ok(())
    }

    fn select(
        &mut self,
        node: u32,
        assumptions: &[Edge],
        members: &[Member],
        names: &[u32],
    ) -> Result<u32, CaptureFailure> {
        let components = &self.equivalence.components;
        let first = self.first[node as usize] as usize;
        let fixed = self.fixed[node as usize];
        // A component can appear in several opaque results. Its solution
        // must be expressible by each declaration's own capture list.
        self.choices.clear();
        self.choices.extend(
            names[members[first].choices.clone()]
                .iter()
                .map(|&choice| components[choice as usize]),
        );
        self.choices.sort_unstable();
        self.choices.dedup();
        if fixed == NONE {
            self.walk.bounds(
                node,
                &self.edges,
                &self.incoming,
                &self.fixed,
                true,
                &mut self.upper,
            )?;
            self.walk.bounds(
                node,
                &self.edges,
                &self.outgoing,
                &self.selected,
                false,
                &mut self.lower,
            )?;
        } else {
            self.choices
                .retain(|&choice| choice == components[fixed as usize]);
        }
        self.allowed.clear();
        'choice: for &choice in &self.choices {
            for index in group(self.next[first], &self.next) {
                let mut contains = false;
                for &region in &names[members[index].choices.clone()] {
                    self.known.walk.charge()?;
                    if components[region as usize] == choice {
                        contains = true;
                        break;
                    }
                }
                if !contains {
                    continue 'choice;
                }
            }
            let region = self.fixed[choice as usize];
            if fixed == NONE {
                for &bound in &self.upper {
                    if !self.known.outlives(assumptions, bound, region)? {
                        continue 'choice;
                    }
                }
                for &bound in &self.lower {
                    if !self.known.outlives(assumptions, region, bound)? {
                        continue 'choice;
                    }
                }
            }
            self.allowed.push(region);
        }
        self.known
            .least_comparable(assumptions, &self.allowed)?
            .ok_or(CaptureFailure::NoChoice(first))
    }
}

fn reset(buffer: &mut Vec<u32>, nodes: usize) {
    buffer.clear();
    buffer.resize(nodes, NONE);
}

fn group(mut index: u32, next: &[u32]) -> impl Iterator<Item = usize> + '_ {
    std::iter::from_fn(move || {
        let member = index as usize;
        index = *next.get(member)?;
        Some(member)
    })
}

#[derive(Default)]
struct Walk {
    seen: Vec<u32>,
    stamp: u32,
    pending: Vec<u32>,
    work: usize,
}

impl Walk {
    fn reset(&mut self, nodes: usize) {
        reset(&mut self.seen, nodes);
        self.stamp = 0;
        self.work = WORK;
    }

    fn start(&mut self, root: u32) {
        self.stamp += 1;
        self.pending.clear();
        self.visit(root);
    }

    fn visit(&mut self, node: u32) {
        let seen = &mut self.seen[node as usize];
        if *seen != self.stamp {
            *seen = self.stamp;
            self.pending.push(node);
        }
    }

    fn charge(&mut self) -> Result<(), CaptureFailure> {
        self.work = self.work.checked_sub(1).ok_or(CaptureFailure::Budget)?;
        Ok(())
    }

    fn bounds(
        &mut self,
        root: u32,
        edges: &[Edge],
        adjacency: &Adjacency,
        known: &[u32],
        reverse: bool,
        bounds: &mut Vec<u32>,
    ) -> Result<(), CaptureFailure> {
        bounds.clear();
        self.start(root);
        while let Some(node) = self.pending.pop() {
            let bound = known[node as usize];
            if bound != NONE {
                bounds.push(bound);
                continue;
            }
            let mut index = adjacency.head[node as usize];
            while index != NONE {
                self.charge()?;
                let edge = edges[index as usize];
                self.visit(if reverse { edge.longer } else { edge.shorter });
                index = adjacency.links[index as usize];
            }
        }
        Ok(())
    }
}

#[derive(Default)]
struct Assumptions {
    incoming: Adjacency,
    walk: Walk,
    answers: HashMap<(u32, u32), bool>,
}

impl Assumptions {
    fn reset(&mut self, nodes: usize, edges: &[Edge]) {
        self.incoming.load(nodes, edges, true);
        self.walk.reset(nodes);
        self.answers.clear();
    }

    fn outlives(
        &mut self,
        edges: &[Edge],
        longer: u32,
        shorter: u32,
    ) -> Result<bool, CaptureFailure> {
        self.walk.charge()?;
        if longer == 0 || longer == shorter {
            return Ok(true);
        }
        if longer == 1 {
            return Ok(false);
        }
        if let Some(&proven) = self.answers.get(&(longer, shorter)) {
            return Ok(proven);
        }
        self.walk.start(shorter);
        let mut proven = false;
        while let Some(node) = self.walk.pending.pop() {
            if node == longer {
                proven = true;
                break;
            }
            let mut index = self.incoming.head[node as usize];
            while index != NONE {
                self.walk.charge()?;
                self.walk.visit(edges[index as usize].longer);
                index = self.incoming.links[index as usize];
            }
        }
        if self.answers.len() < self.walk.seen.len() {
            self.answers.insert((longer, shorter), proven);
        }
        Ok(proven)
    }

    fn least_comparable(
        &mut self,
        edges: &[Edge],
        choices: &[u32],
    ) -> Result<Option<u32>, CaptureFailure> {
        let mut least = None;
        'candidate: for &candidate in choices {
            if let Some(other) = least
                && self.outlives(edges, candidate, other)?
                && (!self.outlives(edges, other, candidate)? || other <= candidate)
            {
                continue;
            }
            for &other in choices {
                if !self.outlives(edges, candidate, other)?
                    && !self.outlives(edges, other, candidate)?
                {
                    continue 'candidate;
                }
            }
            least = Some(candidate);
        }
        Ok(least)
    }
}
