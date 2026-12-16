use crate::names::metadata::wire_index;
use crate::names::metadata::{Reader, WireResult, Writer};

use super::{Edge, LIMIT, Node, NonZeroU32, Proof, Site};

impl Proof {
    pub(in crate::names::types) fn write_metadata(&self, out: &mut Writer) -> WireResult<()> {
        out.compact_word(self.universals);
        out.compact_word(self.variables);
        out.compact_word(self.declaration_offset);
        out.compact_count(self.nodes.len() - 2)?;
        for node in &self.nodes[2..] {
            // Most body regions are depth-zero variables.
            let tag = match *node {
                Node::Variable(depth) => depth * 2,
                Node::Universal(depth) => depth * 2 + 1,
                Node::Static | Node::Local => unreachable!(),
            };
            out.compact_word(tag);
        }
        for edges in [&self.assumptions, &self.requirements] {
            out.compact_count(edges.len())?;
            for edge in edges {
                out.compact_word(edge.longer);
                out.compact_word(edge.shorter);
            }
        }
        out.compact_count(self.closure_inputs.len())?;
        for &(id, node) in &self.closure_inputs {
            out.compact_word(id.get());
            out.compact_word(node);
        }
        out.compact_count(self.declaration_witnesses.len())?;
        for &node in &self.declaration_witnesses {
            out.compact_word(node);
        }
        Ok(())
    }

    pub(in crate::names::types) fn read_metadata(
        &mut self,
        input: &mut Reader<'_>,
        site: Site,
    ) -> WireResult<()> {
        self.start(0, 1, &[]);
        self.universals = input.compact_word()?;
        self.variables = input.compact_word()?;
        self.declaration_offset = input.compact_word()?;
        let count = input.compact_count(1)?;
        if count > LIMIT - 2
            || self.universals as usize + self.variables as usize > count
            || self.declaration_offset > u32::MAX - self.variables - 1
        {
            return Err("invalid metadata region proof frame");
        }
        for index in 0..count {
            let tag = input.compact_word()?;
            let depth = tag / 2;
            if index < self.universals as usize && tag != 1 || depth > wire_index(count)? {
                return Err("invalid metadata region proof node");
            }
            self.nodes.push(if tag % 2 == 0 {
                Node::Variable(depth)
            } else {
                Node::Universal(depth)
            });
        }
        let bound = wire_index(self.nodes.len())?;
        let mut edge_budget = LIMIT;
        for edges in [&mut self.assumptions, &mut self.requirements] {
            let count = input.compact_count(2)?;
            edge_budget = edge_budget
                .checked_sub(count)
                .ok_or("metadata region proof edge budget exhausted")?;
            for _ in 0..count {
                let longer = read_node(input, bound)?;
                let shorter = read_node(input, bound)?;
                edges.push(Edge { longer, shorter });
            }
        }
        self.causes.resize(self.requirements.len(), site);
        let count = input.compact_count(2)?;
        if count > LIMIT {
            return Err("metadata closure region budget exhausted");
        }
        for _ in 0..count {
            let id = NonZeroU32::new(input.compact_word()?)
                .ok_or("invalid metadata closure region identity")?;
            let node = read_node(input, bound)?;
            if self
                .closure_inputs
                .last()
                .is_some_and(|&(previous, _)| previous > id)
            {
                return Err("unordered metadata closure regions");
            }
            self.closure_inputs.push((id, node));
        }
        let count = input.compact_count(1)?;
        if count > LIMIT {
            return Err("metadata declaration region budget exhausted");
        }
        for _ in 0..count {
            self.declaration_witnesses.push(read_node(input, bound)?);
        }
        Ok(())
    }
}

fn read_node(input: &mut Reader<'_>, bound: u32) -> WireResult<u32> {
    let node = input.compact_word()?;
    if node >= bound {
        return Err("metadata region proof index out of bounds");
    }
    Ok(node)
}
