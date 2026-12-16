use std::fmt;
use std::io::{self, Write};
use std::ops::Range;

use super::super::super::{BlockId, Site};
use super::{
    AggregateOp, Aggregates, Bits, Body, HashSet, LocalId, Model, NonZeroU32, Paths, Place,
    Projection, ProjectionKind, ReadKind, Root, Rvalue, Selection, TypeId, Types, ValueId,
    array_length,
};

#[derive(Default)]
pub(crate) struct Ownership {
    bodies: Vec<BodyFacts>,
    paths: Vec<PathFact>,
    array_members: Vec<[u64; 2]>,
    selected: Vec<(ValueId, bool)>,
    reachable: Vec<bool>,
    copies: usize,
}

struct BodyFacts {
    source: Site,
    paths: Range<usize>,
    selected: Range<usize>,
    blocks: Range<usize>,
}

#[derive(Clone, Copy)]
enum ProjectionFact {
    TupleField(u32),
    NominalField(u32),
    Index(u64),
    Subarray(u64, u64),
}

struct PathFact {
    ty: TypeId,
    root: Root,
    parent: Option<NonZeroU32>,
    member: PathMember,
    bits: Bits,
}

#[derive(Clone, Copy)]
enum PathMember {
    Root,
    TupleField(u32),
    NominalField(u32),
    Index(u32),
    Subarray(u32),
}

impl fmt::Display for Root {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Local(id) => id.fmt(out),
            Self::Temporary(id) => id.fmt(out),
        }
    }
}

#[derive(Default)]
pub(in crate::names::types::ir::flow) struct Inspection {
    pub(in crate::names::types::ir::flow) ownership: Ownership,
    records: Records,
}

#[derive(Default)]
struct Records {
    nodes: Vec<Option<NonZeroU32>>,
    selections: Vec<Selection>,
    subarrays: HashSet<(u32, u64, u64)>,
    temporaries: Vec<ValueId>,
}

impl Inspection {
    pub(in crate::names::types::ir::flow) fn record(
        &mut self,
        paths: &mut Paths,
        model: &Model,
        (types, aggregates): (&Types, &Aggregates),
        body: &Body,
        reached: &[BlockId],
    ) -> Result<(), &'static str> {
        let records = &mut self.records;
        // A guard view has a local identity in the inspection even if the
        // proof aliases it to the scrutinee. Reuse the arena storage for
        // those bodies and reuse the existing paths for the other bodies.
        if paths.has_views {
            paths.reset();
        }
        let edge_start = paths.edges.len();
        records.nodes.clear();
        records.selections.clear();
        records.subarrays.clear();
        records.temporaries.clear();
        let ownership = &mut self.ownership;
        let path_start = ownership.paths.len();
        let selected_start = ownership.selected.len();
        let block_start = ownership.reachable.len();
        let facts = &mut ownership.paths;
        for (index, local) in model.locals(body).iter().enumerate() {
            records.root(paths, facts, Root::Local(LocalId::new(index)), local.ty);
        }
        let projections = &model.projections[body.projections.indices()];
        for projection in projections {
            if let Place::Temporary(id) = projection.base
                && !matches!(
                    projection.kind,
                    ProjectionKind::Dereference { .. } | ProjectionKind::Slice(_)
                )
            {
                records.temporaries.push(id);
            }
        }

        for (index, value) in model.values[body.values.indices()].iter().enumerate() {
            if let Rvalue::Read(place, kind) = value.kind {
                if let Place::Temporary(id) = place {
                    records.temporaries.push(id);
                }
                let copy = kind == ReadKind::Copy;
                ownership.copies += usize::from(copy);
                ownership.selected.push((ValueId::new(index), copy));
            }
        }
        records.temporaries.sort_unstable_by_key(|id| id.index());
        records.temporaries.dedup();
        for index in 0..records.temporaries.len() {
            let id = records.temporaries[index];
            records.root(paths, facts, Root::Temporary(id), model.value(body, id).ty);
        }
        let root_end = facts.len();
        paths.slots.resize(projections.len(), None);
        for (index, projection) in projections.iter().enumerate() {
            if let Some(selection) =
                paths.select_projection(index, projection, types, aggregates)?
            {
                records.project(
                    paths,
                    facts,
                    &mut ownership.array_members,
                    projection,
                    selection,
                )?;
            }
        }
        let blocks = model.blocks(body);

        // The added edges belong only to roots that had no proof paths.
        paths.order_edges(edge_start);
        let mut bits = 0;
        for fact in &facts[path_start..root_end] {
            paths.allocate(fact.root, &mut bits);
        }
        for (fact, &selection) in facts[path_start..].iter_mut().zip(&records.selections) {
            let access = paths.access(selection)?;
            fact.bits = if access.empty {
                let bit = paths.empty_position(selection);
                Bits {
                    start: bit,
                    end: bit,
                }
            } else {
                access.bits
            };
        }
        ownership
            .reachable
            .resize(block_start + blocks.len(), false);
        for &id in reached {
            ownership.reachable[block_start + id.index()] = true;
        }
        ownership.bodies.push(BodyFacts {
            source: body.source,
            paths: path_start..facts.len(),
            selected: selected_start..ownership.selected.len(),
            blocks: block_start..ownership.reachable.len(),
        });
        Ok(())
    }
}

