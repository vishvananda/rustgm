use crate::fasthash::{HashMap, HashSet};
use crate::names::types::ir::table_index;
use std::ops::Range;

use crate::names::types::{TypedCrate, layout::Layouts, store::Shape};

use super::super::{
    BOX_PAYLOAD, Instruction, LocalId, NodeId, NonZeroU32, Place, ProjectionId, Statement, TypeId,
    flow::{Bits, Paths, Root},
};
use super::plan::{BUDGET, Emitter, FULL, MAYBE, STORAGE};
use super::recipes::RecipeId;

type VariantSlots = (Range<usize>, Range<usize>);

#[derive(Clone, Copy)]
pub(in crate::names::types::ir) struct PartialDrop {
    pub(super) uses: u32,
    pub(in crate::names::types::ir) place: Place,
    pub(in crate::names::types::ir) access: Place,
    pub(in crate::names::types::ir) ty: TypeId,
    pub(in crate::names::types::ir) start: u32,
    pub(in crate::names::types::ir) end: u32,
}

#[derive(Clone, Copy, Eq, PartialEq, Hash)]
pub(in crate::names::types::ir) enum Step<T = RecipeId> {
    Field(u64, Option<T>, Option<NonZeroU32>),
    Interval(u64, u64, u64, T, Option<NonZeroU32>),
    Switch(u64, TypeId, Option<NonZeroU32>, u32),
    Variant(u32, u32),
    OwnedBox {
        offset: u64,
        owner: TypeId,
        shell: Option<T>,
        flag: Option<NonZeroU32>,
        end: u32,
    },
}

impl Step {
    // Jump targets are absolute indices in the selected table. Compare
    // them relative to this cleanup, keeping all other data unchanged.
    pub(super) fn relative(mut self, first: u32) -> Self {
        match &mut self {
            Self::Switch(_, _, _, end) | Self::Variant(_, end) | Self::OwnedBox { end, .. } => {
                *end -= first;
            }
            _ => {}
        }
        self
    }
}

impl<T> Step<T> {
    pub(in crate::names::types::ir) fn recipe(self) -> Option<T> {
        match self {
            Self::Field(_, recipe, _) => recipe,
            Self::Interval(_, _, _, recipe, _) => Some(recipe),
            Self::Switch(..) | Self::Variant(..) => None,
            Self::OwnedBox { shell, .. } => shell,
        }
    }

    pub(super) fn resolve<U>(self, mut select: impl FnMut(T, bool) -> U) -> Step<U> {
        match self {
            Self::Field(offset, recipe, flag) => {
                Step::Field(offset, recipe.map(|ty| select(ty, false)), flag)
            }
            Self::Interval(offset, first, last, recipe, flag) => {
                Step::Interval(offset, first, last, select(recipe, false), flag)
            }
            Self::Switch(offset, ty, flag, end) => Step::Switch(offset, ty, flag, end),
            Self::Variant(variant, end) => Step::Variant(variant, end),
            Self::OwnedBox {
                offset,
                owner,
                shell,
                flag,
                end,
            } => Step::OwnedBox {
                offset,
                owner,
                shell: shell.map(|ty| select(ty, true)),
                flag,
                end,
            },
        }
    }
}

#[derive(Clone, Copy)]
enum Piece {
    Field(u64, TypeId),
    Interval(u64, u64, u64, TypeId),
    Switch {
        offset: u64,
        ty: TypeId,
        end: u32,
        end_slot: u32,
    },
    Variant {
        ordinal: u32,
        end: u32,
        first_slot: u32,
    },
    OwnedBox {
        offset: u64,
        owner: TypeId,
        end: u32,
    },
}

#[derive(Clone, Copy)]
struct Entry {
    piece: Piece,
    slot: u32,
    bit: u32,
}

#[derive(Clone, Default)]
struct Split {
    last_drop: Option<u32>,
    pieces: Range<usize>,
    slots: Range<usize>,
    effects: Range<usize>,
}

#[derive(Clone, Copy)]
struct Member {
    ty: TypeId,
    path: Option<u32>,
    offset: u64,
    bits: Bits,
}

