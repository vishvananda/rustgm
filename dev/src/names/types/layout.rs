mod compact;
mod nullable;
pub(super) use nullable::Nullable;
mod invariant;
pub(super) mod pointer;
pub(super) mod simd;
mod validity;

use std::io::{self, BufWriter, Write};

use crate::literal::number::{FloatType, IntType};
use crate::names::Kind;
use crate::token_output::write_spelling;

use super::aggregates::{Aggregates, ArenaRange, Nominal, Repr};
use super::store::{Primitive, Shape, array_length};
use super::{
    Checker, DefId, Error, ExpansionError, Function, Graph, HashMap, HashSet, Missing, Result,
    Site, Syntax, TypeId, TypedCrate, Types, aggregates, store,
};

const POINTER_BYTES: u32 = 8;

const OBJECT_LIMIT: u64 = i64::MAX as u64;
const INHABITED: u8 = 1;
const REFERENCES: u8 = 2;
const SIMD: u8 = 8;
const ZERO_FIELDS: u8 = 16;

#[derive(Default)]
struct FieldArgumentProof {
    assumptions: super::declarations::traits::Assumptions,
    solver: super::declarations::traits::TraitProof,
    proof: super::regions::Proof,
}

#[derive(Clone, Copy)]
pub(super) struct OffsetStep {
    pub(super) variant: u32,
    pub(super) field: u32,
}

#[derive(Clone, Copy)]
pub(super) struct Layout {
    pub(super) size: u64,
    align_log2: u8,
    pub(super) tag: Option<IntType>,
    flags: u8,
    tuple_start: u32,
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "the number of trailing zeros in a u32 is at most 32"
)]
fn alignment_exponent(value: u32) -> u8 {
    value.trailing_zeros() as u8
}

impl Layout {
    pub(super) fn template() -> Self {
        Self::scalar(0)
    }

    pub(super) fn scalar(size: u32) -> Self {
        Self {
            size: size.into(),
            align_log2: alignment_exponent(size.max(1)),
            tag: None,
            flags: INHABITED,
            tuple_start: 0,
        }
    }

    pub(super) fn align(self) -> u32 {
        1 << self.align_log2
    }

    fn raise_alignment(&mut self, minimum: u32) {
        debug_assert!(minimum.is_power_of_two());
        self.align_log2 = self.align_log2.max(alignment_exponent(minimum));
    }

    pub(super) fn references(self) -> bool {
        self.flags & REFERENCES != 0
    }

    pub(super) fn vector_128(self) -> bool {
        self.vector() && self.size == 16
    }

    pub(super) fn vector(self) -> bool {
        self.flags & SIMD != 0
    }

    pub(super) fn inhabited(self) -> bool {
        self.flags & INHABITED != 0
    }
}

#[derive(Default)]
pub(super) struct Layouts {
    entries: Vec<Option<Layout>>,
    unsized_prefixes: HashMap<TypeId, Layout>,
    object_prefix_sizes: Option<Box<HashMap<TypeId, u64>>>,
    dynamic: Option<Box<HashMap<TypeId, DynamicLayout>>>,
    field_offsets: Vec<u64>,
    applied_field_offsets: Vec<u64>,
    applied_offsets: HashMap<TypeId, (u32, u32)>,
    tuple_offsets: Vec<u64>,
    compact_alignments: Vec<u8>,
    carriers: HashMap<TypeId, nullable::Niche>,
    pub(super) transparent_pointers: HashMap<TypeId, TypeId>,
    /// Transparent wrappers of a wide pointer, such as `Pin<&mut dyn T>`.
    /// The same wrapper of a thin pointer is a transparent pointer, which
    /// an object method's thin receiver needs.
    pub(super) wide_transparent_pointers: HashSet<TypeId>,
    pub(super) nullable: HashMap<TypeId, nullable::Nullable>,
    // Specialized enums whose other variants are absent. The surviving
    // variant keeps its declaration identity even without a stored tag.
    sole_variants: Option<Box<HashMap<TypeId, u32>>>,
    pub(super) required_nonzero: HashMap<u32, TypeId>,
}

#[derive(Clone, Copy)]
pub(super) enum DynamicTail {
    Sequence(Layout),
    Object,
}

pub(super) struct DynamicLayout {
    pub(super) tail: DynamicTail,
    pub(super) prefixes: Box<[DynamicPrefix]>,
}

pub(super) struct DynamicPrefix {
    pub(super) offset: u64,
    pub(super) align: u32,
    pub(super) pack: u32,
}

impl DynamicLayout {
    pub(super) fn extend(&self, mut size: u64, mut align: u32) -> Option<(u64, u32)> {
        for prefix in self.prefixes.iter().rev() {
            let tail_align = align.min(prefix.pack);
            let offset = align_up(prefix.offset, tail_align)?;
            align = prefix.align.max(tail_align);
            size = align_up(offset.checked_add(size)?, align)?;
        }
        (size <= OBJECT_LIMIT).then_some((size, align))
    }
}

#[derive(Default)]
pub(super) struct DependencyOrder {
    pub(super) states: Vec<u8>,
    stack: Vec<(TypeId, u32)>,
}

#[derive(Default)]
pub(super) struct LayoutWork {
    pub(super) layouts: Layouts,
    order: DependencyOrder,
    declarations: usize,
    validity: Option<Box<validity::Queries>>,
    drop_pending: Vec<TypeId>,
}

const VISITING: u8 = 1;
const DONE: u8 = 2;
const DROP_VISITED: u8 = 3;

impl DependencyOrder {
    pub(super) fn completed(&self, ty: TypeId) -> bool {
        matches!(self.states.get(ty.index()), Some(&DONE | &DROP_VISITED))
    }

    pub(super) fn extend_imported(
        &mut self,
        graph: &Graph,
        typed: &mut TypedCrate,
        first_nominal: usize,
        first_type: usize,
    ) -> Result<()> {
        let TypedCrate {
            types,
            aggregates,
            layout_order,
            ..
        } = typed;
        let first = self.states.is_empty();
        self.states.resize(types.shapes.len(), 0);
        if first {
            for &ty in layout_order.iter() {
                self.states[ty.index()] = DONE;
            }
        }
        let start = layout_order.len();
        for nominal in &aggregates.nominals[first_nominal..] {
            self.visit(
                types,
                aggregates,
                nominal.ty,
                |ty| {
                    layout_order.push(ty);
                    Ok(())
                },
                graph,
            )?;
        }
        for &ty in &layout_order[start..] {
            complete_nominal_properties(types, aggregates, graph, ty, true)?;
        }
        for index in first_type..types.shapes.len() {
            let ty = TypeId::new(index);
            match types.get(ty) {
                // Preserve the nominal's completed drop, Copy and tail facts.
                Shape::Aggregate(_, _, _, arguments)
                    if arguments != store::List::EMPTY || self.completed(ty) => {}
                _ => types.refresh_properties(ty),
            }
        }
        Ok(())
    }

    pub(super) fn visit(
        &mut self,
        types: &Types,
        aggregates: &Aggregates,
        root: TypeId,
        mut complete: impl FnMut(TypeId) -> Result<()>,
        graph: &Graph,
    ) -> Result<()> {
        if self.completed(root) {
            return Ok(());
        }
        self.stack.push((root, 0));
        self.states[root.index()] = VISITING;
        while let Some((ty, index)) = self.stack.last_mut() {
            let owner = *ty;
            if let Some(child) = dependency(types, aggregates, owner, *index as usize) {
                *index += 1;
                match self.states[child.index()] {
                    DONE | DROP_VISITED => {}
                    VISITING => {
                        let mut cycle = self.stack.iter().skip_while(|&&(ty, _)| ty != child);
                        let diagnostic = cycle
                            .clone()
                            .find_map(|&(ty, _)| match types.get(ty) {
                                Shape::Aggregate(_, index, _, args) => {
                                    let message = if args == store::List::EMPTY {
                                        "recursive type has infinite size"
                                    } else {
                                        "recursive generic aggregate storage"
                                    };
                                    Some((aggregates.nominals[index as usize].source, message))
                                }
                                _ => None,
                            })
                            .or_else(|| {
                                cycle.find_map(|&(ty, _)| match types.get(ty) {
                                    Shape::Opaque(id, ..) => graph
                                        .def(id.owner)
                                        .site
                                        .map(|site| (site, "recursive type has infinite size")),
                                    _ => None,
                                })
                            });
                        return Err(diagnostic.map_or_else(
                            || {
                                Error::layout(child.ordinal(), "recursive type has infinite size")
                                    .into()
                            },
                            |(site, message)| graph.type_diagnostic(site, message),
                        ));
                    }
                    _ => {
                        self.stack.push((child, 0));
                        self.states[child.index()] = VISITING;
                    }
                }
            } else {
                complete(owner)?;
                self.states[owner.index()] = DONE;
                self.stack.pop();
            }
        }
        Ok(())
    }
}

pub(super) fn dependency(
    types: &Types,
    aggregates: &Aggregates,
    ty: TypeId,
    index: usize,
) -> Option<TypeId> {
    match types.get(ty) {
        Shape::Opaque(..) | Shape::Projection(..) if index == 0 => types.revealed(ty),
        Shape::Generator(..) | Shape::Coroutine(..) | Shape::Future(..) if index == 0 => {
            types.revealed(ty).or_else(|| types.frame_storage(ty))
        }
        Shape::Closure(_, _, _, env) if index == 0 && env != store::UNIT => Some(env),
        Shape::Tuple(list) => types.lists.get(list).get(index).copied(),
        Shape::Array(element, _)
        | Shape::DependentArray(element, _)
        | Shape::Slice(element)
        | Shape::Pattern(element, _)
            if index == 0 =>
        {
            Some(element)
        }
        Shape::Aggregate(_, id, _, _) => {
            let variants = aggregates.variants(id);
            let start = variants.first()?.fields.start;
            let end = variants.last()?.fields.end;
            let field = start.checked_add(u32::try_from(index).ok()?)?;
            (field < end).then(|| aggregates.field_type(ty, field))
        }
        _ => None,
    }
}

