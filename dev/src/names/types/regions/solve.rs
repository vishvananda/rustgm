mod capture;
pub(super) use capture::{CaptureFailure, CaptureSolver, Member};

use super::{Edge, Node};

const WORK: usize = 16_000_000;
const NONE: u32 = u32::MAX;

pub(super) enum Failure {
    Edge(usize),
    Budget,
}

#[derive(Default)]
struct Adjacency {
    head: Vec<u32>,
    links: Vec<u32>,
}

impl Adjacency {
    fn load(&mut self, nodes: usize, edges: &[Edge], reverse: bool) {
        self.load_indexed(
            nodes,
            edges.len(),
            edges.iter().copied().enumerate().rev(),
            reverse,
        );
    }

    fn load_indexed(
        &mut self,
        nodes: usize,
        edge_count: usize,
        edges: impl Iterator<Item = (usize, Edge)>,
        reverse: bool,
    ) {
        self.head.clear();
        self.head.resize(nodes, NONE);
        self.links.resize(edge_count, NONE);
        for (index, edge) in edges {
            let key = if reverse { edge.shorter } else { edge.longer } as usize;
            self.links[index] =
                std::mem::replace(&mut self.head[key], crate::arena_index::offset(index));
        }
    }
}

pub(super) struct Predecessors {
    incoming: Adjacency,
    seen: Vec<u32>,
    pending: Vec<u32>,
    generation: u32,
    budget: usize,
}

impl Default for Predecessors {
    fn default() -> Self {
        Self {
            incoming: Adjacency::default(),
            seen: Vec::new(),
            pending: Vec::new(),
            generation: 0,
            budget: WORK,
        }
    }
}

impl Predecessors {
    pub(super) fn load(&mut self, nodes: usize, edges: &[Edge]) {
        self.incoming.load_indexed(
            nodes,
            edges.len(),
            edges
                .iter()
                .copied()
                .enumerate()
                .rev()
                .filter(|(_, edge)| edge.longer != 1 && edge.shorter != 1),
            true,
        );
        self.seen.resize(nodes, 0);
    }

    pub(super) fn has_incoming(&self, node: u32) -> bool {
        self.incoming
            .head
            .get(node as usize)
            .is_some_and(|&head| head != NONE)
    }

    pub(super) fn visit(
        &mut self,
        root: u32,
        edges: &[Edge],
        mut visit: impl FnMut(u32),
    ) -> Result<(), Failure> {
        self.visit_while(root, edges, |node| {
            visit(node);
            true
        })
    }

    pub(super) fn visit_while(
        &mut self,
        root: u32,
        edges: &[Edge],
        mut expand: impl FnMut(u32) -> bool,
    ) -> Result<(), Failure> {
        self.generation += 1;
        let generation = self.generation;
        self.seen[root as usize] = generation;
        self.pending.push(root);
        while let Some(node) = self.pending.pop() {
            self.budget = self.budget.checked_sub(1).ok_or(Failure::Budget)?;
            if !expand(node) {
                continue;
            }
            let mut cursor = self.incoming.head[node as usize];
            while cursor != NONE {
                self.budget = self.budget.checked_sub(1).ok_or(Failure::Budget)?;
                let previous = edges[cursor as usize].longer;
                let seen = &mut self.seen[previous as usize];
                if *seen != generation {
                    *seen = generation;
                    self.pending.push(previous);
                }
                cursor = self.incoming.links[cursor as usize];
            }
        }
        Ok(())
    }
}

pub(super) fn equivalent_regions(
    nodes: usize,
    assumptions: &[Edge],
    requirements: &[Edge],
) -> Vec<u32> {
    let mut work = Equivalence::default();
    work.prepare(nodes, assumptions, requirements, true);
    work.components
}

#[derive(Default)]
pub(in crate::names::types) struct Equivalence {
    adjacency: Adjacency,
    components: Vec<u32>,
    order: Vec<u32>,
    stack: Vec<(u32, u32)>,
    pending: Vec<u32>,
}