enum Expand {
    Member(Member),
    Interval(u64, u64, u64, TypeId, u32),
    OpenVariant(u32),
    Close,
    EndMember(u32, u32),
}

struct ProjectionParts {
    local: LocalId,
    bits: Bits,
    effects: Range<usize>,
    pieces: Option<Range<u32>>,
}

#[derive(Default)]
pub(super) struct Parts {
    divided: HashMap<u32, Range<u32>>,
    roots: HashMap<LocalId, Split>,
    /// Per-slot state used by the last whole-local cleanup of each split.
    selected: Vec<u8>,
    nodes: Vec<Entry>,
    effects: Vec<(u32, usize)>,
    projections: HashMap<ProjectionId, ProjectionParts>,
    pending: Vec<Expand>,
    markers: Vec<usize>,
    field_paths: HashMap<u64, u32>,
    variant_groups: HashMap<u32, (u32, Range<usize>)>,
    variant_slots: Vec<u32>,
    boxed_roots: HashSet<LocalId>,
    contains_box: bool,
    pub(super) prune_empty: bool,
    pub(super) count: usize,
}

impl Parts {
    pub(super) fn reset(&mut self) {
        self.divided.clear();
        self.roots.clear();
        self.selected.clear();
        self.nodes.clear();
        self.effects.clear();
        self.projections.clear();
        self.pending.clear();
        self.markers.clear();
        self.field_paths.clear();
        self.variant_groups.clear();
        self.variant_slots.clear();
        self.boxed_roots.clear();
        self.count = 0;
    }

    pub(super) fn split_move(&mut self, paths: &Paths, id: ProjectionId) {
        paths.split_ancestors(id, |path| {
            if let std::collections::hash_map::Entry::Vacant(entry) = self.divided.entry(path) {
                entry.insert(0..0);
                true
            } else {
                false
            }
        });
    }

    pub(super) fn contains(&self, local: LocalId) -> bool {
        self.roots.contains_key(&local)
    }