#[derive(Default)]
pub(super) struct Alignments {
    order: DependencyOrder,
    alignments: HashMap<TypeId, u32>,
}

impl Alignments {
    pub(super) fn get(
        &mut self,
        types: &Types,
        aggregates: &Aggregates,
        graph: &Graph,
        ty: TypeId,
        discriminant: impl Fn(u32) -> u128,
    ) -> Result<u32> {
        let ty = match types.get(ty) {
            Shape::Slice(element) => element,
            _ => ty,
        };
        if self.order.states.len() < types.shapes.len() {
            self.order.states.resize(types.shapes.len(), 0);
        }
        let alignments = &mut self.alignments;
        self.order.visit(
            types,
            aggregates,
            ty,
            |ty| {
                let mut align = 1;
                let mut index = 0;
                while let Some(child) = dependency(types, aggregates, ty, index) {
                    align = align.max(alignments[&child]);
                    index += 1;
                }
                match types.get(ty) {
                    Shape::Primitive(Primitive::Str) => {}
                    Shape::Primitive(primitive) => align = primitive_size(primitive),
                    Shape::Pointer(..) | Shape::Reference(..) | Shape::Function { .. } => {
                        align = POINTER_BYTES;
                    }
                    // A borrow from packed storage must be aligned for every
                    // application of the checked body. Keep an unresolved
                    // field layout unknown through its enclosing types.
                    Shape::Parameter(..) | Shape::Projection(..) => align = u32::MAX,
                    Shape::Aggregate(_, id, _, _) => {
                        let nominal = &aggregates.nominals[id as usize];
                        if nominal.repr.simd {
                            align = simd::layout(types, aggregates, graph, ty, id)?.align();
                        } else {
                            if nominal.repr.packed != 0 && align != u32::MAX {
                                align = align.min(nominal.repr.packed);
                            }
                            if let Some(tag) = nominal_tag(nominal, &discriminant, || {
                                source_scalar_tag(types, aggregates, graph, ty, id, &discriminant)
                            }) {
                                align = align.max(tag.width() / 8);
                            }
                            align = align.max(nominal.repr.align);
                        }
                    }
                    _ => {}
                }
                alignments.insert(ty, align);
                Ok(())
            },
            graph,
        )?;
        Ok(alignments[&ty])
    }
}

fn nominal_tag(
    nominal: &Nominal,
    discriminant: impl Fn(u32) -> u128,
    scalar_tag: impl FnOnce() -> Option<IntType>,
) -> Option<IntType> {
    let repr = nominal.repr;
    if !nominal.is_enum || repr.transparent {
        None
    } else if let Some(kind) = repr.integer {
        Some(kind)
    } else if repr.c {
        Some(c_tag(nominal.variants.clone().map(discriminant)))
    } else {
        scalar_tag().or_else(|| (nominal.variants.len() > 1).then_some(IntType::I64))
    }
}

fn source_scalar_tag(
    types: &Types,
    aggregates: &Aggregates,
    graph: &Graph,
    ty: TypeId,
    nominal: u32,
    discriminant: impl Fn(u32) -> u128,
) -> Option<IntType> {
    let record = &aggregates.nominals[nominal as usize];
    let variants = aggregates.variants(nominal);
    if variants.len() < 2 {
        return None;
    }
    let portable_source = matches!(types.get(ty), Shape::Aggregate(def, ..)
        if graph.portable_source_declaration(def));
    if !graph.has_source_sysroot() && !portable_source {
        return None;
    }
    let fallback = || {
        if !graph.compact_layout() {
            return None;
        }
        let (first, last) =
            compact::tag_range(record, discriminant, |bits| i128::from(signed_tag(bits)))?;
        Some(compact::smallest_tag(first, last))
    };
    let [first, second] = variants else {
        return fallback();
    };
    let payload = match (first.fields.len(), second.fields.len()) {
        (0, 1) => second.fields.start,
        (1, 0) => first.fields.start,
        _ => return fallback(),
    };
    let Shape::Primitive(scalar @ (Primitive::Integer(_) | Primitive::Float(_))) =
        types.get(aggregates.field_type(ty, payload))
    else {
        return fallback();
    };
    // The portable source profile uses the minimal tag for an implicit
    // two-case enum. Both sides of the metadata boundary use its owner.
    if portable_source && !record.discriminants.explicit {
        return Some(IntType::U8);
    }
    // A direct tag may fill the existing padding before a single scalar.
    // These default-repr data enums have the implicit discriminants 0 and 1.
    Some(match primitive_size(scalar) {
        1 => IntType::U8,
        2 => IntType::U16,
        4 => IntType::U32,
        8 => IntType::U64,
        16 => IntType::U128,
        _ => unreachable!(),
    })
}