impl Equivalence {
    pub(super) fn prepare(
        &mut self,
        nodes: usize,
        assumptions: &[Edge],
        requirements: &[Edge],
        implicit_static: bool,
    ) {
        let Self {
            adjacency,
            components,
            order,
            stack,
            pending,
        } = self;
        let load = |adjacency: &mut Adjacency, reverse| {
            let indexed = requirements
                .iter()
                .copied()
                .enumerate()
                .rev()
                .map(|(index, edge)| (assumptions.len() + index, edge))
                .chain(assumptions.iter().copied().enumerate().rev())
                .filter(|&(_, edge)| {
                    edge.longer != 1 && edge.shorter != 1 && edge.longer != edge.shorter
                });
            adjacency.load_indexed(
                nodes,
                assumptions.len() + requirements.len(),
                indexed,
                reverse,
            );
        };
        let edge = |id: u32| {
            let index = id as usize;
            if index < assumptions.len() {
                assumptions[index]
            } else {
                requirements[index - assumptions.len()]
            }
        };
        load(adjacency, false);
        components.clear();
        components.resize(nodes, NONE);
        order.clear();
        order.reserve(nodes);
        for node in 0..crate::arena_index::offset(nodes) {
            postorder(node, adjacency, &edge, components, order, stack);
        }

        load(adjacency, true);
        components.fill(NONE);
        // 'static outlives every region. All regions that reach it are
        // equivalent to it, even without edges from 'static in the proof.
        for root in implicit_static
            .then_some(0)
            .into_iter()
            .chain(order.iter().copied().rev())
        {
            if components[root as usize] != NONE {
                continue;
            }
            components[root as usize] = root;
            pending.push(root);
            while let Some(node) = pending.pop() {
                let mut index = adjacency.head[node as usize];
                while index != NONE {
                    let previous = edge(index).longer;
                    if components[previous as usize] == NONE {
                        components[previous as usize] = root;
                        pending.push(previous);
                    }
                    index = adjacency.links[index as usize];
                }
            }
        }
    }

    pub(in crate::names::types) fn representatives(&self) -> &[u32] {
        &self.components
    }
}

fn postorder(
    root: u32,
    adjacency: &Adjacency,
    edge_at: &impl Fn(u32) -> Edge,
    visited: &mut [u32],
    order: &mut Vec<u32>,
    stack: &mut Vec<(u32, u32)>,
) {
    if visited[root as usize] != NONE {
        return;
    }
    visited[root as usize] = 0;
    stack.push((root, adjacency.head[root as usize]));
    while let Some((node, edge)) = stack.last_mut() {
        if *edge == NONE {
            order.push(*node);
            stack.pop();
            continue;
        }
        let next = edge_at(*edge).shorter;
        *edge = adjacency.links[*edge as usize];
        if visited[next as usize] == NONE {
            visited[next as usize] = 0;
            stack.push((next, adjacency.head[next as usize]));
        }
    }
}

#[derive(Default)]
pub(super) struct Solver {
    required: Adjacency,
    assumed: Adjacency,
    seen: Vec<u32>,
    known: Vec<u32>,
    paths: Vec<u32>,
    queue: Vec<u32>,
    next_assumption: usize,
}

impl Solver {
    pub(super) fn implied_edges(
        &mut self,
        nodes: usize,
        assumptions: &[Edge],
        queries: &[Edge],
        implied: &mut Vec<bool>,
    ) -> Result<(), Failure> {
        implied.clear();
        implied.resize(queries.len(), false);
        if queries.is_empty() {
            return Ok(());
        }
        self.assumed.load(nodes, assumptions, true);
        self.required.load(nodes, queries, true);
        self.known.clear();
        self.known.resize(nodes, NONE);
        let mut work = WORK;
        let node_count = u32::try_from(nodes).map_err(|_| Failure::Budget)?;
        for end in 0..node_count {
            let mut query = self.required.head[end as usize];
            if query == NONE {
                continue;
            }
            self.queue.clear();
            while query != NONE {
                let longer = queries[query as usize].longer;
                implied[query as usize] = longer == end
                    || self.assumption_reaches(end, longer, assumptions, &mut work)?;
                query = self.required.links[query as usize];
            }
        }
        Ok(())
    }

    pub(super) fn check(
        &mut self,
        nodes: &[Node],
        assumptions: &[Edge],
        requirements: &[Edge],
    ) -> Result<(), Failure> {
        self.check_ordered(nodes, assumptions, requirements, u32::min, None)
    }