    pub(super) fn frame_steps(
        &self,
        local: LocalId,
        current: &[u8],
        flags: &[Option<NonZeroU32>],
        steps: &mut Vec<Step<TypeId>>,
        work: &mut usize,
    ) -> Result<(), &'static str> {
        let pieces = &self.roots[&local].pieces;
        *work = work.checked_sub(pieces.len()).ok_or(BUDGET)?;
        let mut index = pieces.start;
        self.steps(
            steps,
            &mut |ty, _| Ok(ty),
            current,
            flags,
            &mut index,
            pieces.end,
            None,
            false,
        )
    }

    pub(super) fn split_root(&self, paths: &Paths, local: LocalId) -> bool {
        paths
            .root_path(Root::Local(local))
            .is_some_and(|path| self.divided.contains_key(&path))
    }

    pub(super) fn slots(&self, local: LocalId) -> Range<usize> {
        self.roots
            .get(&local)
            .map_or(0..0, |split| split.slots.clone())
    }

    pub(super) fn add(
        &mut self,
        typed: &TypedCrate,
        layouts: &Layouts,
        paths: &Paths,
        local: LocalId,
        ty: TypeId,
        work: &mut usize,
    ) -> Result<(), &'static str> {
        let Some(path) = paths.root_path(Root::Local(local)) else {
            return Ok(());
        };
        if !self.divided.contains_key(&path) {
            return Ok(());
        }
        let pieces = self.nodes.len();
        let effects = self.effects.len();
        let slots = self.count;
        self.contains_box = false;
        self.expand(
            typed,
            layouts,
            paths,
            Member {
                ty,
                path: Some(path),
                offset: 0,
                bits: paths.path_bits(path),
            },
            work,
        )?;
        if self.contains_box {
            self.boxed_roots.insert(local);
        }
        self.effects[effects..].sort_unstable();
        self.selected.resize(self.count, 0);
        self.roots.insert(
            local,
            Split {
                last_drop: None,
                pieces: pieces..self.nodes.len(),
                slots: slots..self.count,
                effects: effects..self.effects.len(),
            },
        );
        Ok(())
    }

    pub(super) fn project(&mut self, local: LocalId, id: ProjectionId, paths: &Paths) {
        if let Some(root) = self.roots.get(&local)
            && let Some(access) = paths.projection(id)
            && !access.empty
            && !access.indexed
        {
            let effects = &self.effects[root.effects.clone()];
            let boundary =
                |bit| root.effects.start + effects.partition_point(|&(key, _)| key < bit);
            let range = boundary(access.bits.start)..boundary(access.bits.end);
            if !range.is_empty() {
                // Box children restart their offsets at the loaded pointer.
                // Retain the address steps leading up to a replacement.
                let pieces = if self.boxed_roots.contains(&local) {
                    None
                } else {
                    paths
                        .projected_path(id)
                        .and_then(|path| self.divided.get(&path).cloned())
                };
                self.projections.insert(
                    id,
                    ProjectionParts {
                        local,
                        bits: access.bits,
                        effects: range,
                        pieces,
                    },
                );
            }
        }
    }

    pub(super) fn effects(&self, id: ProjectionId) -> &[(u32, usize)] {
        self.projections
            .get(&id)
            .map_or(&[], |parts| &self.effects[parts.effects.clone()])
    }

    pub(super) fn variant_slots(
        &mut self,
        path: u32,
        variant: u32,
        work: &mut usize,
    ) -> Result<Option<VariantSlots>, &'static str> {
        let Some(pieces) = self.divided.get(&path).filter(|range| !range.is_empty()) else {
            return Ok(None);
        };
        let first_piece = pieces.start;
        let Entry {
            piece: Piece::Switch { end, end_slot, .. },
            slot,
            ..
        } = self.nodes[first_piece as usize]
        else {
            return Ok(None);
        };
        let (first, slots) = if let Some(group) = self.variant_groups.get(&first_piece) {
            group
        } else {
            let start = self.variant_slots.len();
            let mut node = first_piece as usize + 1;
            let mut first = None;
            while node < end as usize {
                *work = work.checked_sub(1).ok_or(BUDGET)?;
                let Piece::Variant {
                    ordinal,
                    end,
                    first_slot,
                } = self.nodes[node].piece
                else {
                    unreachable!()
                };
                first.get_or_insert(ordinal);
                self.variant_slots.push(first_slot);
                node = end as usize;
            }
            let Some(first) = first else { return Ok(None) };
            self.variant_slots.push(end_slot);
            self.variant_groups
                .entry(first_piece)
                .or_insert((first, start..self.variant_slots.len()))
        };
        let Some(index) = variant
            .checked_sub(*first)
            .map(|index| index as usize)
            .filter(|&index| index + 1 < slots.len())
        else {
            return Ok(None);
        };
        let at = slots.start + index;
        let active = self.variant_slots[at] as usize..self.variant_slots[at + 1] as usize;
        let payload = slot as usize + 1..end_slot as usize;
        if self.storage() > STORAGE {
            return Err(BUDGET);
        }
        Ok(Some((payload, active)))
    }

    fn add_entry(&mut self, piece: Piece, bit: u32) -> std::result::Result<(), &'static str> {
        let slot = if matches!(piece, Piece::Variant { .. }) {
            u32::MAX
        } else {
            let slot = self.count;
            self.effects.push((bit, slot));
            self.count += 1;
            table_index(slot)?
        };
        self.nodes.push(Entry { piece, slot, bit });
        Ok(())
    }

    fn expand(
        &mut self,
        typed: &TypedCrate,
        layouts: &Layouts,
        paths: &Paths,
        root: Member,
        work: &mut usize,
    ) -> Result<(), &'static str> {
        self.pending.push(Expand::Member(root));
        while let Some(task) = self.pending.pop() {
            *work = work.checked_sub(1).ok_or(BUDGET)?;
            match task {
                Expand::Member(member) => {
                    self.expand_member(typed, layouts, paths, member, work)?;
                }
                Expand::Interval(offset, first, last, ty, bit) => {
                    self.add_entry(Piece::Interval(offset, first, last, ty), bit)?;
                }
                Expand::OpenVariant(variant) => {
                    self.markers.push(self.nodes.len());
                    self.add_entry(
                        Piece::Variant {
                            ordinal: variant,
                            end: 0,
                            first_slot: table_index(self.count)?,
                        },
                        0,
                    )?;
                }
                Expand::Close => {
                    let end = table_index(self.nodes.len())?;
                    let open = self
                        .markers
                        .pop()
                        .ok_or("missing partial destruction marker")?;
                    self.nodes[open].piece = match self.nodes[open].piece {
                        Piece::Switch { offset, ty, .. } => Piece::Switch {
                            offset,
                            ty,
                            end,
                            end_slot: table_index(self.count)?,
                        },
                        Piece::Variant {
                            ordinal,
                            first_slot,
                            ..
                        } => Piece::Variant {
                            ordinal,
                            end,
                            first_slot,
                        },
                        Piece::OwnedBox { offset, owner, .. } => {
                            Piece::OwnedBox { offset, owner, end }
                        }
                        _ => unreachable!(),
                    };
                }
                Expand::EndMember(path, start) => {
                    self.divided
                        .insert(path, start..table_index(self.nodes.len())?);
                }
            }
            if self.storage() > STORAGE {
                return Err(BUDGET);
            }
        }
        Ok(())
    }

    fn storage(&self) -> usize {
        self.nodes.capacity() * size_of::<Entry>()
            + self.selected.capacity()
            + self.effects.capacity() * size_of::<(u32, usize)>()
            + self.pending.capacity() * size_of::<Expand>()
            + self.markers.capacity() * size_of::<usize>()
            + self.divided.capacity() * 16
            + self.roots.capacity() * (size_of::<Split>() + 8)
            + self.projections.capacity() * (size_of::<ProjectionParts>() + 8)
            + self.field_paths.capacity() * 16
            + self.variant_groups.capacity() * (size_of::<(u32, (u32, Range<usize>))>() + 1)
            + self.variant_slots.capacity() * size_of::<u32>()
            + self.boxed_roots.capacity() * (size_of::<LocalId>() + 1)
    }

    fn expand_member(
        &mut self,
        typed: &TypedCrate,
        layouts: &Layouts,
        paths: &Paths,
        member: Member,
        work: &mut usize,
    ) -> Result<(), &'static str> {
        let Member {
            ty,
            path,
            offset,
            bits,
        } = member;
        let Some(path) = path.filter(|path| self.divided.contains_key(path)) else {
            self.add_entry(Piece::Field(offset, ty), bits.start)?;
            return Ok(());
        };
        self.pending
            .push(Expand::EndMember(path, table_index(self.nodes.len())?));
        let ty = typed.types.revealed(ty).unwrap_or(ty);
        let ty = match typed.types.get(ty) {
            Shape::Array(..)
            | Shape::DependentArray(..)
            | Shape::Tuple(_)
            | Shape::Aggregate(..)
            | Shape::Closure(..) => ty,
            _ => paths
                .path_owner(path)
                .map_or(ty, |owner| typed.types.revealed(owner).unwrap_or(owner)),
        };
        if let Shape::Array(element, _) | Shape::DependentArray(element, _) = typed.types.get(ty) {
            let stride = if typed.types.has_parameters(element) {
                0
            } else {
                layouts
                    .get(element)
                    .ok_or("missing array element layout")?
                    .size
            };
            self.expand_array(paths, path, offset, element, stride, work)?;
            return Ok(());
        }
        self.field_paths.clear();
        for (field, _, child) in paths.path_edges(path) {
            *work = work.checked_sub(1).ok_or(BUDGET)?;
            if let Some(child) = child {
                self.field_paths.insert(field, child);
            }
        }
        if let Some((_, payload)) = typed.aggregates.box_storage(&typed.types, ty)
            && let Some(&child) = self.field_paths.get(&u64::from(BOX_PAYLOAD))
        {
            self.contains_box = true;
            self.markers.push(self.nodes.len());
            self.add_entry(
                Piece::OwnedBox {
                    offset,
                    owner: ty,
                    end: 0,
                },
                bits.start,
            )?;
            self.pending.push(Expand::Close);
            if typed.types.storage_needs_drop(payload) {
                self.push_member(paths, payload, Some(child), 0, bits);
            }
            return Ok(());
        }
        let abstract_layout = typed.types.has_parameters(ty);
        let storage = match typed.types.get(ty) {
            Shape::Closure(_, _, _, env) => env,
            _ => ty,
        };
        match typed.types.get(storage) {
            Shape::Tuple(list) => {
                let fields = typed.types.lists.get(list);
                *work = work.checked_sub(fields.len()).ok_or(BUDGET)?;
                for (field, &element) in fields.iter().enumerate().rev() {
                    if !typed.types.storage_needs_drop(element) {
                        continue;
                    }
                    let child = self.field_paths.get(&(field as u64)).copied();
                    self.push_member(
                        paths,
                        element,
                        child,
                        offset
                            + if abstract_layout {
                                0
                            } else {
                                layouts.tuple_offset(ty, table_index(field)?)
                            },
                        bits,
                    );
                }
            }
            Shape::Aggregate(_, nominal, _, _) => {
                let nominal = &typed.aggregates.nominals[nominal as usize];
                if nominal.is_enum {
                    self.markers.push(self.nodes.len());
                    self.add_entry(
                        Piece::Switch {
                            offset,
                            ty,
                            end: 0,
                            end_slot: 0,
                        },
                        bits.start,
                    )?;
                    self.pending.push(Expand::Close);
                }
                for variant in nominal.variants.clone().rev() {
                    let fields = typed.aggregates.variants[variant as usize].fields.clone();
                    *work = work.checked_sub(1 + fields.len()).ok_or(BUDGET)?;
                    if nominal.is_enum {
                        self.pending.push(Expand::Close);
                    }
                    for field in fields.rev() {
                        let child_ty = typed.aggregates.field_type(ty, field);
                        if !typed.types.storage_needs_drop(child_ty) {
                            continue;
                        }
                        let child = self.field_paths.get(&u64::from(field)).copied();
                        self.push_member(
                            paths,
                            child_ty,
                            child,
                            offset
                                + if abstract_layout {
                                    0
                                } else {
                                    layouts.field_offset(ty, field)
                                },
                            bits,
                        );
                    }
                    if nominal.is_enum {
                        self.pending.push(Expand::OpenVariant(variant));
                    }
                }
            }
            _ => unreachable!("only owning products can be split"),
        }
        Ok(())
    }

    fn expand_array(
        &mut self,
        paths: &Paths,
        path: u32,
        offset: u64,
        element: TypeId,
        stride: u64,
        work: &mut usize,
    ) -> Result<(), &'static str> {
        let mut edges = paths.path_edges(path).rev();
        let Some((mut end, _, _)) = edges.next() else {
            return Ok(());
        };
        for (first, bit, child) in edges {
            *work = work.checked_sub(1).ok_or(BUDGET)?;
            if end - first == 1 {
                self.push_member(
                    paths,
                    element,
                    child,
                    offset + first * stride,
                    Bits {
                        start: bit,
                        end: bit + 1,
                    },
                );
            } else {
                self.pending
                    .push(Expand::Interval(offset, first, end, element, bit));
            }
            end = first;
        }
        Ok(())
    }

    fn push_member(
        &mut self,
        paths: &Paths,
        ty: TypeId,
        path: Option<u32>,
        offset: u64,
        parent: Bits,
    ) {
        let bits = path.map_or(parent, |path| paths.path_bits(path));
        self.pending.push(Expand::Member(Member {
            ty,
            path,
            offset,
            bits,
        }));
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "local destruction reads the incoming path and flag tables while appending to separate statement and work buffers"
    )]
    pub(super) fn select(
        &mut self,
        emitter: &mut Emitter<'_>,
        current: &[u8],
        flags: &[Option<NonZeroU32>],
        local: LocalId,
        ty: TypeId,
        source: NodeId,
        statements: &mut Vec<Statement>,
        work: &mut usize,
    ) -> Result<(), &'static str> {
        // The type, piece tree and flag identities are fixed for this local
        // during rewriting. Many exits see exactly the same live pieces.
        // Share their plan, retaining a statement at each exit's own site.
        let split = &self.roots[&local];
        let slots = split.slots.clone();
        if let Some(id) = split.last_drop
            && current[slots.clone()] == self.selected[slots.clone()]
        {
            *work = work.checked_sub(slots.len()).ok_or(BUDGET)?;
            emitter.selected.partials[id as usize].uses += 1;
            statements.push(Statement {
                source,
                kind: Instruction::DestroyParts(id),
            });
            return Ok(());
        }
        let first = emitter.selected.partials.len();
        self.emit(
            emitter,
            current,
            flags,
            local,
            Place::Local(local),
            None,
            split.pieces.clone(),
            ty,
            source,
            statements,
            work,
        )?;
        if first != emitter.selected.partials.len() {
            self.selected[slots.clone()].copy_from_slice(&current[slots]);
            if let Some(split) = self.roots.get_mut(&local) {
                split.last_drop = Some(table_index(first)?);
            }
        }
        Ok(())
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "replacement has a projection target and consumes the current path state before the new value is stored"
    )]
    pub(super) fn replace(
        &self,
        emitter: &mut Emitter<'_>,
        current: &[u8],
        flags: &[Option<NonZeroU32>],
        id: ProjectionId,
        ty: TypeId,
        source: NodeId,
        statements: &mut Vec<Statement>,
        work: &mut usize,
    ) -> Result<(), &'static str> {
        let parts = &self.projections[&id];
        if !self.effects[parts.effects.clone()]
            .iter()
            .any(|&(_, slot)| current[slot] & FULL != 0)
        {
            return Ok(());
        }
        let pieces = parts.pieces.as_ref().map_or_else(
            || self.roots[&parts.local].pieces.clone(),
            |range| range.start as usize..range.end as usize,
        );
        self.emit(
            emitter,
            current,
            flags,
            parts.local,
            Place::Projection(id),
            Some(parts.bits),
            pieces,
            ty,
            source,
            statements,
            work,
        )
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "both local and projected drops share this emitter with independent selection ranges and mutable outputs"
    )]
    fn emit(
        &self,
        emitter: &mut Emitter<'_>,
        current: &[u8],
        flags: &[Option<NonZeroU32>],
        local: LocalId,
        access: Place,
        within: Option<Bits>,
        pieces: Range<usize>,
        ty: TypeId,
        source: NodeId,
        statements: &mut Vec<Statement>,
        work: &mut usize,
    ) -> Result<(), &'static str> {
        *work = work.checked_sub(pieces.len()).ok_or(BUDGET)?;
        if within.is_none()
            && !current[self.roots[&local].slots.clone()]
                .iter()
                .any(|state| state & FULL != 0)
        {
            return Ok(());
        }
        let start = table_index(emitter.selected.steps.len())?;
        let mut index = pieces.start;
        self.steps(
            &mut emitter.selected.steps,
            &mut |ty, shell| {
                if shell {
                    emitter
                        .recipes
                        .select_box_shell(emitter.typed, emitter.layouts, ty)
                } else {
                    emitter.recipes.select(emitter.typed, emitter.layouts, ty)
                }
            },
            current,
            flags,
            &mut index,
            pieces.end,
            within,
            false,
        )?;
        if emitter.selected.steps.len() != start as usize {
            let id = table_index(emitter.selected.partials.len())?;
            let range = emitter.selected.share_steps(start)?;
            emitter.selected.partials.push(PartialDrop {
                uses: 1,
                place: Place::Local(local),
                access,
                ty,
                start: range.start,
                end: range.end,
            });
            statements.push(Statement {
                source,
                kind: Instruction::DestroyParts(id),
            });
        }
        Ok(())
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "recursive variant walks share the cursor, recipe selector and output but narrow the piece range"
    )]
    fn steps<T: Copy>(
        &self,
        steps: &mut Vec<Step<T>>,
        select: &mut impl FnMut(TypeId, bool) -> Result<T, &'static str>,
        current: &[u8],
        flags: &[Option<NonZeroU32>],
        index: &mut usize,
        end: usize,
        within: Option<Bits>,
        variant_group: bool,
    ) -> Result<(), &'static str> {
        while *index < end {
            let Entry { piece, slot, bit } = self.nodes[*index];
            *index += 1;
            let selected = within.is_none_or(|range| range.start <= bit && bit < range.end);
            let state = current.get(slot as usize).copied().unwrap_or(FULL);
            let flag = if state == MAYBE && selected {
                Some(flags[slot as usize].ok_or("missing partial drop flag")?)
            } else {
                None
            };
            match piece {
                Piece::Field(offset, ty) if selected => {
                    let recipe = if state & FULL != 0 {
                        Some(select(ty, false)?)
                    } else {
                        None
                    };
                    // A moved field has no destructor and never needs a flag.
                    // Standalone course views still show the offset calculation.
                    if recipe.is_some() || !self.prune_empty && offset != 0 {
                        steps.push(Step::Field(offset, recipe, flag));
                    }
                }
                Piece::Interval(offset, first, last, ty) if selected => {
                    if state & FULL != 0 {
                        let recipe = select(ty, false)?;
                        steps.push(Step::Interval(offset, first, last, recipe, flag));
                    }
                }
                Piece::Switch {
                    offset,
                    ty,
                    end: stop,
                    ..
                } => {
                    if !selected {
                        while *index < stop as usize {
                            let Piece::Variant { end, .. } = self.nodes[*index].piece else {
                                unreachable!()
                            };
                            *index += 1;
                            self.steps(
                                steps,
                                select,
                                current,
                                flags,
                                index,
                                end as usize,
                                within,
                                false,
                            )?;
                        }
                    } else if state & FULL != 0 {
                        let mark = steps.len();
                        steps.push(Step::Switch(offset, ty, flag, 0));
                        self.steps(
                            steps,
                            select,
                            current,
                            flags,
                            index,
                            stop as usize,
                            within,
                            true,
                        )?;
                        if self.prune_empty && steps.len() == mark + 1 {
                            steps.pop();
                        } else {
                            steps[mark] = Step::Switch(offset, ty, flag, table_index(steps.len())?);
                        }
                    } else {
                        *index = stop as usize;
                    }
                }
                Piece::Variant {
                    ordinal: variant,
                    end: stop,
                    ..
                } => {
                    debug_assert!(variant_group);
                    let mark = steps.len();
                    steps.push(Step::Variant(variant, 0));
                    self.steps(
                        steps,
                        select,
                        current,
                        flags,
                        index,
                        stop as usize,
                        within,
                        variant_group,
                    )?;
                    if self.prune_empty && steps.len() == mark + 1 {
                        steps.pop();
                    } else {
                        steps[mark] = Step::Variant(variant, table_index(steps.len())?);
                    }
                }
                Piece::OwnedBox {
                    offset,
                    owner,
                    end: stop,
                } => {
                    if selected && state & FULL == 0 {
                        *index = stop as usize;
                        continue;
                    }
                    let shell = if selected {
                        Some(select(owner, true)?)
                    } else {
                        None
                    };
                    let mark = steps.len();
                    steps.push(Step::OwnedBox {
                        offset,
                        owner,
                        shell,
                        flag,
                        end: 0,
                    });
                    self.steps(
                        steps,
                        select,
                        current,
                        flags,
                        index,
                        stop as usize,
                        within,
                        false,
                    )?;
                    if shell.is_none() && steps.len() == mark + 1 {
                        steps.pop();
                    } else {
                        steps[mark] = Step::OwnedBox {
                            offset,
                            owner,
                            shell,
                            flag,
                            end: table_index(steps.len())?,
                        };
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }
}