impl Checker<'_> {
    pub(super) fn check_transparent_declarations(&self) -> Result<()> {
        let typed = &self.typed;
        let mut work = LayoutWork::default();
        for nominal in &typed.aggregates.nominals {
            if !nominal.repr.transparent {
                continue;
            }
            // Concrete layouts are checked during lowering. Type listings
            // stop earlier, so check their transparent declarations here too.
            let required = if typed.types.has_parameters(nominal.ty) {
                nominal.projected_fields
            } else {
                self.listing.types
            };
            if !required {
                continue;
            }
            let fields = nominal.variants.clone().flat_map(|variant| {
                typed
                    .aggregates
                    .fields(&typed.aggregates.variants[variant as usize])
            });
            let mut found = false;
            for field in fields {
                // An unsized tail contributes storage even when its prefix
                // has size zero and byte alignment.
                if typed.types.sized(field.ty) && !typed.types.has_parameters(field.ty) {
                    work.prepare(
                        &typed.aggregates,
                        &typed.types,
                        &[],
                        self.graph,
                        typed.types.shapes.len(),
                    )?;
                    let layouts = &mut work.layouts;
                    work.order.visit(
                        &typed.types,
                        &typed.aggregates,
                        field.ty,
                        |ty| layouts.complete(&typed.types, &typed.aggregates, self.graph, ty),
                        self.graph,
                    )?;
                    if work
                        .layouts
                        .field_layout(&typed.types, field.ty)
                        .is_some_and(|layout| layout.size == 0 && layout.align() == 1)
                    {
                        continue;
                    }
                }
                if found {
                    return Err(self.error(
                        nominal.source,
                        "transparent aggregate has more than one nontrivial field",
                    ));
                }
                found = true;
            }
        }
        Ok(())
    }

    pub(super) fn complete_aggregate_properties(
        &mut self,
        retain_order: bool,
        defer_projected_derives: bool,
    ) -> Result<()> {
        let TypedCrate {
            types,
            aggregates,
            layout_order,
            ..
        } = &mut self.typed;
        if aggregates.nominals.is_empty() {
            return Ok(());
        }
        let mut work = DependencyOrder {
            states: vec![0; types.shapes.len()],
            ..DependencyOrder::default()
        };
        let mut postorder = Vec::new();
        for nominal in &aggregates.nominals {
            work.visit(
                types,
                aggregates,
                nominal.ty,
                |ty| {
                    postorder.push(ty);
                    Ok(())
                },
                self.graph,
            )?;
        }

        let mut unsized_nominal = false;
        let mut copy_or_clone_nominal = false;
        let mut drop_nominal = false;
        for &ty in &postorder {
            match types.get(ty) {
                Shape::Aggregate(..) => {
                    complete_nominal_properties(
                        types,
                        aggregates,
                        self.graph,
                        ty,
                        defer_projected_derives,
                    )?;
                    unsized_nominal |= !types.sized(ty);
                    copy_or_clone_nominal |= types.is_copy(ty) || types.is_clone(ty);
                    drop_nominal |= types.needs_drop(ty);
                }
                Shape::Array(..)
                | Shape::DependentArray(..)
                | Shape::Tuple(_)
                | Shape::Pattern(..) => types.refresh_properties(ty),
                _ => {}
            }
        }
        if unsized_nominal || copy_or_clone_nominal || drop_nominal || self.flow.regions {
            // All nonnominal canonical nodes follow their direct children.
            for index in 0..types.shapes.len() {
                let ty = TypeId::new(index);
                match types.get(ty) {
                    Shape::Aggregate(_, _, regions, store::List::EMPTY)
                        if regions != store::List::EMPTY =>
                    {
                        types.refresh_properties(ty);
                    }
                    Shape::Aggregate(..) => {}
                    _ => types.refresh_properties(ty),
                }
            }
        }
        if retain_order {
            *layout_order = postorder;
        }
        Ok(())
    }

    pub(super) fn validate_completed_sizes(&mut self) -> Result<()> {
        if self.typed.aggregates.nominals.is_empty() {
            return Ok(());
        }
        self.validate_packed_alignment()?;
        if self.for_lowir && self.typed.types.has_generic_aggregates() {
            self.validate_field_arguments_sized()?;
        }
        if self.for_lowir
            && self
                .graph
                .role(crate::names::source_bindings::Role::Copy)
                .is_none()
        {
            self.validate_union_fields()?;
        }
        for index in 0..self.typed.functions.len() {
            let Function {
                signature,
                source,
                def,
                ..
            } = self.typed.functions[index];
            let types = &self.typed.types;
            let formed = types.well_formed(signature);
            if formed && self.declaration_signature_storage(def, signature) {
                continue;
            }
            if (types.has_parameters(signature) || types.has_regions(signature))
                && self.trait_signature_sized(def, source, signature, true)?
            {
                continue;
            }
            let message = if formed {
                "function parameters and result must be sized"
            } else {
                "function signature contains an ill-formed type"
            };
            return Err(self.error(source, message));
        }
        for initializer in &self.typed.initializers {
            let ty = initializer.ty;
            if !self.typed.types.well_formed(ty) || !self.typed.types.sized(ty) {
                return Err(self.error(
                    initializer.source,
                    "constant and static types must be well-formed and sized",
                ));
            }
        }
        Ok(())
    }

    fn validate_packed_alignment(&self) -> Result<()> {
        let aggregates = &self.typed.aggregates;
        let types = &self.typed.types;
        let nominals = &aggregates.nominals;
        if !nominals.iter().any(|nominal| nominal.repr.packed != 0)
            || !nominals
                .iter()
                .any(|nominal| !nominal.is_enum && nominal.repr.align != 0)
        {
            return Ok(());
        }
        let mut state = vec![0u8; nominals.len()];
        let mut stack: Vec<(u32, u32)> = Vec::new();
        for (root_index, nominal) in nominals.iter().enumerate() {
            if nominal.repr.packed == 0 || nominal.is_enum {
                continue;
            }
            if matches!(types.get(nominal.ty), Shape::Aggregate(def, ..) if self.graph.def(def).site.is_none())
            {
                continue;
            }
            let root = u32::try_from(root_index)?;
            for variant in aggregates.variants(root) {
                for field in variant.fields.as_usize() {
                    let Shape::Aggregate(_, child, ..) = types.get(aggregates.fields[field].ty)
                    else {
                        continue;
                    };
                    if packed_child_aligned(types, aggregates, child, &mut state, &mut stack) {
                        return Err(self.error(
                            nominal.source,
                            "packed aggregate transitively contains an explicitly aligned type",
                        ));
                    }
                }
            }
        }
        Ok(())
    }

    fn validate_field_arguments_sized(&mut self) -> Result<()> {
        use super::declarations::generics::{Argument, NominalApplications};
        use super::regions::{Capability, Predicate};
        let mut applications = NominalApplications::default();
        let mut unverified = Vec::new();
        let mut proof_state = None;
        for index in 0..self.typed.aggregates.nominals.len() {
            unverified.clear();
            {
                let types = &self.typed.types;
                let aggregates = &self.typed.aggregates;
                let nominal = &aggregates.nominals[index];
                let Shape::Aggregate(owner, ..) = types.get(nominal.ty) else {
                    unreachable!()
                };
                let assumptions = self.owner_predicates(owner);
                let assumed = |needed| {
                    assumptions.iter().any(|(_, premise)| {
                        matches!(premise, Predicate::Capability(ty, cap, _) if *ty == needed && cap.implies(Capability::Sized))
                    })
                };
                for variant_index in nominal.variants.clone() {
                    let variant = &aggregates.variants[variant_index as usize];
                    for field in variant.fields.clone() {
                        let ty = aggregates.fields[field as usize].ty;
                        applications.start([ty]);
                        while let Some((application, scope)) = applications.next(types) {
                            let Shape::Aggregate(def, _, _, arguments) = types.get(application)
                            else {
                                unreachable!()
                            };
                            if scope != 0 {
                                continue;
                            }
                            for (slot, argument) in
                                self.generics.range(def).zip(types.arguments.get(arguments))
                            {
                                // An argument such as `[T::Out; N]` is sized but
                                // is well-formed only under the owner's bounds.
                                let sized = self.generics.parameters[slot].sized;
                                if let Argument::Type(argument) = *argument
                                    && let Some(ty) = argument.concrete()
                                    && (!types.well_formed(ty) || sized && !types.sized(ty))
                                    && !self.typed.storage_formation([(ty, sized)], assumed)
                                {
                                    unverified.push((variant_index, field, ty, sized));
                                }
                            }
                        }
                    }
                }
            }
            if !unverified.is_empty() {
                self.verify_projected_field_arguments(index, &unverified, &mut proof_state)?;
            }
        }
        Ok(())
    }

    fn verify_projected_field_arguments(
        &mut self,
        nominal_index: usize,
        unverified: &[(u32, u32, TypeId, bool)],
        proof_state: &mut Option<Box<FieldArgumentProof>>,
    ) -> Result<()> {
        use super::regions::{Capability, Predicate};
        let (nominal_ty, source) = {
            let nominal = &self.typed.aggregates.nominals[nominal_index];
            (nominal.ty, nominal.source)
        };
        let Shape::Aggregate(owner, _, lifetimes, _) = self.typed.types.get(nominal_ty) else {
            unreachable!()
        };
        if self.typed.traits.results.is_none() {
            let (variant_index, field, ..) = unverified[0];
            let variant = &self.typed.aggregates.variants[variant_index as usize];
            let field = field_site(self.graph, field, variant);
            return Err(self.error(field, "nominal type argument must be sized"));
        }
        let binders = u32::try_from(self.typed.types.region_lists.get(lifetimes).len())?;
        let state = proof_state.get_or_insert_with(Box::default);
        state.assumptions.clear();
        state.assumptions.extend(self, owner, source)?;
        for &(variant_index, field, ty, sized) in unverified {
            let site = field_site(
                self.graph,
                field,
                &self.typed.aggregates.variants[variant_index as usize],
            );
            let normalized = if self.typed.types.contains_projection(ty) {
                state.proof.start(binders, 0, &[]);
                state
                    .proof
                    .well_formed(&self.typed, nominal_ty, true, source);
                for &(premise_site, premise) in &state.assumptions.implied {
                    state
                        .proof
                        .predicate(&self.typed, premise, true, premise_site);
                }
                let witness_base = state.proof.declaration_witness_base();
                let candidate = state.solver.normalize_declaration_field_type(
                    self,
                    site,
                    &state.assumptions,
                    ty,
                    &mut state.proof,
                )?;
                if !state.solver.has_region_evidence(witness_base)
                    || state.proof.outlives_satisfiable(self.graph, site)?
                {
                    candidate
                } else {
                    ty
                }
            } else {
                ty
            };
            let types = &self.typed.types;
            let assumed = |needed| {
                state.assumptions.implied.iter().any(|(_, premise)| {
                    matches!(premise, Predicate::Capability(p, cap, _) if *p == needed && cap.implies(Capability::Sized))
                })
            };
            if (!types.well_formed(normalized) || sized && !types.sized(normalized))
                && !self.typed.storage_formation([(normalized, sized)], assumed)
            {
                return Err(self.error(site, "nominal type argument must be sized"));
            }
        }
        Ok(())
    }

    pub(super) fn validate_union_fields(&mut self) -> Result<()> {
        use super::declarations::traits::{Application, Assumptions, TraitProof};
        use super::regions::{Capability, Predicate};
        use super::terms::Terms;
        let source_copy = self.graph.role(crate::names::source_bindings::Role::Copy);
        let mut pending = Vec::new();
        let mut accepted = crate::fasthash::HashSet::default();
        let mut copy = crate::fasthash::HashSet::default();
        let mut assumptions = None::<Box<Assumptions>>;
        let mut source_proof = None;
        for index in 0..self.typed.aggregates.nominals.len() {
            let nominal = &self.typed.aggregates.nominals[index];
            if !nominal.is_union {
                continue;
            }
            let (owner, source, variant) = (nominal.ty, nominal.source, nominal.variants.start);
            let Shape::Aggregate(def, ..) = self.typed.types.get(owner) else {
                unreachable!()
            };
            accepted.clear();
            copy.clear();
            if let Some(assumptions) = &mut assumptions {
                assumptions.clear();
            }
            let mut needs_assumptions = !self.owner_predicates(def).is_empty();
            for field in self.typed.aggregates.variants[variant as usize]
                .fields
                .clone()
            {
                pending.push((self.typed.aggregates.field_type(owner, field), false));
                while let Some((ty, require_copy)) = pending.pop() {
                    let shape = self.typed.types.get(ty);
                    let aggregates = &self.typed.aggregates;
                    if self.typed.types.is_copy(ty)
                        || !require_copy
                            && (matches!(shape, Shape::Reference(..))
                                || matches!(shape, Shape::Aggregate(_, id, ..)
                                if aggregates.manually_drop_nominal.is_some_and(|md| md.get() == id + 1)))
                    {
                        continue;
                    }
                    if needs_assumptions {
                        let assumptions = assumptions.get_or_insert_with(Box::default);
                        assumptions.extend(self, def, source)?;
                        copy.extend(assumptions.implied.iter().filter_map(|&(_, predicate)| {
                            match predicate {
                                Predicate::Capability(ty, Capability::Copy, _) => Some(ty),
                                _ => None,
                            }
                        }));
                        needs_assumptions = false;
                    }
                    if copy.contains(&ty) || !accepted.insert((ty, require_copy)) {
                        continue;
                    }
                    match shape {
                        Shape::Array(child, _) | Shape::DependentArray(child, _) => {
                            pending.push((child, require_copy));
                        }
                        Shape::Tuple(list) => {
                            pending.extend(
                                self.typed
                                    .types
                                    .lists
                                    .get(list)
                                    .iter()
                                    .map(|&ty| (ty, require_copy)),
                            );
                        }
                        _ => {
                            let typed = &self.typed;
                            if let Some(inputs) = typed.aggregates.copy_inputs(&typed.types, ty) {
                                pending.extend(inputs.map(|ty| (ty, true)));
                                continue;
                            }
                            if let Some(definition) = source_copy {
                                let (solver, terms, proof) =
                                    source_proof.get_or_insert_with(|| {
                                        (
                                            TraitProof::default(),
                                            Terms::default(),
                                            super::regions::Proof::default(),
                                        )
                                    });
                                let assumptions = assumptions.get_or_insert_with(Box::default);
                                let universals =
                                    self.typed.contracts.arities.get(&def).copied().unwrap_or(0);
                                proof.start(universals, 0, &[]);
                                for &(site, premise) in &assumptions.implied {
                                    proof.predicate(&self.typed, premise, true, site);
                                }
                                let goal = Application {
                                    definition,
                                    subject: ty,
                                    lifetimes: store::List::EMPTY,
                                    arguments: store::List::EMPTY,
                                };
                                if solver.prove_application(
                                    self,
                                    source,
                                    terms,
                                    assumptions,
                                    goal,
                                    proof,
                                )? {
                                    proof.prove_capabilities(
                                        &self.typed,
                                        self.graph,
                                        source,
                                        [],
                                    )?;
                                    proof.check(self.graph, source)?;
                                    continue;
                                }
                            }
                            return Err(self.error(
                                field_site(self.graph, field, &self.typed.aggregates.variants[variant as usize]),
                                "union fields require Copy, references, ManuallyDrop, or allowed tuples and arrays",
                            ));
                        }
                    }
                }
            }
        }
        Ok(())
    }
}