    pub(super) fn check_ordered(
        &mut self,
        nodes: &[Node],
        assumptions: &[Edge],
        requirements: &[Edge],
        prefer: impl Fn(u32, u32) -> u32,
        mut rejected: Option<&mut Vec<Edge>>,
    ) -> Result<(), Failure> {
        if requirements.is_empty() {
            return Ok(());
        }
        self.required.load(nodes.len(), requirements, true);
        self.assumed.load(nodes.len(), assumptions, true);
        self.seen.clear();
        self.known.clear();
        self.seen.resize(nodes.len(), NONE);
        self.known.resize(nodes.len(), NONE);
        let mut work = WORK;
        let mut failure = None;
        // An older inference variable cannot name a younger placeholder.
        // If it must outlive one, require it to outlive 'static and check
        // every upper bound on it. Visit the static endpoint last so all
        // such demands can share one traversal.
        let mut require_static = Vec::new();
        for (index, &node) in nodes.iter().enumerate().rev() {
            let universe = match node {
                Node::Variable(_) | Node::Local => continue,
                Node::Static => 0,
                Node::Universal(u) => u,
            };
            let end = u32::try_from(index).map_err(|_| Failure::Budget)?;
            if self.required.head[index] == NONE && (end != 0 || require_static.is_empty()) {
                continue;
            }
            self.paths.clear();
            self.paths.push(end);
            self.seen[index] = end;
            if end == 0 {
                for (i, &forced) in require_static.iter().enumerate() {
                    if forced {
                        self.seen[i] = end;
                        self.paths
                            .push(u32::try_from(i).map_err(|_| Failure::Budget)?);
                    }
                }
            }
            self.queue.clear();
            let mut next = 0;
            while let Some(&node) = self.paths.get(next) {
                next += 1;
                let mut index = self.required.head[node as usize];
                while index != NONE {
                    work = work.checked_sub(1).ok_or(Failure::Budget)?;
                    let longer = requirements[index as usize].longer;
                    match nodes[longer as usize] {
                        Node::Variable(u) if u >= universe => {
                            if self.seen[longer as usize] != end {
                                self.seen[longer as usize] = end;
                                self.paths.push(longer);
                            }
                        }
                        // A quantified input's own well-formedness may
                        // already guarantee the borrow of a caller variable.
                        _ if longer == end
                            || self.assumption_reaches(end, longer, assumptions, &mut work)? => {}
                        Node::Variable(_) => {
                            if require_static.is_empty() {
                                require_static.resize(nodes.len(), false);
                            }
                            require_static[longer as usize] = true;
                        }
                        _ => {
                            // A path through inference variables still demands the
                            // rigid endpoint. Its last edge alone loses that target.
                            if let Some(edges) = rejected.as_mut() {
                                if edges.len() >= super::LIMIT {
                                    return Err(Failure::Budget);
                                }
                                edges.push(Edge {
                                    longer,
                                    shorter: end,
                                });
                            }
                            failure = Some(failure.map_or(index, |old| prefer(old, index)));
                        }
                    }
                    index = self.required.links[index as usize];
                }
            }
        }
        if let Some(index) = failure {
            return Err(Failure::Edge(index as usize));
        }
        self.check_placeholder_leaks(nodes, requirements, &mut work)
    }

    fn check_placeholder_leaks(
        &mut self,
        nodes: &[Node],
        requirements: &[Edge],
        work: &mut usize,
    ) -> Result<(), Failure> {
        if !nodes
            .iter()
            .any(|node| matches!(node, Node::Universal(1..)))
        {
            return Ok(());
        }
        self.required.load(nodes.len(), requirements, false);
        self.seen.fill(NONE);
        for (first, &node) in nodes.iter().enumerate() {
            let Node::Universal(universe @ 1..) = node else {
                continue;
            };
            let first = u32::try_from(first).map_err(|_| Failure::Budget)?;
            self.paths.clear();
            self.paths.push(first);
            self.seen[first as usize] = first;
            let mut next = 0;
            while let Some(&node) = self.paths.get(next) {
                next += 1;
                let mut index = self.required.head[node as usize];
                while index != NONE {
                    *work = work.checked_sub(1).ok_or(Failure::Budget)?;
                    let shorter = requirements[index as usize].shorter;
                    if let Node::Variable(age) = nodes[shorter as usize] {
                        if age < universe {
                            return Err(Failure::Edge(index as usize));
                        }
                        if self.seen[shorter as usize] != first {
                            self.seen[shorter as usize] = first;
                            self.paths.push(shorter);
                        }
                    }
                    index = self.required.links[index as usize];
                }
            }
        }
        Ok(())
    }

    fn assumption_reaches(
        &mut self,
        end: u32,
        target: u32,
        assumptions: &[Edge],
        work: &mut usize,
    ) -> Result<bool, Failure> {
        if self.queue.is_empty() {
            self.queue.push(end);
            self.known[end as usize] = end;
            if end != 0 {
                self.queue.push(0);
                self.known[0] = end;
            }
            self.next_assumption = 0;
        }
        // Resume the frontier only if this requirement needs more ancestors.
        while self.known[target as usize] != end {
            let Some(&shorter) = self.queue.get(self.next_assumption) else {
                return Ok(false);
            };
            self.next_assumption += 1;
            let mut index = self.assumed.head[shorter as usize];
            while index != NONE {
                *work = work.checked_sub(1).ok_or(Failure::Budget)?;
                let longer = assumptions[index as usize].longer;
                if self.known[longer as usize] != end {
                    self.known[longer as usize] = end;
                    self.queue.push(longer);
                }
                index = self.assumed.links[index as usize];
            }
        }
        Ok(true)
    }
}