impl Records {
    fn root(&mut self, paths: &mut Paths, facts: &mut Vec<PathFact>, root: Root, ty: TypeId) {
        let place = match root {
            Root::Local(id) => Place::Local(id),
            Root::Temporary(id) => Place::Temporary(id),
        };
        paths.track(place);
        let node = paths.roots[&root];
        if !self.record_node(node, facts.len()) {
            return;
        }
        self.selections.push(Selection::Path(node));
        facts.push(PathFact {
            ty,
            root,
            parent: None,
            member: PathMember::Root,
            bits: Bits::default(),
        });
    }

    fn project(
        &mut self,
        paths: &Paths,
        facts: &mut Vec<PathFact>,
        array_members: &mut Vec<[u64; 2]>,
        projection: &Projection,
        selection: Selection,
    ) -> Result<(), &'static str> {
        let kind = match (projection.kind, selection) {
            (
                ProjectionKind::Field {
                    selection: AggregateOp::TupleField(field),
                    ..
                },
                _,
            ) => ProjectionFact::TupleField(field),
            (
                ProjectionKind::Field {
                    selection: AggregateOp::Field(field),
                    ..
                },
                _,
            ) => ProjectionFact::NominalField(field),
            (ProjectionKind::Elements { first, .. }, Selection::Path(_)) => {
                let (_, offset) = Paths::array_base(
                    paths
                        .selection(projection.base)
                        .ok_or("missing array path base")?,
                );
                ProjectionFact::Index(offset + array_length(first))
            }
            (
                ProjectionKind::Subarray { .. },
                Selection::Elements {
                    start,
                    end,
                    indexed: false,
                    ..
                },
            ) => ProjectionFact::Subarray(start, end),
            _ => return Ok(()),
        };
        self.member(paths, facts, array_members, selection, kind, projection.ty)
    }

    fn record_node(&mut self, node: u32, fact: usize) -> bool {
        let node = node as usize;
        if self.nodes.len() <= node {
            self.nodes.resize(node + 1, None);
        }
        if self.nodes[node].is_some() {
            return false;
        }
        self.nodes[node] = Some(crate::arena_index::slot(fact));
        true
    }

    fn member(
        &mut self,
        paths: &Paths,
        facts: &mut Vec<PathFact>,
        array_members: &mut Vec<[u64; 2]>,
        selection: Selection,
        member: ProjectionFact,
        ty: TypeId,
    ) -> Result<(), &'static str> {
        let parent = match selection {
            Selection::Path(node) => {
                if !self.record_node(node, facts.len()) {
                    return Ok(());
                }
                paths.nodes[node as usize]
                    .parent
                    .ok_or("projected path has no parent")?
                    .get()
                    - 1
            }
            Selection::Elements {
                array,
                start,
                end,
                indexed: false,
            } => {
                if !self.subarrays.insert((array, start, end)) {
                    return Ok(());
                }
                array
            }
            _ => return Ok(()),
        };
        let parent = self.nodes[parent as usize].ok_or("missing parent path fact")?;
        let root = facts[(parent.get() - 1) as usize].root;
        let member = match member {
            ProjectionFact::TupleField(field) => PathMember::TupleField(field),
            ProjectionFact::NominalField(field) => PathMember::NominalField(field),
            ProjectionFact::Index(index) => {
                let id = crate::arena_index::offset(array_members.len());
                array_members.push([index, index + 1]);
                PathMember::Index(id)
            }
            ProjectionFact::Subarray(start, end) => {
                let id = crate::arena_index::offset(array_members.len());
                array_members.push([start, end]);
                PathMember::Subarray(id)
            }
        };
        self.selections.push(selection);
        facts.push(PathFact {
            ty,
            root,
            parent: Some(parent),
            member,
            bits: Bits::default(),
        });
        Ok(())
    }
}

impl Ownership {
    pub(crate) fn write(&self, output: impl Write) -> io::Result<()> {
        let mut out = io::BufWriter::new(output);
        writeln!(out, "ownership-crate 1")?;
        for (index, body) in self.bodies.iter().enumerate() {
            writeln!(out, "body {index} source={}", body.source)?;
            for (id, path) in self.paths[body.paths.clone()].iter().enumerate() {
                write!(out, "  path m{id} type={} root={}", path.ty, path.root)?;
                if let Some(parent) = path.parent {
                    write!(
                        out,
                        " parent=m{}",
                        (parent.get() - 1) as usize - body.paths.start
                    )?;
                    match path.member {
                        PathMember::Root => unreachable!(),
                        PathMember::TupleField(id) => write!(out, " tuple-field={id}")?,
                        PathMember::NominalField(id) => write!(out, " nominal-field={id}")?,
                        PathMember::Index(id) => {
                            let [index, _] = self.array_members[id as usize];
                            write!(out, " array-index={index}")?;
                        }
                        PathMember::Subarray(id) => {
                            let [start, end] = self.array_members[id as usize];
                            write!(out, " subarray={start}..{end}")?;
                        }
                    }
                }
                writeln!(out, " subtree={}..{}", path.bits.start, path.bits.end)?;
            }
            for &(value, copy) in &self.selected[body.selected.clone()] {
                writeln!(out, "  use {value} {}", if copy { "copy" } else { "move" })?;
            }
            for (id, reachable) in self.reachable[body.blocks.clone()].iter().enumerate() {
                writeln!(out, "  block b{id} reachable={reachable}")?;
            }
            writeln!(out, "end-body")?;
        }
        out.write_all(b"eof ")?;
        self.write_counts(&mut out)?;
        out.flush()
    }

    pub(crate) fn write_counts(&self, mut out: impl Write) -> io::Result<()> {
        writeln!(
            out,
            "bodies={} paths={} copies={} moves={}",
            self.bodies.len(),
            self.paths.len(),
            self.copies,
            self.selected.len() - self.copies
        )
    }
}