pub(super) fn complete_nominal_properties(
    types: &mut Types,
    aggregates: &Aggregates,
    graph: &Graph,
    ty: TypeId,
    defer_projected_derives: bool,
) -> Result<()> {
    use super::declarations::generics::Argument;
    let Shape::Aggregate(_, id, _, arguments) = types.get(ty) else {
        types.refresh_properties(ty);
        return Ok(());
    };
    let nominal = &aggregates.nominals[id as usize];
    if nominal.repr.simd {
        simd::lanes(types, aggregates, graph, ty, id)?;
    }
    let ordinary = arguments == store::List::EMPTY;
    let derives = nominal.derives.copy || nominal.derives.clone;
    let mut sized = true;
    let (mut copy, mut clone) = (true, true);
    let mut needs_drop = aggregates.destructors.contains_key(&id);
    let drops_fields = !nominal.is_union
        && aggregates
            .manually_drop_nominal
            .is_none_or(|owner| owner.get() != id + 1);
    let open = ty != nominal.ty && types.has_parameters(ty);
    let open_application = open && graph.has_source_sysroot();
    let mut foreign_tail = false;
    let mut requirements = Vec::new();
    for variant in aggregates.variants(id) {
        for index in variant.fields.clone() {
            let field = aggregates.field_type(ty, index);
            let mut field_sized = types.sized(field);
            if open_application
                && !field_sized
                && types.has_parameters(field)
                && types.sized(aggregates.fields[index as usize].ty)
            {
                // The declaration gives the storage of a well-formed application.
                // Its required argument capabilities are checked in the use scope.
                types.scoped_storage_requirements = true;
                field_sized = true;
            }
            let deferred = defer_projected_derives && aggregates.has_projected_fields;
            let mut ill_formed = !types.well_formed(field);
            if ill_formed
                && open
                && types.has_parameters(field)
                && types.well_formed(aggregates.fields[index as usize].ty)
                && types.formation_sized_requirements(field, &mut requirements)
            {
                // The declared field is well-formed, so the arguments make
                // the instance ill-formed only through elements of unknown
                // size. Assumptions of the scope that writes the application
                // supply their sizedness; it checks them as requirements of
                // the nominal's arguments.
                types.scoped_storage_requirements = true;
                ill_formed = false;
            }
            requirements.clear();
            if ill_formed
                || !field_sized
                    && (nominal.is_enum || nominal.is_union || index + 1 != variant.fields.end)
            {
                if !deferred {
                    let message = if ill_formed {
                        "a field's type must be well-formed"
                    } else {
                        "only a struct's final field may be unsized"
                    };
                    return Err(field_error(
                        graph,
                        types,
                        (ty, field),
                        (index, variant),
                        message,
                    ));
                }
                types.defer_storage_validation = true;
            }
            if nominal.repr.packed != 0
                && !field_sized
                && packed_tail_can_drop(types, aggregates, field)
            {
                if !deferred {
                    return Err(field_error(
                        graph,
                        types,
                        (ty, field),
                        (index, variant),
                        "an unsized packed tail must not need destruction",
                    ));
                }
                types.defer_storage_validation = true;
            }
            copy &= types.is_copy(field);
            clone &= types.is_clone(field);
            needs_drop |= drops_fields && types.needs_drop(field);
            if derives
                && (ordinary || (ty == nominal.ty && !types.has_parameters(field)))
                && !(defer_projected_derives && types.contains_projection(field))
            {
                if nominal.derives.copy && !types.is_copy(field) {
                    return Err(graph.type_diagnostic(
                        nominal.source,
                        "derived Copy requires every field to implement Copy",
                    ));
                }
                if nominal.derives.clone && !types.is_clone(field) {
                    return Err(graph.type_diagnostic(
                        nominal.source,
                        "derived Clone requires every field to implement Clone",
                    ));
                }
                if nominal.derives.clone && nominal.repr.packed != 0 && !types.is_copy(field) {
                    return Err(graph.type_diagnostic(
                        nominal.source,
                        "derived Clone on a packed struct requires Copy fields",
                    ));
                }
            }
            sized = field_sized;
            foreign_tail = !field_sized && types.foreign_tail(field);
        }
    }
    // Cloning a shared cursor copies its remaining slice reference.
    if derives
        && aggregates
            .slice_iter_nominal
            .is_none_or(|owner| owner.get() != id + 1)
    {
        for arg in types.arguments.get(arguments) {
            if let Argument::Type(arg) = arg {
                let arg = arg.resolved_type()?;
                copy &= types.is_copy(arg);
                clone &= types.is_clone(arg);
            }
        }
    }
    types.set_aggregate_properties(
        ty,
        (sized, foreign_tail),
        nominal.derives.copy && copy,
        nominal.derives.clone && clone,
        needs_drop,
    );
    Ok(())
}

/// A storage rule that a field of the application `owner` breaks. An
/// imported declaration has no local syntax, so the message then names the
/// application, the field and its instantiated type.
fn field_error(
    graph: &Graph,
    types: &Types,
    (owner, field): (TypeId, TypeId),
    (index, variant): (u32, &super::aggregates::Variant),
    message: &str,
) -> ExpansionError {
    use super::attributes::describe_type;
    let local = match types.get(owner) {
        Shape::Aggregate(def, ..) => graph.def(def).site.is_some(),
        _ => true,
    };
    if local {
        return graph.type_diagnostic(field_site(graph, index, variant), message);
    }
    graph.type_diagnostic(
        variant.source,
        format!(
            "{message}: field {} of imported `{}` has type `{}`",
            index - variant.fields.start,
            describe_type(graph, types, owner),
            describe_type(graph, types, field),
        ),
    )
}

fn field_site(graph: &Graph, field: u32, variant: &super::aggregates::Variant) -> Site {
    let source = variant.source;
    let arena = &graph.modules.file(source.file).arena;
    let children = match graph.syntax(source) {
        Syntax::Item(item, _) => match arena.items.records[item.0 as usize].kind {
            crate::syntax::items::ItemKind::Struct(_, children)
            | crate::syntax::items::ItemKind::Union(children) => children,
            _ => return source,
        },
        Syntax::Variant(id) => arena.items.variants[id as usize].fields,
        _ => return source,
    };
    arena
        .children(children)
        .filter_map(|node| graph.unwrapped(source.child(node)))
        .nth((field - variant.fields.start) as usize)
        .unwrap_or(source)
}

fn packed_tail_can_drop(types: &Types, aggregates: &Aggregates, mut field: TypeId) -> bool {
    for _ in 0..128 {
        if types.needs_drop(field) {
            return true;
        }
        match types.get(field) {
            Shape::Aggregate(_, id, ..) => {
                let nominal = &aggregates.nominals[id as usize];
                if nominal.is_union
                    || aggregates
                        .manually_drop_nominal
                        .is_some_and(|owner| owner.get() == id + 1)
                {
                    return false;
                }
                let Some(tail) = aggregates.struct_tail(id) else {
                    return false;
                };
                field = aggregates.field_type(field, tail);
            }
            Shape::Tuple(fields) => {
                let Some(&tail) = types.lists.get(fields).last() else {
                    return false;
                };
                field = tail;
            }
            Shape::Slice(element) => {
                return types.needs_drop(element)
                    || types.has_parameters(element) && !types.is_copy(element);
            }
            Shape::Primitive(Primitive::Str) => return false,
            _ => return true,
        }
    }
    true
}

/// Exact layout for types selected by packed guard bindings. The executable
/// already has these layouts. Inspection only requests one on a packed path.
#[derive(Default)]
pub(super) struct GuardLayouts<'a> {
    pub(super) ready: Option<&'a Layouts>,
    layouts: Layouts,
    order: DependencyOrder,
}

impl GuardLayouts<'_> {
    pub(super) fn alignment(
        &mut self,
        graph: &Graph,
        types: &Types,
        aggregates: &Aggregates,
        ty: TypeId,
    ) -> Result<u32> {
        let ty = match types.get(ty) {
            Shape::Primitive(Primitive::Str) => return Ok(1),
            Shape::Slice(element) => element,
            _ => ty,
        };
        if let Some(layout) = self.ready.and_then(|layouts| layouts.get(ty)) {
            return Ok(layout.align());
        }
        if self.order.states.is_empty() {
            self.order.states.resize(types.shapes.len(), 0);
            self.layouts.entries.resize(types.shapes.len(), None);
            self.layouts
                .field_offsets
                .resize(aggregates.fields.len(), 0);
        }
        let layouts = &mut self.layouts;
        self.order.visit(
            types,
            aggregates,
            ty,
            |child| layouts.complete(types, aggregates, graph, child),
            graph,
        )?;
        Ok(layouts.get(ty).map_or(1, Layout::align))
    }
}

impl LayoutWork {
    fn reserve(&mut self, aggregates: &Aggregates, count: usize) {
        self.layouts.entries.resize(count, None);
        self.order.states.resize(count, 0);
        self.layouts
            .field_offsets
            .resize(aggregates.fields.len(), 0);
    }

    fn prepare(
        &mut self,
        aggregates: &Aggregates,
        types: &Types,
        declaration_order: &[TypeId],
        graph: &Graph,
        count: usize,
    ) -> Result<()> {
        self.reserve(aggregates, count);
        // Layout queries can trigger lazy metadata imports. Visit the new
        // declaration suffix so cleanup can use a nominal's canonical type.
        let start = if self.declarations <= declaration_order.len() {
            self.declarations
        } else {
            0
        };
        for &ty in &declaration_order[start..] {
            if self.order.completed(ty) {
                continue;
            }
            if count == types.shapes.len() && Self::selected_storage(types, aggregates, graph, ty) {
                let layouts = &mut self.layouts;
                self.order.visit(
                    types,
                    aggregates,
                    ty,
                    |ty| layouts.complete(types, aggregates, graph, ty),
                    graph,
                )?;
            } else {
                self.layouts.complete(types, aggregates, graph, ty)?;
                self.order.states[ty.index()] = DONE;
            }
        }
        self.declarations = declaration_order.len();
        Ok(())
    }

    /// Import or instance selection can resolve a new storage dependency
    /// after the declaration order was recorded, so such a declaration
    /// visits its fields before its own layout.
    fn selected_storage(types: &Types, aggregates: &Aggregates, graph: &Graph, ty: TypeId) -> bool {
        graph.has_source_sysroot() && graph.metadata.is_some()
            || matches!(types.get(ty), Shape::Aggregate(_, nominal, ..)
                if aggregates.nominals[nominal as usize].projected_fields)
            || matches!(types.get(ty), Shape::Opaque(..))
    }

    pub(super) fn prepare_roots(
        &mut self,
        crate_data: &TypedCrate,
        graph: &Graph,
        roots: impl Iterator<Item = TypeId>,
    ) -> Result<()> {
        let types = &crate_data.types;
        let aggregates = &crate_data.aggregates;
        // A storage query may run before unrelated declaration layouts are
        // ready. Visit just the roots and their by-value dependencies.
        self.reserve(aggregates, types.shapes.len());
        let layouts = &mut self.layouts;
        for ty in roots {
            self.order.visit(
                types,
                aggregates,
                ty,
                |ty| layouts.complete(types, aggregates, graph, ty),
                graph,
            )?;
        }
        Ok(())
    }

    pub(super) fn prepare_instance_destruction(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        roots: impl Iterator<Item = TypeId>,
    ) -> Result<()> {
        let mut pending = Vec::new();
        let roots = roots.filter(|&ty| checker.typed.types.storage_needs_drop(ty));
        self.visit_destruction_roots(&checker.typed, checker.graph, roots, |payload| {
            pending.push((payload, 0));
        })?;
        while let Some((payload, depth)) = pending.pop() {
            if depth == 128 {
                return Err(
                    checker.error(source, "aggregate field substitution work budget exhausted")
                );
            }
            // A concrete Box payload can be interned while specializing a
            // field, outside the by-value application walk. Its initial
            // no-drop bit is provisional until its fields are complete.
            let types = &checker.typed.types;
            let element = match types.get(payload) {
                Shape::Slice(element) => element,
                _ => payload,
            };
            checker.with_demanded_storage(|checker| {
                checker.require_storage_properties(source, element)
            })?;
            if payload != element {
                checker.typed.types.refresh_properties(payload);
            }
            if checker.typed.types.storage_needs_drop(payload) {
                self.visit_destruction_roots(
                    &checker.typed,
                    checker.graph,
                    std::iter::once(payload),
                    |child| pending.push((child, depth + 1)),
                )?;
            }
        }
        Ok(())
    }

    pub(super) fn prepare_destruction_roots(
        &mut self,
        crate_data: &TypedCrate,
        graph: &Graph,
        roots: impl Iterator<Item = TypeId>,
    ) -> Result<()> {
        self.visit_destruction_roots(crate_data, graph, roots, |_| {})
    }

    fn visit_destruction_roots(
        &mut self,
        crate_data: &TypedCrate,
        graph: &Graph,
        roots: impl Iterator<Item = TypeId>,
        mut deferred: impl FnMut(TypeId),
    ) -> Result<()> {
        let types = &crate_data.types;
        let aggregates = &crate_data.aggregates;
        self.reserve(aggregates, types.shapes.len());
        let layouts = &mut self.layouts;
        for root in roots {
            self.drop_pending.push(root);
            while let Some(ty) = self.drop_pending.pop() {
                if self.order.states[ty.index()] == DROP_VISITED {
                    continue;
                }
                self.order.visit(
                    types,
                    aggregates,
                    ty,
                    |ty| layouts.complete(types, aggregates, graph, ty),
                    graph,
                )?;
                self.order.states[ty.index()] = DROP_VISITED;
                let owner = aggregates.destruction_type(types, ty);
                if owner != ty {
                    // Recipes keep a separate canonical owner for all lifetime applications.
                    self.drop_pending.push(owner);
                }
                if let Some((_, payload)) = aggregates.box_storage(types, ty) {
                    // Allocation contents need their own layout. Following
                    // the edge inside the physical layout walk would make
                    // recursive owning types appear infinitely sized.
                    if types.storage_needs_drop(payload) {
                        self.drop_pending.push(payload);
                    } else if !types.has_parameters(payload)
                        && matches!(
                            types.get(payload),
                            Shape::Aggregate(..)
                                | Shape::Array(..)
                                | Shape::Slice(_)
                                | Shape::Tuple(_)
                        )
                    {
                        deferred(payload);
                    }
                }
                if !aggregates.is_union(types, ty) {
                    self.drop_pending.extend(
                        (0..)
                            .map_while(|i| dependency(types, aggregates, ty, i))
                            .filter(|&child| types.storage_needs_drop(child)),
                    );
                }
            }
        }
        Ok(())
    }

    pub(super) fn executable(
        self,
        typed: &TypedCrate,
        graph: &Graph,
        count: usize,
    ) -> Result<Layouts> {
        let wide_references = typed.types.shapes.iter().any(
            |shape| matches!(*shape, Shape::Reference(_, _, pointee) | Shape::Pointer(_, pointee) if !typed.types.thin_pointee(pointee)),
        );
        let data = typed.data.is_some() || !typed.imported_value_graphs.is_empty();
        if !typed.types.has_aggregate_storage()
            && !wide_references
            && !data
            && typed.types.opaque_storage.is_none()
            && typed.types.frame_storage.is_none()
        {
            return Ok(self.layouts);
        }
        self.query(
            &typed.types,
            &typed.aggregates,
            &typed.layout_order,
            graph,
            count,
            |ty, shape| match shape {
                Shape::Aggregate(..)
                | Shape::Tuple(_)
                | Shape::Array(..)
                | Shape::Pattern(..)
                | Shape::Opaque(..)
                | Shape::Generator(..)
                | Shape::Coroutine(..)
                | Shape::Closure(..) => Some(ty),
                Shape::Projection(..) if typed.types.revealed(ty).is_some() => Some(ty),
                Shape::Future(..) if typed.types.frame_storage(ty).is_some() => Some(ty),
                // Indexing needs the slice's element layout. Coercions can
                // introduce an element type that has no corresponding array.
                Shape::Slice(element) => Some(element),
                Shape::Reference(_, _, pointee) | Shape::Pointer(_, pointee)
                    if data || !typed.types.thin_pointee(pointee) =>
                {
                    Some(ty)
                }
                Shape::Primitive(primitive)
                    if (wide_references || data) && primitive != Primitive::Str =>
                {
                    Some(ty)
                }
                Shape::Item(..) | Shape::Function { .. } | Shape::Never if data => Some(ty),
                _ => None,
            },
        )
    }

    fn query(
        mut self,
        types: &Types,
        aggregates: &Aggregates,
        declaration_order: &[TypeId],
        graph: &Graph,
        count: usize,
        demand: impl Fn(TypeId, Shape<TypeId>) -> Option<TypeId>,
    ) -> Result<Layouts> {
        // Layout pointer widths depend only on completed sizedness, so
        // recursive pointers never introduce a storage edge.
        // Instance selection can reveal opaque storage or complete imported
        // declarations beyond the diagnostic demand prefix. After a failed
        // instance pass that prefix stops at the templates, while a
        // declaration's selected field storage can lie beyond it.
        let storage_count = if types.opaque_storage.is_some()
            || count < types.shapes.len()
                && declaration_order.iter().any(|&ty| {
                    ty.index() >= count || Self::selected_storage(types, aggregates, graph, ty)
                }) {
            types.shapes.len()
        } else {
            count
        };
        self.clear_uncomputed_states();
        self.prepare(aggregates, types, declaration_order, graph, storage_count)?;
        let layouts = &mut self.layouts;
        let mut incomplete = crate::fasthash::HashSet::default();
        let source_projections = graph.has_source_sysroot() && types.has_projection_members();
        let deferred_frames =
            crate::names::metadata::MetadataCapabilities::from_options(&graph.source_options)
                .resumable_bodies
                && graph.has_source_sysroot();
        for (index, &shape) in types.shapes[..count].iter().enumerate() {
            let Some(ty) = demand(TypeId::new(index), shape) else {
                continue;
            };
            if self.order.completed(ty)
                || types.storage_has_parameters(ty)
                || !types.well_formed(ty)
                || matches!(types.get(ty), Shape::Aggregate(_, _, _, args) if args != store::List::EMPTY && !aggregates.has_applied_fields(ty))
            {
                continue;
            }
            self.order.visit(
                types,
                aggregates,
                ty,
                |ty| {
                    if (source_projections || deferred_frames)
                        && Self::unresolved_storage(
                            types,
                            aggregates,
                            ty,
                            deferred_frames,
                            &mut incomplete,
                        )
                    {
                        return Ok(());
                    }
                    layouts.complete(types, aggregates, graph, ty)
                },
                graph,
            )?;
        }
        Ok(self.layouts)
    }

    fn clear_uncomputed_states(&mut self) {
        for (index, state) in self.order.states.iter_mut().enumerate() {
            if matches!(*state, DONE | DROP_VISITED) {
                let ty = TypeId::new(index);
                if self.layouts.get(ty).is_none() && self.layouts.unsized_alignment(ty).is_none() {
                    *state = 0;
                }
            }
        }
    }

    fn unresolved_storage(
        types: &Types,
        aggregates: &Aggregates,
        ty: TypeId,
        deferred_frames: bool,
        incomplete: &mut crate::fasthash::HashSet<TypeId>,
    ) -> bool {
        // Speculative applications can outlive the trait probe that created
        // them. An application may have a field row without having solved
        // every field yet. Follow the physical edges rather than assuming
        // the owner's concrete arguments make those fields concrete.
        let unresolved = matches!(types.get(ty), Shape::Projection(..)) && types.revealed(ty).is_none()
            // A portable resume body may mention a generic child frame or opaque
            // return type whose layout is first demanded by an executable consumer.
            || deferred_frames
                && match types.get(ty) {
                    Shape::Future(..) | Shape::Generator(..) | Shape::Coroutine(..) => {
                        types.revealed(ty).is_none() && types.frame_storage(ty).is_none()
                    }
                    Shape::Opaque(..) => types.revealed(ty).is_none(),
                    _ => false,
                }
            || (0..)
                .map_while(|index| dependency(types, aggregates, ty, index))
                .any(|child| {
                    incomplete.contains(&child) || types.storage_has_parameters(child)
                });
        if unresolved {
            incomplete.insert(ty);
        }
        unresolved
    }
}

impl Layouts {
    pub(super) fn nonnull_pointer(&self, types: &Types, ty: TypeId) -> bool {
        let ty = types.revealed(ty).unwrap_or(ty);
        match types.get(ty) {
            Shape::Reference(_, _, target) => types.sized(target),
            Shape::Function { .. } => true,
            _ => {
                !self.nullable.contains_key(&ty)
                    && self.transparent_pointers.contains_key(&ty)
                    && matches!(
                        self.carriers.get(&ty),
                        Some(nullable::Niche::Single(carrier))
                            if carrier.offset == 0 && carrier.invalid() == 0
                                && matches!(
                                    types.get(carrier.base),
                                    Shape::Pointer(..)
                                        | Shape::Reference(..)
                                        | Shape::Function { .. }
                                )
                    )
            }
        }
    }

    pub(super) fn dynamic_layout(&self, ty: TypeId) -> Option<&DynamicLayout> {
        self.dynamic.as_ref()?.get(&ty)
    }

    pub(super) fn prepare_dynamic_layout(
        &mut self,
        typed: &TypedCrate,
        root: TypeId,
    ) -> Option<&DynamicLayout> {
        if self.dynamic_layout(root).is_none() {
            let plan = self.derive_dynamic_layout(&typed.types, &typed.aggregates, root)?;
            self.dynamic
                .get_or_insert_with(Box::default)
                .insert(root, plan);
        }
        self.dynamic_layout(root)
    }

    fn derive_dynamic_layout(
        &self,
        types: &Types,
        aggregates: &Aggregates,
        mut ty: TypeId,
    ) -> Option<DynamicLayout> {
        let mut prefixes = Vec::new();
        let tail = loop {
            let (next, offset, pack) = match types.get(ty) {
                Shape::Primitive(Primitive::Str) => break DynamicTail::Sequence(Layout::scalar(1)),
                Shape::Slice(element) => break DynamicTail::Sequence(self.get(element)?),
                Shape::Object(..) => break DynamicTail::Object,
                Shape::Tuple(fields) => {
                    let fields = types.lists.get(fields);
                    (
                        *fields.last()?,
                        self.tuple_offset(ty, u32::try_from(fields.len() - 1).ok()?),
                        0,
                    )
                }
                Shape::Aggregate(_, nominal, ..) => {
                    let field = aggregates.struct_tail(nominal)?;
                    (
                        aggregates.field_type(ty, field),
                        self.field_offset(ty, field),
                        aggregates.nominals[nominal as usize].repr.packed,
                    )
                }
                _ => return None,
            };
            prefixes.push(DynamicPrefix {
                offset: self.object_prefix_size(ty, offset),
                align: self.unsized_alignment(ty)?,
                pack: if pack == 0 { u32::MAX } else { pack },
            });
            ty = next;
        };
        Some(DynamicLayout {
            tail,
            prefixes: prefixes.into_boxed_slice(),
        })
    }
    pub(super) fn offset_path(
        &self,
        types: &Types,
        aggregates: &Aggregates,
        mut owner: TypeId,
        steps: &[OffsetStep],
    ) -> Option<u64> {
        use super::field_reflection::FieldIndex;
        let mut offset = 0u64;
        for &step in steps {
            let (index, next) = aggregates.field_at(types, owner, step)?;
            let relative = match index {
                FieldIndex::Nominal(field) => self.field_offset(owner, field),
                FieldIndex::Tuple(index) => self.tuple_offset(owner, index),
            };
            offset = offset.checked_add(relative)?;
            owner = next;
        }
        Some(offset)
    }

    pub(super) fn field_offset(&self, owner: TypeId, field: u32) -> u64 {
        if self
            .get(owner)
            .is_some_and(|layout| layout.flags & ZERO_FIELDS != 0)
        {
            return 0;
        }
        if let Some(&(start, base)) = self.applied_offsets.get(&owner) {
            self.applied_field_offsets[(start + field - base) as usize]
        } else {
            self.field_offsets[field as usize]
        }
    }

    pub(super) fn tuple_offset(&self, ty: TypeId, index: u32) -> u64 {
        let layout = self.get(ty).unwrap_or_else(|| self.unsized_prefixes[&ty]);
        self.tuple_offsets[(layout.tuple_start + index) as usize]
    }

    pub(super) fn sole_variant(&self, ty: TypeId) -> Option<u32> {
        self.sole_variants.as_ref()?.get(&ty).copied()
    }

    pub(super) fn get(&self, ty: TypeId) -> Option<Layout> {
        self.entries.get(ty.index()).copied().flatten()
    }

    pub(super) fn object_concrete(&self, types: &Types, ty: TypeId) -> Option<Layout> {
        self.get(ty).or_else(|| match types.get(ty) {
            Shape::Pointer(_, pointee) | Shape::Reference(_, _, pointee)
                if types.thin_pointee(pointee) =>
            {
                Some(Layout::scalar(POINTER_BYTES))
            }
            Shape::Function { .. } => Some(Layout::scalar(POINTER_BYTES)),
            Shape::Item(..) | Shape::Never => Some(Layout::scalar(0)),
            _ => None,
        })
    }

    pub(super) fn unsized_alignment(&self, ty: TypeId) -> Option<u32> {
        self.unsized_prefixes.get(&ty).map(|layout| layout.align())
    }

    pub(super) fn object_prefix_size(&self, ty: TypeId, offset: u64) -> u64 {
        self.object_prefix_sizes
            .as_ref()
            .and_then(|sizes| sizes.get(&ty))
            .copied()
            .unwrap_or(offset)
    }

    fn record_object_prefix(
        &mut self,
        types: &Types,
        aggregates: &Aggregates,
        owner: TypeId,
        field: TypeId,
        first: u64,
        offset: u64,
    ) {
        if first != offset
            && !types.sized(field)
            && types.has_object_types()
            && matches!(
                aggregates.storage_tail(types, field),
                Some(Shape::Object(..))
            )
        {
            self.object_prefix_sizes
                .get_or_insert_with(Box::default)
                .insert(owner, first);
        }
    }

    fn field_layout(&self, types: &Types, ty: TypeId) -> Option<Layout> {
        self.get(ty).or_else(|| match types.get(ty) {
            Shape::Slice(element) => self.get(element).map(|layout| Layout { size: 0, ..layout }),
            Shape::Primitive(Primitive::Str) | Shape::Object(..) | Shape::Foreign(_) => {
                Some(Layout::scalar(0))
            }
            _ => self.unsized_prefixes.get(&ty).copied(),
        })
    }

    fn complete(
        &mut self,
        types: &Types,
        aggregates: &Aggregates,
        graph: &Graph,
        ty: TypeId,
    ) -> Result<()> {
        if types.storage_has_parameters(ty) {
            return Ok(());
        }
        self.complete_storage(types, aggregates, graph, ty)
    }

    fn complete_storage(
        &mut self,
        types: &Types,
        aggregates: &Aggregates,
        graph: &Graph,
        ty: TypeId,
    ) -> Result<()> {
        let failure = |message| ExpansionError::from(Error::layout(ty.ordinal(), message));
        let layout = match types.get(ty) {
            Shape::Opaque(..)
            | Shape::Projection(..)
            | Shape::Generator(..)
            | Shape::Coroutine(..)
            | Shape::Future(..) => {
                let Some(layout) = types
                    .revealed(ty)
                    .or_else(|| types.frame_storage(ty))
                    .and_then(|hidden| self.get(hidden))
                else {
                    return Ok(());
                };
                layout
            }
            Shape::Primitive(Primitive::Str)
            | Shape::Object(..)
            | Shape::Foreign(_)
            | Shape::Slice(_)
            | Shape::DependentArray(..)
            | Shape::Parameter(..) => return Ok(()),
            Shape::Never => Layout {
                flags: 0,
                ..Layout::scalar(0)
            },
            Shape::Primitive(primitive) => Layout::scalar(primitive_size(primitive)),
            Shape::Pattern(base, constraint) => {
                let Some(layout) = self.get(base) else {
                    return Ok(());
                };
                self.pattern_carrier(types, ty, base, constraint)?;
                layout
            }
            Shape::Function { .. } => Layout::scalar(POINTER_BYTES),
            Shape::Item(..) | Shape::Closure(_, _, _, store::UNIT) => Layout::scalar(0),
            Shape::Closure(_, _, _, env) => {
                self.get(env).ok_or(Missing("closure environment layout"))?
            }
            Shape::Pointer(_, pointee) | Shape::Reference(_, _, pointee) => {
                let reference = matches!(types.get(ty), Shape::Reference(..));
                let wide = !types.thin_pointee(pointee);
                let mut layout = Layout::scalar(POINTER_BYTES);
                if wide {
                    layout.size *= 2;
                }
                if reference {
                    layout.flags |= REFERENCES;
                }
                layout
            }
            Shape::Array(element, length) => {
                let element = self
                    .get(element)
                    .ok_or_else(|| failure("array elements must be sized"))?;
                let length = array_length(length);
                let size = element
                    .size
                    .checked_mul(length)
                    .filter(|&size| size <= OBJECT_LIMIT)
                    .ok_or_else(|| failure("layout exceeds the target object-size limit"))?;
                let mut flags = element.flags & !(SIMD | ZERO_FIELDS);
                if length == 0 {
                    flags |= INHABITED;
                }
                Layout {
                    size,
                    flags,
                    ..element.without_tag()
                }
            }
            Shape::Tuple(list) => {
                let start = u32::try_from(self.tuple_offsets.len())?;
                let fields = types.lists.get(list);
                // Keep the possibly-unsized tail last in both layouts.
                let prefix = if graph.compact_layout() {
                    fields.len().saturating_sub(1)
                } else {
                    0
                };
                let prefix = if prefix > 1 { prefix } else { 0 };
                let mut record = if prefix != 0 {
                    self.tuple_offsets.resize(start as usize + prefix, 0);
                    self.compact_record(
                        types,
                        fields[..prefix].iter().copied(),
                        compact::Offsets::Tuple(start as usize),
                        0,
                    )
                    .map_err(failure)?
                } else {
                    Record::new(0)
                };
                for &field in &fields[prefix..] {
                    let layout = self.field_layout(types, field).ok_or_else(|| {
                        failure("aggregate field layout is outside the supported profile")
                    })?;
                    let first = record.size;
                    let offset = record
                        .field(layout, Repr::default())
                        .ok_or_else(|| failure("layout exceeds the target object-size limit"))?;
                    self.record_object_prefix(types, aggregates, ty, field, first, offset);
                    self.tuple_offsets.push(offset);
                }
                let layout = Layout {
                    tuple_start: start,
                    ..record
                        .layout(0)
                        .ok_or_else(|| failure("layout exceeds the target object-size limit"))?
                };
                if !types.sized(ty) {
                    self.unsized_prefixes.insert(ty, layout);
                    return Ok(());
                }
                if graph.compact_layout() && layout.size > 0 && layout.inhabited() {
                    self.tuple_carrier(types, aggregates, graph, ty, fields, start);
                }
                layout
            }
            Shape::Aggregate(def, index, _, _) => {
                if !types.sized(ty) {
                    let prefix = self.nominal(types, aggregates, graph, ty, index)?;
                    self.unsized_prefixes.insert(ty, prefix);
                    return Ok(());
                }
                if let Some(layout) = self.nullable_enum(types, aggregates, graph, ty, index) {
                    layout
                } else {
                    let layout = self.nominal(types, aggregates, graph, ty, index)?;
                    // A transparent wrapper can still carry a pointer niche
                    // when a zero-sized field makes the payload uninhabited.
                    if (layout.inhabited() || aggregates.nominals[index as usize].repr.transparent)
                        && graph.role(crate::names::source_bindings::Role::UnsafeCell) != Some(def)
                    {
                        self.record_carrier(types, aggregates, ty, index, graph, layout);
                    }
                    layout
                }
            }
        };
        self.entries[ty.index()] = Some(layout);
        Ok(())
    }

    fn nominal(
        &mut self,
        types: &Types,
        aggregates: &Aggregates,
        graph: &Graph,
        ty: TypeId,
        index: u32,
    ) -> Result<Layout> {
        let nominal = &aggregates.nominals[index as usize];
        let variants = aggregates.variants(index);
        let repr = nominal.repr;
        if repr.simd {
            return simd::layout(types, aggregates, graph, ty, index);
        }
        let transparent_pointer_abi = repr.transparent
            && !nominal.is_union
            && matches!(types.get(ty), Shape::Aggregate(def, ..) if graph.source_pointer_abi(def));
        let tag = nominal_tag(
            nominal,
            |variant| aggregates.discriminant(variant),
            || {
                source_scalar_tag(types, aggregates, graph, ty, index, |variant| {
                    aggregates.discriminant(variant)
                })
            },
        );
        let tag_bytes = tag.map_or(0, |kind| kind.width() / 8);
        let overflow = || {
            ExpansionError::from(Error::layout(
                ty.ordinal(),
                "layout exceeds the target object-size limit",
            ))
        };
        let mut result = Layout {
            tag,
            flags: 0,
            ..Layout::scalar(0)
        };
        let field_range = variants
            .first()
            .zip(variants.last())
            .map_or(0..0, |(first, last)| first.fields.start..last.fields.end);
        let (specialized, offset_start) =
            self.nominal_offsets(types, aggregates, ty, nominal, &field_range);
        let compact = graph.compact_layout()
            && !nominal.is_union
            && !repr.c
            && !repr.transparent
            && repr.integer.is_none()
            && repr.packed == 0;
        // A coercion changes only metadata. Pack the same sized prefix
        // on both sides and place the final field at its own alignment,
        // before rounding the size of the complete record.
        let fixed_tail = !nominal.is_enum && (!types.sized(nominal.ty) || !types.sized(ty));
        let mut transparent_pointer = None;
        let mut wide_pointer = false;
        for variant in variants {
            let mut fields = variant.fields.clone();
            let mut record = if compact && fields.len() > 1 + usize::from(fixed_tail) {
                let first = offset_start + (fields.start - field_range.start) as usize;
                let offsets = if specialized {
                    compact::Offsets::Applied(first)
                } else {
                    compact::Offsets::Declared(first)
                };
                let end = fields.end - u32::from(fixed_tail);
                let prefix = (fields.start..end).map(|field| aggregates.field_type(ty, field));
                fields.start = end;
                self.compact_record(types, prefix, offsets, tag_bytes)
                    .map_err(|message| graph.type_diagnostic(nominal.source, message))?
            } else {
                Record::new(if repr.c { 0 } else { tag_bytes })
            };
            for field in fields.as_usize() {
                let field_type = aggregates.field_type(ty, u32::try_from(field)?);
                let item = self.field_layout(types, field_type).ok_or_else(|| {
                    graph.type_diagnostic(
                        nominal.source,
                        "aggregate field layout is outside the supported profile",
                    )
                })?;
                let offset = if nominal.is_union && !repr.transparent {
                    record.size = record.size.max(item.size);
                    let align = if repr.packed == 0 {
                        item.align()
                    } else {
                        item.align().min(repr.packed)
                    };
                    record.align = record.align.max(align);
                    record.flags |= item.flags & REFERENCES;
                    0
                } else if repr.transparent {
                    if item.size != 0 || item.align() != 1 || !types.sized(field_type) {
                        if record.size != 0 || record.align != 1 {
                            return Err(graph.type_diagnostic(
                                nominal.source,
                                "transparent aggregate has more than one nontrivial field",
                            ));
                        }
                        record.size = item.size;
                        record.align = item.align();
                        if transparent_pointer_abi && item.size != 0 {
                            let mut carrier = self
                                .transparent_pointers
                                .get(&field_type)
                                .copied()
                                .unwrap_or(field_type);
                            while let Shape::Pattern(base, _) = types.get(carrier) {
                                carrier = base;
                            }
                            if matches!(types.get(carrier), Shape::Function { .. })
                                || matches!(types.get(carrier), Shape::Reference(_, _, pointee) | Shape::Pointer(_, pointee)
                                    if types.thin_pointee(pointee))
                            {
                                transparent_pointer = Some(carrier);
                            } else {
                                wide_pointer = self.wide_transparent_pointers.contains(&carrier)
                                    || matches!(
                                        types.get(carrier),
                                        Shape::Reference(..) | Shape::Pointer(..)
                                    );
                            }
                        }
                    }
                    if nominal.is_union {
                        // A union's alternative fields do not constrain its validity.
                        record.flags |= item.flags & REFERENCES;
                    } else {
                        record.include(item);
                    }
                    0
                } else {
                    let first = record.size;
                    let offset = record.field(item, repr).ok_or_else(overflow)?;
                    self.record_object_prefix(types, aggregates, ty, field_type, first, offset);
                    offset
                };
                let offsets = if specialized {
                    &mut self.applied_field_offsets
                } else {
                    &mut self.field_offsets
                };
                offsets[offset_start + field - field_range.start as usize] = offset;
            }
            let payload = record.layout(0).ok_or_else(overflow)?;
            result.size = result.size.max(payload.size);
            result.raise_alignment(payload.align());
            result.flags |= payload.flags;
        }
        if repr.c && tag_bytes != 0 {
            let base = align_up(tag_bytes.into(), result.align()).ok_or_else(overflow)?;
            result.size = result.size.checked_add(base).ok_or_else(overflow)?;
            result.raise_alignment(tag_bytes);
            let offsets = if specialized {
                &mut self.applied_field_offsets
            } else {
                &mut self.field_offsets
            };
            for offset in &mut offsets[offset_start..offset_start + field_range.len()] {
                *offset += base;
            }
        }
        if repr.align != 0 {
            result.raise_alignment(repr.align);
        }
        result.size = align_up(result.size, result.align()).ok_or_else(overflow)?;
        if let Some(carrier) = transparent_pointer
            && self
                .get(carrier)
                .is_some_and(|layout| layout.size == result.size)
        {
            self.transparent_pointers.insert(ty, carrier);
        }
        if wide_pointer {
            self.wide_transparent_pointers.insert(ty);
        }
        Ok(result)
    }

    fn nominal_offsets(
        &mut self,
        types: &Types,
        aggregates: &Aggregates,
        ty: TypeId,
        nominal: &Nominal,
        fields: &std::ops::Range<u32>,
    ) -> (bool, usize) {
        // Lifetime applications and unions use the declaration's offsets.
        let specialized = matches!(types.get(ty), Shape::Aggregate(_, _, _, args)
            if args != store::List::EMPTY || nominal.projected_fields);
        if specialized
            && !nominal.is_union
            && aggregates.has_applied_fields(ty)
            && !fields.is_empty()
        {
            let start = self.applied_field_offsets.len();
            self.applied_field_offsets.resize(start + fields.len(), 0);
            self.applied_offsets
                .insert(ty, (crate::arena_index::offset(start), fields.start));
            (true, start)
        } else {
            (false, fields.start as usize)
        }
    }
}

impl Layout {
    fn without_tag(self) -> Self {
        Self {
            tag: None,
            tuple_start: 0,
            ..self
        }
    }
}

struct Record {
    size: u64,
    align: u32,
    flags: u8,
}

impl Record {
    fn new(tag_bytes: u32) -> Self {
        Self {
            size: tag_bytes.into(),
            align: tag_bytes.max(1),
            flags: INHABITED,
        }
    }

    fn include(&mut self, field: Layout) {
        self.flags |= field.flags & REFERENCES;
        if !field.inhabited() {
            self.flags &= !INHABITED;
        }
    }

    fn field(&mut self, field: Layout, repr: Repr) -> Option<u64> {
        let align = if repr.packed == 0 {
            field.align()
        } else {
            field.align().min(repr.packed)
        };
        let offset = align_up(self.size, align)?;
        self.size = offset.checked_add(field.size)?;
        self.align = self.align.max(align);
        self.include(field);
        Some(offset)
    }

    fn layout(self, minimum: u32) -> Option<Layout> {
        let align = self.align.max(minimum);
        Some(Layout {
            size: align_up(self.size, align)?,
            align_log2: alignment_exponent(align),
            flags: self.flags,
            tag: None,
            tuple_start: 0,
        })
    }
}

fn align_up(size: u64, align: u32) -> Option<u64> {
    let mask = u64::from(align - 1);
    size.checked_add(mask)
        .map(|size| size & !mask)
        .filter(|&size| size <= OBJECT_LIMIT)
}

pub(super) fn primitive_size(primitive: Primitive) -> u32 {
    match primitive {
        Primitive::Bool => 1,
        Primitive::Char => 4,
        Primitive::Integer(kind) => kind.width() / 8,
        Primitive::Float(kind) => match kind {
            FloatType::F16 => 2,
            FloatType::F32 => 4,
            FloatType::F64 => 8,
            FloatType::F128 => 16,
        },
        Primitive::Str => unreachable!(),
    }
}

// Both C tags and the source scalar fallback interpret the low 64 bits
// of a discriminant as a signed two's-complement value.
fn signed_tag(bits: u128) -> i64 {
    i64::from_ne_bytes(crate::numeric::low_word(bits).to_ne_bytes())
}

fn c_tag(discriminants: impl Iterator<Item = u128>) -> IntType {
    let (mut min, mut max) = (0, 0);
    for bits in discriminants {
        let value = signed_tag(bits);
        min = min.min(value);
        max = max.max(value);
    }
    match (
        min < 0,
        i32::try_from(min).is_ok() && i32::try_from(max).is_ok(),
        u32::try_from(max).is_ok(),
    ) {
        (true, true, _) => IntType::I32,
        (true, false, _) => IntType::I64,
        (false, _, true) => IntType::U32,
        (false, _, false) => IntType::U64,
    }
}

impl Graph {
    pub(crate) fn inspect_layouts(&self) -> Result<LayoutView> {
        let (types, mut aggregates, definitions, order) = {
            let TypedCrate {
                types,
                aggregates,
                definitions,
                layout_order,
                ..
            } = self.check_types(None, super::TypeMode::Layouts)?.0;
            (types, aggregates, definitions, layout_order)
        };
        drop(std::mem::take(&mut aggregates.constructors));
        let layouts = LayoutWork::default().query(
            &types,
            &aggregates,
            &order,
            self,
            types.shapes.len(),
            |ty, _| Some(ty),
        )?;
        Ok(LayoutView {
            types,
            aggregates,
            definitions,
            layouts,
        })
    }
}

pub(crate) struct LayoutView {
    types: Types,
    aggregates: Aggregates,
    definitions: Vec<Option<TypeId>>,
    layouts: Layouts,
}

impl LayoutView {
    pub(crate) fn write(&self, graph: &Graph, output: impl Write) -> io::Result<()> {
        let mut out = BufWriter::new(output);
        let Self {
            types,
            aggregates,
            definitions,
            ..
        } = self;
        writeln!(out, "layouts 1 target=x86_64-unknown-linux-gnu")?;
        types.write_table(&mut out, &[])?;
        for (index, &ty) in definitions.iter().enumerate() {
            let Some(ty) = ty else { continue };
            let def = graph.def(DefId::new(index));
            if !matches!(
                def.kind,
                Kind::Struct | Kind::Enum | Kind::Alias | Kind::Primitive
            ) {
                continue;
            }
            write!(out, "def {index} type={ty} name=\"")?;
            write_spelling(&mut out, graph.names.get(def.name).as_bytes())?;
            write!(out, "\"")?;
            if let Some(site) = def.site {
                write!(out, " source={site}")?;
            }
            writeln!(out)?;
        }
        for (index, &shape) in types.shapes.iter().enumerate() {
            let Some(layout) = self.layouts.get(TypeId::new(index)) else {
                writeln!(out, "layout {index} unsized")?;
                continue;
            };
            write!(
                out,
                "layout {index} size={} align={} inhabited={} references={}",
                layout.size,
                layout.align(),
                layout.inhabited(),
                layout.references()
            )?;
            match shape {
                Shape::Array(element, length) => writeln!(
                    out,
                    " array element={element} stride={} length={}",
                    self.layouts
                        .get(element)
                        .ok_or(crate::source::Missing("array element layout"))?
                        .size,
                    array_length(length)
                )?,
                Shape::Tuple(list) => {
                    writeln!(out, " aggregate tag=-")?;
                    writeln!(out, "variant {index}:0 discriminant=0")?;
                    for (field, ty) in types.lists.get(list).iter().enumerate() {
                        let offset =
                            self.layouts.tuple_offsets[layout.tuple_start as usize + field];
                        writeln!(out, "field {index}:0:{field} type={ty} offset={offset}")?;
                    }
                }
                Shape::Aggregate(_, id, _, _) => {
                    write!(out, " aggregate tag=")?;
                    if let Some(tag) = layout.tag {
                        writeln!(out, "{}@0", tag.spelling())?;
                    } else {
                        writeln!(out, "-")?;
                    }
                    let nominal = &aggregates.nominals[id as usize];
                    for (ordinal, variant) in aggregates.variants(id).iter().enumerate() {
                        let discr = aggregates.discriminant(
                            nominal.variants.start + crate::source::output_index(ordinal)?,
                        );
                        writeln!(out, "variant {index}:{ordinal} discriminant={discr}")?;
                        for (ordinal_field, field) in
                            (variant.fields.start..variant.fields.end).enumerate()
                        {
                            let offset = self.layouts.field_offset(TypeId::new(index), field);
                            let ty = aggregates.field_type(TypeId::new(index), field);
                            writeln!(
                                out,
                                "field {index}:{ordinal}:{ordinal_field} type={ty} offset={offset}"
                            )?;
                        }
                    }
                }
                _ => writeln!(out, " scalar")?,
            }
        }
        out.write_all(b"eof ")?;
        self.write_counts(&mut out)?;
        out.flush()
    }

    pub(crate) fn write_counts(&self, mut out: impl Write) -> io::Result<()> {
        let types = &self.types;
        let (mut count, mut variants, mut fields) = (0usize, 0usize, 0usize);
        for (index, &shape) in types.shapes.iter().enumerate() {
            if self.layouts.get(TypeId::new(index)).is_none() {
                continue;
            }
            count += 1;
            match shape {
                Shape::Tuple(list) => {
                    variants += 1;
                    fields += types.lists.get(list).len();
                }
                Shape::Aggregate(_, id, _, _) => {
                    for variant in self.aggregates.variants(id) {
                        variants += 1;
                        fields += variant.fields.as_usize().len();
                    }
                }
                _ => {}
            }
        }
        writeln!(
            out,
            "types {} layouts {count} variants {variants} fields {fields}",
            types.shapes.len()
        )
    }
}

fn packed_child_aligned(
    types: &Types,
    aggregates: &Aggregates,
    child: u32,
    state: &mut [u8],
    stack: &mut Vec<(u32, u32)>,
) -> bool {
    const UNVISITED: u8 = 0;
    const ACTIVE: u8 = 1;
    const CLEAN: u8 = 2;
    const ALIGNED: u8 = 3;

    let nominals = &aggregates.nominals;
    if nominals[child as usize].is_enum {
        return false;
    }
    if state[child as usize] != UNVISITED {
        return state[child as usize] == ALIGNED;
    }
    stack.clear();
    state[child as usize] = ACTIVE;
    let start = aggregates
        .variants(child)
        .first()
        .map_or(0, |variant| variant.fields.start);
    stack.push((child, start));
    while let Some(&(node, cursor)) = stack.last() {
        if nominals[node as usize].repr.align != 0 {
            for (ancestor, _) in stack.drain(..) {
                state[ancestor as usize] = ALIGNED;
            }
            return true;
        }
        let end = aggregates
            .variants(node)
            .last()
            .map_or(0, |variant| variant.fields.end);
        let mut next = cursor;
        let mut pushed = false;
        while next < end {
            let field_ty = aggregates.fields[next as usize].ty;
            next += 1;
            let Shape::Aggregate(_, nested, ..) = types.get(field_ty) else {
                continue;
            };
            if nominals[nested as usize].is_enum {
                continue;
            }
            if nominals[nested as usize].repr.align != 0 || state[nested as usize] == ALIGNED {
                for (ancestor, _) in stack.drain(..) {
                    state[ancestor as usize] = ALIGNED;
                }
                return true;
            }
            if state[nested as usize] == UNVISITED {
                if let Some(frame) = stack.last_mut() {
                    frame.1 = next;
                }
                state[nested as usize] = ACTIVE;
                let nested_start = aggregates
                    .variants(nested)
                    .first()
                    .map_or(0, |variant| variant.fields.start);
                stack.push((nested, nested_start));
                pushed = true;
                break;
            }
        }
        if !pushed {
            state[node as usize] = CLEAN;
            stack.pop();
        }
    }
    state[child as usize] == ALIGNED
}
