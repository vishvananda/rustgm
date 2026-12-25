use crate::fasthash::HashMap;
use crate::on_demand::OnDemand;
use crate::source::{Missing, output_index};

use std::hash::{BuildHasher, Hasher};
use std::num::NonZeroU32;

use crate::arena_index::ArenaIndex;

use super::declarations::generics::Argument;
use crate::numeric::{FloatType, IntType};

// A body carries one inline choice and an independent cold bit. Keep
// the encoding shared by local, instantiated and imported bodies.
#[derive(Clone, Copy, Default)]
pub(super) struct CodegenHints(pub(super) u8);

impl CodegenHints {
    pub(super) const INLINE: u8 = 1;
    pub(super) const ALWAYS: u8 = 2;
    pub(super) const NEVER: u8 = 3;
    pub(super) const INLINE_MASK: u8 = 3;
    pub(super) const COLD: u8 = 4;
}

type TypeDigests = HashMap<TypeId, [u64; 2]>;

pub(super) fn declaration_number(def: super::DefId, parameters: &[super::DefId]) -> usize {
    def.index() - parameters.partition_point(|&parameter| parameter < def)
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(super) struct TypeId(NonZeroU32);

impl TypeId {
    pub(super) const fn new(index: usize) -> Self {
        Self(crate::arena_index::slot(index))
    }

    pub(super) const fn ordinal(self) -> u32 {
        self.0.get() - 1
    }

    pub(super) const fn index(self) -> usize {
        self.ordinal() as usize
    }
}

impl std::fmt::Display for TypeId {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.index().fmt(out)
    }
}

pub(super) const NEVER: TypeId = TypeId::new(0);
pub(super) const UNIT: TypeId = TypeId::new(1);

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
#[repr(u8)]
pub(super) enum Primitive {
    Bool,
    Char,
    Str,
    Integer(IntType),
    Float(FloatType),
}

impl Primitive {
    pub(super) const ALL: [Self; 19] = {
        use FloatType::{F16, F32, F64, F128};
        use IntType::{I8, I16, I32, I64, I128, Isize, U8, U16, U32, U64, U128, Usize};
        [
            Self::Bool,
            Self::Char,
            Self::Str,
            Self::Integer(I8),
            Self::Integer(I16),
            Self::Integer(I32),
            Self::Integer(I64),
            Self::Integer(I128),
            Self::Integer(Isize),
            Self::Integer(U8),
            Self::Integer(U16),
            Self::Integer(U32),
            Self::Integer(U64),
            Self::Integer(U128),
            Self::Integer(Usize),
            Self::Float(F32),
            Self::Float(F64),
            Self::Float(F16),
            Self::Float(F128),
        ]
    };

    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Bool => "bool",
            Self::Char => "char",
            Self::Str => "str",
            Self::Integer(kind) => kind.spelling(),
            Self::Float(kind) => kind.spelling(),
        }
    }

    pub(super) fn ordinal(self) -> u32 {
        // ALL is also the primitive prefix of the type and definition tables.
        for (ordinal, &kind) in (0..).zip(&Self::ALL) {
            if kind == self {
                return ordinal;
            }
        }
        unreachable!("missing primitive {self:?} in the type prefix")
    }

    pub(super) fn ty(self) -> TypeId {
        TypeId::new(2 + self.ordinal() as usize)
    }
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(super) enum Region {
    Static,
    // A free lifetime erased after the source template was proved.
    Erased,
    Bound { depth: u32, index: u32 },
    // A slot in the current inference unit. Interned types can share this
    // shape across bodies; the owning body identifies the actual region.
    Pending(NonZeroU32),
}

impl Region {
    // A bound slot is zero-based. Only slots in this signature have aliases.
    pub(super) fn signature_alias(self, nesting: u32, binders: u32) -> Self {
        if let Self::Bound { depth, index } = self
            && depth == nesting
            && index < binders
            && let Some(slot) = NonZeroU32::MIN.checked_add(index)
        {
            Self::Pending(slot)
        } else {
            self
        }
    }

    // A signature view renumbers the already reserved slots of one binder
    // after all preceding binders. The source index starts at zero.
    pub(super) fn binder_slot(preceding: u32, index: u32) -> Self {
        Self::Pending(crate::arena_index::advance(
            crate::arena_index::slot(preceding as usize),
            index,
        ))
    }

    pub(super) fn pending_at(first: NonZeroU32, offset: u32) -> Result<Self, Missing> {
        first
            .checked_add(offset)
            .map(Self::Pending)
            .ok_or(Missing("representable inference slot"))
    }

    // Inference slots start at one. Both ranges exclude zero by construction.
    pub(super) fn first_pending(count: u32) -> impl Iterator<Item = Self> + Clone {
        (1..=count).filter_map(NonZeroU32::new).map(Self::Pending)
    }

    pub(super) fn pending_between(
        first: NonZeroU32,
        end: NonZeroU32,
    ) -> impl Iterator<Item = Self> {
        (first.get()..end.get())
            .filter_map(NonZeroU32::new)
            .map(Self::Pending)
    }
}

impl std::fmt::Display for Region {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Static => out.write_str("static"),
            Self::Erased => out.write_str("erased"),
            Self::Bound { depth, index } => write!(out, "bound:{depth}:{index}"),
            Self::Pending(id) => write!(out, "region:{id}"),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub(super) struct List(u32);
impl List {
    pub(super) const EMPTY: Self = Self(0);

    pub(super) fn raw(self) -> u32 {
        self.0
    }
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(super) enum Abi {
    Rust,
    C,
    CUnwind,
    RustCall,
    Unadjusted,
    Custom,
    SysV64,
    SysV64Unwind,
    System,
    SystemUnwind,
    Cdecl,
    CdeclUnwind,
    Win64,
    Win64Unwind,
    EfiApi,
}

impl Abi {
    pub(super) fn is_ffi_unwind(self) -> bool {
        matches!(
            self,
            Self::CUnwind
                | Self::SysV64Unwind
                | Self::SystemUnwind
                | Self::CdeclUnwind
                | Self::Win64Unwind
        )
    }

    pub(super) fn permits_unwind(self) -> bool {
        matches!(self, Self::Rust | Self::RustCall) || self.is_ffi_unwind()
    }

    pub(super) fn permits_variadic(self) -> bool {
        matches!(
            self,
            Self::C
                | Self::CUnwind
                | Self::SysV64
                | Self::SysV64Unwind
                | Self::Cdecl
                | Self::CdeclUnwind
        )
    }

    pub(super) fn uses_sysv(self) -> bool {
        self.permits_variadic() || matches!(self, Self::System | Self::SystemUnwind)
    }

    pub(super) fn uses_win64(self) -> bool {
        matches!(self, Self::Win64 | Self::Win64Unwind | Self::EfiApi)
    }

    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Rust => "Rust",
            Self::C => "C",
            Self::CUnwind => "C-unwind",
            Self::RustCall => "rust-call",
            Self::Unadjusted => "unadjusted",
            Self::Custom => "custom",
            Self::SysV64 => "sysv64",
            Self::SysV64Unwind => "sysv64-unwind",
            Self::System => "system",
            Self::SystemUnwind => "system-unwind",
            Self::Cdecl => "cdecl",
            Self::CdeclUnwind => "cdecl-unwind",
            Self::Win64 => "win64",
            Self::Win64Unwind => "win64-unwind",
            Self::EfiApi => "efiapi",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(super) struct OpaqueId {
    pub(super) owner: super::DefId,
    pub(super) index: u32,
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(super) enum Shape<T> {
    Never,
    Primitive(Primitive),
    Tuple(List),
    // The length halves keep the alignment of shapes at four bytes.
    Array(T, [u32; 2]),
    DependentArray(T, super::DefId),
    Parameter(super::DefId, u8),
    // Trait member, Self, trait lifetimes and argument bundle.
    Projection(super::DefId, T, List, List),
    // Return declaration, declared capabilities, and its captured environment.
    Opaque(OpaqueId, u8, List, List),
    // The hidden value constructed by an async function.
    Future(OpaqueId, List, List),
    Generator(super::DefId, T, List),
    Coroutine(super::DefId, List),
    Object(Region, List),
    Slice(T),
    Pointer(bool, T),
    Reference(bool, Region, T),
    Pattern(T, Option<super::type_patterns::PatternId>),
    Function {
        binders: u32,
        parameters: List,
        result: T,
        unsafe_: bool,
        abi: Abi,
        variadic: bool,
    },
    // Declaration, signature, type/const arguments, early lifetime arguments.
    Item(super::DefId, T, List, List),
    // Anonymous body, callable signature, generic inputs, and environment tuple.
    Closure(super::ClosureId, T, List, T),
    // Nominal declaration, storage schema, lifetime arguments, type/const arguments.
    Aggregate(super::DefId, u32, List, List),
    Foreign(super::DefId),
}

#[cfg(test)]
const _: () = assert!(std::mem::size_of::<Shape<TypeId>>() == 20);

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(super) struct ObjectInputs {
    pub(super) binders: u32,
    pub(super) lifetimes: List,
    pub(super) arguments: List,
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(super) enum ObjectBound<T = TypeId> {
    Principal(super::DefId, ObjectInputs),
    Supertrait(super::DefId, ObjectInputs),
    Marker(super::DefId),
    InheritedMarker(super::DefId),
    Equality(super::DefId, ObjectInputs, T),
    SelfOutlives(Region),
}

#[cfg(test)]
const _: () = assert!(std::mem::size_of::<ObjectBound>() == 24);

impl<T> ObjectBound<T> {
    pub(super) fn inputs(self) -> Option<ObjectInputs> {
        match self {
            Self::Principal(_, inputs)
            | Self::Supertrait(_, inputs)
            | Self::Equality(_, inputs, _) => Some(inputs),
            Self::Marker(_) | Self::InheritedMarker(_) | Self::SelfOutlives(_) => None,
        }
    }

    pub(super) fn result(self) -> Option<T> {
        match self {
            Self::Equality(_, _, result) => Some(result),
            _ => None,
        }
    }

    pub(super) fn map<U>(
        self,
        input: impl FnOnce(ObjectInputs) -> ObjectInputs,
        result: impl FnOnce(T) -> U,
    ) -> ObjectBound<U> {
        match self.try_map(input, |ty| Ok::<U, std::convert::Infallible>(result(ty))) {
            Ok(bound) => bound,
            Err(never) => match never {},
        }
    }

    pub(super) fn try_map<U, E>(
        self,
        input: impl FnOnce(ObjectInputs) -> ObjectInputs,
        result: impl FnOnce(T) -> Result<U, E>,
    ) -> Result<ObjectBound<U>, E> {
        Ok(match self {
            Self::Principal(def, args) => ObjectBound::Principal(def, input(args)),
            Self::Supertrait(def, args) => ObjectBound::Supertrait(def, input(args)),
            Self::Marker(def) => ObjectBound::Marker(def),
            Self::InheritedMarker(def) => ObjectBound::InheritedMarker(def),
            Self::Equality(def, args, ty) => ObjectBound::Equality(def, input(args), result(ty)?),
            Self::SelfOutlives(region) => ObjectBound::SelfOutlives(region),
        })
    }
}

pub(super) fn length_words(length: u64) -> [u32; 2] {
    let [lo0, lo1, lo2, lo3, hi0, hi1, hi2, hi3] = length.to_le_bytes();
    [
        u32::from_le_bytes([lo0, lo1, lo2, lo3]),
        u32::from_le_bytes([hi0, hi1, hi2, hi3]),
    ]
}

pub(super) fn array_length(words: [u32; 2]) -> u64 {
    u64::from(words[0]) | (u64::from(words[1]) << 32)
}

// Type and list interners hash short sequences of numeric fields. Feed
// words directly into a seeded accumulator. Equality still compares the
// full value in the arena, including when rolling back speculation.
#[derive(Clone, Copy)]
struct TypeHash(u64);

impl TypeHash {
    fn new() -> Self {
        Self(std::hash::RandomState::new().hash_one(0u32))
    }

    fn hash_one(mut self, key: impl std::hash::Hash) -> u64 {
        key.hash(&mut self);
        self.finish()
    }
}

impl Hasher for TypeHash {
    fn finish(&self) -> u64 {
        self.0 ^ (self.0 >> 32)
    }

    fn write_u64(&mut self, value: u64) {
        self.0 = (self.0.rotate_left(13) ^ value).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    }

    fn write_u32(&mut self, value: u32) {
        self.write_u64(u64::from(value));
    }

    fn write_u8(&mut self, value: u8) {
        self.write_u64(u64::from(value));
    }

    fn write_usize(&mut self, value: usize) {
        self.write_u64(value as u64);
    }

    fn write_isize(&mut self, value: isize) {
        self.write_u64(u64::from_ne_bytes((value as i64).to_ne_bytes()));
    }

    fn write(&mut self, mut bytes: &[u8]) {
        while let Some((word, rest)) = bytes.split_first_chunk() {
            self.write_u64(u64::from_ne_bytes(*word));
            bytes = rest;
        }
        for &byte in bytes {
            self.write_u8(byte);
        }
    }
}

pub(super) struct Lists<T> {
    words: Vec<T>,
    ranges: Vec<(u32, u32)>,
    table: ArenaIndex<List>,
    hash: TypeHash,
}

impl<T> Default for Lists<T> {
    fn default() -> Self {
        Self {
            words: Vec::new(),
            ranges: Vec::new(),
            table: ArenaIndex::new(),
            hash: TypeHash::new(),
        }
    }
}

impl<T: Copy + Eq + std::hash::Hash> Lists<T> {
    pub(super) fn checkpoint(&self) -> usize {
        self.ranges.len()
    }

    pub(super) fn rewind(&mut self, checkpoint: usize) {
        for index in (checkpoint..self.ranges.len()).rev() {
            let id = List(crate::arena_index::slot(index).get());
            let hash = self.hash.hash_one(self.get(id));
            assert!(self.table.remove(hash, |other| *other == id));
        }
        self.ranges.truncate(checkpoint);
        self.words
            .truncate(self.ranges.last().map_or(0, |&(_, end)| end as usize));
    }

    pub(super) fn clear(&mut self) {
        self.words.clear();
        self.ranges.clear();
        self.table.clear();
    }

    pub(super) fn get(&self, id: List) -> &[T] {
        if id == List::EMPTY {
            return &[];
        }
        let (start, end) = self.ranges[id.0 as usize - 1];
        &self.words[start as usize..end as usize]
    }

    pub(super) fn intern(&mut self, values: &[T]) -> List {
        if values.is_empty() {
            return List(0);
        }
        let hash = self.hash.hash_one(values);
        if let Some(&list) = self.table.find(hash, |&list| self.get(list) == values) {
            return list;
        }
        let id = List(crate::arena_index::slot(self.ranges.len()).get());
        let start = crate::arena_index::offset(self.words.len());
        self.words.extend_from_slice(values);
        self.ranges
            .push((start, crate::arena_index::offset(self.words.len())));
        let Self {
            ranges,
            words,
            table,
            hash: hasher,
        } = self;
        table.insert_unique(hash, id, |list| {
            let (start, end) = ranges[list.0 as usize - 1];
            hasher.hash_one(&words[start as usize..end as usize])
        });
        id
    }
}

#[derive(Default)]
pub(super) struct TypeArguments {
    ordinary: Lists<Argument>,
    families: OnDemand<Lists<[List; 3]>>,
}

impl TypeArguments {
    // The tag applies only to projected arguments. An ordinary lookup needs
    // no side-table access and retains the original list identity.
    const FAMILY: u32 = 1 << 31;

    pub(super) fn intern(&mut self, values: &[Argument]) -> List {
        let id = self.ordinary.intern(values);
        assert!(id.0 < Self::FAMILY, "type argument arena exhausted");
        id
    }

    pub(super) fn get(&self, id: List) -> &[Argument] {
        self.ordinary.get(self.trait_arguments(id))
    }

    pub(super) fn resolved_types(
        &self,
        id: List,
    ) -> impl DoubleEndedIterator<Item = Result<TypeId, Missing>> + '_ {
        self.get(id).iter().filter_map(|argument| match *argument {
            Argument::Type(ty) => Some(ty.resolved_type()),
            Argument::Const(_) => None,
        })
    }

    pub(super) fn trait_arguments(&self, id: List) -> List {
        if id.0 & Self::FAMILY == 0 {
            id
        } else {
            self.family_bundle(id)[0]
        }
    }

    pub(super) fn family_arguments(&self, id: List) -> (List, List) {
        if id.0 & Self::FAMILY == 0 {
            return (List::EMPTY, List::EMPTY);
        }
        let [_, regions, arguments] = self.family_bundle(id);
        (regions, arguments)
    }

    fn family_bundle(&self, id: List) -> [List; 3] {
        self.families.indexed().get(List(id.0 & !Self::FAMILY))[0]
    }

    pub(super) fn with_family(
        &mut self,
        trait_arguments: List,
        (regions, arguments): (List, List),
    ) -> List {
        if regions == List::EMPTY && arguments == List::EMPTY {
            return trait_arguments;
        }
        let id = self
            .families
            .ensure()
            .intern(&[[trait_arguments, regions, arguments]]);
        assert!(id.0 < Self::FAMILY, "family argument arena exhausted");
        List(id.0 | Self::FAMILY)
    }
}

#[derive(Clone, Copy)]
pub(super) enum Child {
    Direct(TypeId),
    Opaque(List),
    Projection(TypeId, List),
    Future(List),
    Function(u32, List, TypeId),
    Pattern(TypeId),
    Object(List),
    Item(TypeId, List),
    Closure(TypeId, List, TypeId),
    Generator(TypeId, List),
    Coroutine(List),
}

#[derive(Default)]
struct TypeFamilies {
    projection_storage: bool,
    aggregates: bool,
    generic_aggregates: bool,
}

pub(super) struct Types {
    // Scratch type checkpoints may rewind only while no persistent owner
    // has retained one of the types created since the checkpoint.
    pub(super) publication_revision: usize,
    pub(super) shapes: Vec<Shape<TypeId>>,
    pub(super) arguments: TypeArguments,
    pub(super) lists: Lists<TypeId>,
    pub(super) region_lists: Lists<Region>,
    pub(super) type_patterns: Option<Box<super::type_patterns::TypePatterns>>,
    pub(super) type_digests: std::cell::RefCell<Option<Box<TypeDigests>>>,
    object_bounds: OnDemand<Lists<ObjectBound>>,
    runtime_object_bounds: Option<Box<HashMap<List, List>>>,
    runtime_object_concretes: Option<Box<HashMap<TypeId, TypeId>>>,
    pub(super) portable_objects: bool,
    pub(super) parameter_origins: HashMap<super::DefId, (super::DefId, u32)>,
    projections: OnDemand<Projections>,
    opaque_containing: OnDemand<Vec<u64>>,
    present: TypeFamilies,
    pub(super) opaque_storage: Option<Box<HashMap<TypeId, TypeId>>>,
    pub(super) borrowed_blocks: Option<Box<HashMap<(OpaqueId, List), TypeId>>>,
    pub(super) frame_storage: Option<Box<HashMap<TypeId, TypeId>>>,
    pub(super) async_marker_storage: Option<Box<HashMap<super::DefId, Option<TypeId>>>>,
    pub(super) async_drop_bodies: Option<Box<HashMap<TypeId, super::instances::AsyncDropBody>>>,
    pub(super) async_drop_components:
        Option<Box<HashMap<TypeId, super::instances::AsyncDropComponents>>>,
    properties: Vec<u8>,
    nominal_properties: HashMap<u32, u8>,
    pub(super) defer_storage_validation: bool,
    pub(super) scoped_storage_requirements: bool,
    table: ArenaIndex<TypeId>,
    hash: TypeHash,
}

#[derive(Clone, Copy)]
struct ProjectionMember {
    trait_def: super::DefId,
    formal: Option<TypeId>,
    properties: u8,
    written_outlives: bool,
}

#[derive(Default)]
struct Projections {
    members: HashMap<super::DefId, ProjectionMember>,
    containing_types: Vec<u64>,
}

pub(super) struct TypeCheckpoint {
    publication_revision: usize,
    shapes: usize,
    lists: usize,
    regions: usize,
    arguments: usize,
    families: usize,
    objects: usize,
    patterns: usize,
    has_aggregates: bool,
    has_generic_aggregates: bool,
}

impl TypeCheckpoint {
    pub(super) fn has_new_shapes(&self, types: &Types) -> bool {
        self.shapes != types.shapes.len()
    }

    pub(super) fn retains_application(
        &self,
        subject: TypeId,
        regions: List,
        arguments: List,
    ) -> bool {
        // Type IDs are zero-based. List handles are one-based, with
        // zero reserved for the always available empty list.
        self.retains_type(subject)
            && (regions.0 as usize) <= self.regions
            && (arguments.0 as usize) <= self.arguments
    }

    pub(super) fn retains_type(&self, ty: TypeId) -> bool {
        ty.index() < self.shapes
    }
}

const WELL_FORMED: u8 = 1;
const SIZED: u8 = 2;
const SIZED_FUNCTION_IO: u8 = 4;
// The function-only flag shares its bit with a checked nominal Copy proof.
const NOMINAL_COPY_PROOF: u8 = 4;
// Unsized storage may end in an opaque foreign type and need no metadata.
const FOREIGN_TAIL: u8 = 4;
const COPY: u8 = 8;
const CLONE: u8 = 16;
const HAS_REGIONS: u8 = 32;
const NEEDS_DROP: u8 = 64;
const HAS_PARAMETERS: u8 = 128;

impl Default for Types {
    fn default() -> Self {
        let mut types = Self {
            publication_revision: 0,
            shapes: Vec::new(),
            arguments: TypeArguments::default(),
            lists: Lists::default(),
            region_lists: Lists::default(),
            type_patterns: None,
            type_digests: std::cell::RefCell::default(),
            object_bounds: OnDemand::default(),
            runtime_object_bounds: None,
            runtime_object_concretes: None,
            portable_objects: false,
            parameter_origins: HashMap::default(),
            projections: OnDemand::default(),
            opaque_containing: OnDemand::default(),
            present: TypeFamilies::default(),
            opaque_storage: None,
            frame_storage: None,
            async_marker_storage: None,
            borrowed_blocks: None,
            async_drop_bodies: None,
            async_drop_components: None,
            properties: Vec::new(),
            nominal_properties: HashMap::default(),
            defer_storage_validation: false,
            scoped_storage_requirements: false,
            table: ArenaIndex::new(),
            hash: TypeHash::new(),
        };
        types.intern(Shape::Never);
        types.intern(Shape::Tuple(List(0)));
        for kind in Primitive::ALL {
            types.intern(Shape::Primitive(kind));
        }
        types
    }
}

fn erase_free_object_region(region: Region, depth: u32) -> Region {
    match region {
        Region::Bound { depth: binder, .. } if binder < depth => region,
        _ => Region::Erased,
    }
}

impl Types {
    pub(super) fn has_object_types(&self) -> bool {
        self.object_bounds.get().is_some()
    }

    pub(super) fn object_bound_list(&self, bounds: List) -> &[ObjectBound] {
        self.object_bounds.indexed().get(bounds)
    }

    pub(super) fn object_principal(&self, bounds: List) -> Option<super::DefId> {
        match self.object_bound_list(bounds).first()? {
            ObjectBound::Principal(definition, _) => Some(*definition),
            _ => None,
        }
    }

    pub(super) fn object_runtime_key(&self, bounds: List) -> List {
        self.runtime_object_bounds
            .as_ref()
            .and_then(|keys| keys.get(&bounds))
            .copied()
            .unwrap_or(bounds)
    }

    pub(super) fn object_runtime_concrete(&self, ty: TypeId) -> TypeId {
        self.runtime_object_concretes
            .as_ref()
            .and_then(|keys| keys.get(&ty))
            .copied()
            .unwrap_or(ty)
    }

    pub(super) fn intern_object_runtime_concrete(
        &mut self,
        ty: TypeId,
        regions: &mut super::regions::substitute::Substituter,
    ) -> TypeId {
        if !self.has_regions(ty) {
            return ty;
        }
        if let Some(&runtime) = self
            .runtime_object_concretes
            .as_ref()
            .and_then(|keys| keys.get(&ty))
        {
            return runtime;
        }
        let runtime = regions.rewrite(self, ty, 0, &erase_free_object_region);
        self.runtime_object_concretes
            .get_or_insert_with(Box::default)
            .insert(ty, runtime);
        runtime
    }

    pub(super) fn object_upcast_slot(&self, from: List, to: List) -> Option<u32> {
        let Some(&ObjectBound::Principal(def, inputs)) = self.object_bound_list(to).first() else {
            return None;
        };
        let rows = self.object_bound_list(from);
        rows.iter()
            .filter(|row| matches!(row, ObjectBound::Supertrait(..)))
            .position(|&row| row == ObjectBound::Supertrait(def, inputs))
            .and_then(|index| u32::try_from(index).ok())
    }

    pub(super) fn finish_object_runtime_keys(&mut self) -> Result<(), Missing> {
        let Some(bounds) = self.object_bounds.get() else {
            return Ok(());
        };
        let count = bounds.checkpoint();
        let mut regions = super::regions::substitute::Substituter::default();
        for index in 1..count {
            self.intern_object_runtime_key(List(output_index(index)?), &mut regions);
        }
        Ok(())
    }

    pub(super) fn intern_object_runtime_key(
        &mut self,
        bounds: List,
        regions: &mut super::regions::substitute::Substituter,
    ) -> List {
        if let Some(&key) = self
            .runtime_object_bounds
            .as_ref()
            .and_then(|keys| keys.get(&bounds))
        {
            return key;
        }
        // Object binders constrain selection. The table's callable ABI keeps
        // the type and const arguments and the local binders of nested types.
        // Keep the trait row indices so dispatch can read their original inputs.
        let mut rows = Vec::new();
        for index in 0..self.object_bound_list(bounds).len() {
            let bound = self.object_bound_list(bounds)[index];
            let Some(inputs) = bound.inputs() else {
                if !matches!(bound, ObjectBound::SelfOutlives(_)) {
                    rows.push(bound);
                }
                continue;
            };
            let inputs = ObjectInputs {
                binders: 0,
                lifetimes: List::EMPTY,
                arguments: regions.arguments(self, inputs.arguments, 0, &erase_free_object_region),
            };
            rows.push(match bound {
                ObjectBound::Principal(def, _) => ObjectBound::Principal(def, inputs),
                ObjectBound::Supertrait(def, _) => ObjectBound::Supertrait(def, inputs),
                ObjectBound::Equality(member, _, ty) => ObjectBound::Equality(
                    member,
                    inputs,
                    regions.rewrite(self, ty, 0, &erase_free_object_region),
                ),
                _ => unreachable!(),
            });
        }
        let key = self.intern_object_bounds(&rows);
        let keys = self.runtime_object_bounds.get_or_insert_with(Box::default);
        keys.insert(bounds, key);
        keys.insert(key, key);
        key
    }

    pub(super) fn intern_object_bounds(&mut self, bounds: &[ObjectBound]) -> List {
        self.object_bounds.ensure().intern(bounds)
    }

    pub(super) fn has_aggregate_storage(&self) -> bool {
        self.present.aggregates
    }

    pub(super) fn has_generic_aggregates(&self) -> bool {
        self.present.generic_aggregates
    }

    pub(super) fn byte_array_length(&self, ty: TypeId) -> Option<u64> {
        let Shape::Array(element, length) = self.get(ty) else {
            return None;
        };
        self.is_byte(element).then(|| array_length(length))
    }

    pub(super) fn is_byte(&self, ty: TypeId) -> bool {
        matches!(
            self.get(ty),
            Shape::Primitive(Primitive::Integer(IntType::I8 | IntType::U8))
        )
    }

    pub(super) fn aggregate(
        &mut self,
        def: super::DefId,
        index: u32,
        regions: &[Region],
    ) -> TypeId {
        let list = self.region_lists.intern(regions);
        self.intern(Shape::Aggregate(def, index, list, List::EMPTY))
    }

    pub(super) fn get(&self, id: TypeId) -> Shape<TypeId> {
        self.shapes[id.index()]
    }

    pub(super) fn revealed(&self, id: TypeId) -> Option<TypeId> {
        self.opaque_storage.as_ref()?.get(&id).copied()
    }

    pub(super) fn reveal_projection_storage(&mut self, projection: TypeId, storage: TypeId) {
        self.present.projection_storage = true;
        self.opaque_storage
            .get_or_insert_with(Box::default)
            .insert(projection, storage);
    }

    pub(super) fn has_frame_field(&self, ty: TypeId) -> bool {
        ty != UNIT && ty != NEVER && !matches!(self.get(ty), Shape::Item(..))
    }

    pub(super) fn captured_block(&self, id: TypeId) -> Option<TypeId> {
        let blocks = self.borrowed_blocks.as_ref()?;
        let Shape::Future(owner, _, arguments) = self.get(id) else {
            return None;
        };
        blocks.get(&(owner, arguments)).copied()
    }

    pub(super) fn erased_block(&mut self, id: TypeId) -> Option<TypeId> {
        self.borrowed_blocks.as_ref()?;
        let Shape::Future(owner, _, arguments) = self.get(id) else {
            return None;
        };
        if let Some(block) = self.captured_block(id) {
            return Some(block);
        }
        let arguments = self.erase_block_arguments(arguments);
        self.borrowed_blocks
            .as_ref()?
            .get(&(owner, arguments))
            .copied()
    }

    pub(super) fn erase_block_arguments(&mut self, arguments: List) -> List {
        super::regions::substitute::Substituter::default().arguments(
            self,
            arguments,
            0,
            &super::instances::erase_free_region,
        )
    }

    pub(super) fn frame_storage(&self, id: TypeId) -> Option<TypeId> {
        let frames = self.frame_storage.as_ref()?;
        frames
            .get(&id)
            .copied()
            .or_else(|| frames.get(&self.revealed(id)?).copied())
            .or_else(|| frames.get(&self.captured_block(id)?).copied())
    }

    pub(super) fn find_shape(&self, shape: Shape<TypeId>) -> Option<TypeId> {
        self.find_hashed_shape(self.hash.hash_one(shape), shape)
    }

    fn find_hashed_shape(&self, hash: u64, shape: Shape<TypeId>) -> Option<TypeId> {
        self.table.find(hash, |&id| self.get(id) == shape).copied()
    }

    pub(super) fn type_parameters(&self, root: TypeId) -> crate::fasthash::HashSet<super::DefId> {
        self.collect_parameters(root, false, true)
    }

    pub(super) fn generic_inputs(&self, root: TypeId) -> crate::fasthash::HashSet<super::DefId> {
        self.collect_parameters(root, true, true)
    }

    pub(super) fn constraining_inputs(
        &self,
        root: TypeId,
    ) -> crate::fasthash::HashSet<super::DefId> {
        self.collect_parameters(root, true, false)
    }

    fn collect_parameters(
        &self,
        root: TypeId,
        include_consts: bool,
        visit_projection_inputs: bool,
    ) -> crate::fasthash::HashSet<super::DefId> {
        use super::declarations::generics::{Argument, ConstArgument};
        let mut used = crate::fasthash::HashSet::default();
        let mut seen = crate::fasthash::HashSet::default();
        let mut work = vec![root];
        while let Some(ty) = work.pop() {
            if !self.has_parameters(ty) || !seen.insert(ty) {
                continue;
            }
            match self.get(ty) {
                Shape::Projection(..) if !visit_projection_inputs => {}
                Shape::Parameter(def, _) => {
                    used.insert(def);
                }
                Shape::Tuple(children) => work.extend(self.lists.get(children)),
                Shape::Object(_, bounds) => {
                    for &bound in self.object_bound_list(bounds) {
                        work.extend(bound.result());
                        if let Some(inputs) = bound.inputs() {
                            for &argument in self.arguments.get(inputs.arguments) {
                                match argument {
                                    Argument::Type(ty) => work.extend(ty.concrete()),
                                    Argument::Const(ConstArgument::Parameter(def))
                                        if include_consts =>
                                    {
                                        used.insert(def);
                                    }
                                    Argument::Const(_) => {}
                                }
                            }
                        }
                    }
                }
                Shape::Aggregate(_, _, _, arguments)
                | Shape::Opaque(_, _, _, arguments)
                | Shape::Future(_, _, arguments)
                | Shape::Generator(_, _, arguments)
                | Shape::Coroutine(_, arguments)
                | Shape::Item(_, _, arguments, ..)
                | Shape::Projection(_, _, _, arguments) => {
                    let mut family_arguments = List::EMPTY;
                    if let Shape::Projection(_, subject, _, inputs) = self.get(ty) {
                        work.push(subject);
                        family_arguments = self.arguments.family_arguments(inputs).1;
                    }
                    if let Shape::Generator(_, item, _) = self.get(ty) {
                        work.push(item);
                    }
                    work.extend(
                        self.arguments
                            .get(arguments)
                            .iter()
                            .chain(self.arguments.get(family_arguments))
                            .filter_map(|arg| match arg {
                                Argument::Type(ty) => ty.concrete(),
                                Argument::Const(ConstArgument::Parameter(def))
                                    if include_consts =>
                                {
                                    used.insert(*def);
                                    None
                                }
                                Argument::Const(_) => None,
                            }),
                    );
                }
                Shape::Function {
                    parameters, result, ..
                } => {
                    work.extend(self.lists.get(parameters));
                    work.push(result);
                }
                Shape::DependentArray(child, def) if include_consts => {
                    used.insert(def);
                    work.push(child);
                }
                Shape::Array(child, _)
                | Shape::DependentArray(child, _)
                | Shape::Pattern(child, _)
                | Shape::Slice(child)
                | Shape::Pointer(_, child)
                | Shape::Reference(_, _, child) => work.push(child),
                _ => {}
            }
        }
        used
    }

    pub(super) fn has_parameters(&self, ty: TypeId) -> bool {
        self.properties[ty.index()] & HAS_PARAMETERS != 0
    }

    pub(super) fn storage_has_parameters(&self, ty: TypeId) -> bool {
        use super::declarations::generics::{Argument, ConstArgument};

        if !self.has_parameters(ty) {
            return false;
        }
        if !self.present.projection_storage || !self.contains_projection(ty) {
            return true;
        }
        // Source types retain their projection and lifetime identities. Only
        // the representation walk can follow an already selected storage type.
        let mut pending = vec![ty];
        let mut seen = crate::fasthash::HashSet::default();
        while let Some(ty) = pending.pop() {
            if !self.has_parameters(ty) || !seen.insert(ty) {
                continue;
            }
            if !self.contains_projection(ty) {
                return true;
            }
            let arguments = match self.get(ty) {
                Shape::Projection(..) => {
                    let Some(storage) = self.revealed(ty) else {
                        return true;
                    };
                    pending.push(storage);
                    continue;
                }
                Shape::Tuple(children) => {
                    pending.extend(self.lists.get(children));
                    continue;
                }
                Shape::Reference(_, _, child)
                | Shape::Pointer(_, child)
                | Shape::Array(child, _)
                | Shape::Pattern(child, _)
                | Shape::Slice(child) => {
                    pending.push(child);
                    continue;
                }
                Shape::Function {
                    parameters, result, ..
                } => {
                    pending.extend(self.lists.get(parameters));
                    pending.push(result);
                    continue;
                }
                Shape::Item(_, signature, arguments, ..) => {
                    pending.push(signature);
                    arguments
                }
                Shape::Closure(_, signature, arguments, env) => {
                    pending.extend([signature, env]);
                    arguments
                }
                Shape::Aggregate(_, _, _, arguments) | Shape::Opaque(_, _, _, arguments) => {
                    arguments
                }
                _ => return true,
            };
            for &argument in self.arguments.get(arguments) {
                match argument {
                    Argument::Type(ty) => pending.extend(ty.concrete()),
                    Argument::Const(ConstArgument::Parameter(_)) => return true,
                    Argument::Const(_) => {}
                }
            }
        }
        false
    }

    pub(super) fn parameter(
        &mut self,
        def: super::DefId,
        sized: bool,
        copy: bool,
        clone: bool,
    ) -> TypeId {
        self.intern(Shape::Parameter(
            def,
            (u8::from(sized) * SIZED)
                | (u8::from(copy) * COPY)
                | (u8::from(copy || clone) * CLONE)
                | (u8::from(!copy) * NEEDS_DROP),
        ))
    }

    pub(super) fn opaque_return(
        &mut self,
        id: OpaqueId,
        regions: List,
        arguments: List,
        (copy, clone): (bool, bool),
    ) -> TypeId {
        let flags = SIZED
            | (u8::from(copy) * COPY)
            | (u8::from(copy || clone) * CLONE)
            | (u8::from(!copy) * NEEDS_DROP);
        self.intern(Shape::Opaque(id, flags, regions, arguments))
    }

    pub(super) fn reserve_projection_member(
        &mut self,
        member: super::DefId,
        definition: super::DefId,
        sized: bool,
        (copy, clone): (bool, bool),
    ) {
        let members = self.projections.ensure();
        members.members.insert(
            member,
            ProjectionMember {
                trait_def: definition,
                formal: None,
                properties: (u8::from(sized) * SIZED)
                    | (u8::from(!copy) * NEEDS_DROP)
                    | (u8::from(copy) * COPY)
                    | (u8::from(copy || clone) * CLONE),
                written_outlives: false,
            },
        );
    }

    pub(super) fn formal_projection(
        &mut self,
        member: super::DefId,
        application: super::declarations::traits::Application,
        family: (List, List),
    ) -> Result<TypeId, Missing> {
        let inputs = self.arguments.with_family(application.arguments, family);
        let formal = self.intern(Shape::Projection(
            member,
            application.subject,
            application.lifetimes,
            inputs,
        ));
        self.set_formal_projection(member, formal)?;
        Ok(formal)
    }

    pub(super) fn declaring_trait(&self, member: super::DefId) -> super::DefId {
        self.projections.indexed().members[&member].trait_def
    }

    pub(super) fn projection_header(
        &self,
        member: super::DefId,
    ) -> Option<(super::DefId, [bool; 3])> {
        let member = self.projections.get()?.members.get(&member)?;
        Some((
            member.trait_def,
            [SIZED, COPY, CLONE].map(|flag| member.properties & flag != 0),
        ))
    }

    fn projection_member_mut(
        &mut self,
        member: super::DefId,
    ) -> Result<&mut ProjectionMember, Missing> {
        self.projections
            .get_mut()
            .and_then(|projections| projections.members.get_mut(&member))
            .ok_or(Missing("projection member"))
    }

    pub(super) fn set_formal_projection(
        &mut self,
        member: super::DefId,
        ty: TypeId,
    ) -> Result<(), Missing> {
        self.projection_member_mut(member)?.formal = Some(ty);
        Ok(())
    }

    pub(super) fn has_projection_members(&self) -> bool {
        self.projections.get().is_some()
    }

    pub(super) fn record_projection_outlives(
        &mut self,
        member: super::DefId,
    ) -> Result<(), Missing> {
        // Region diagnostics run after the declaration solver releases its
        // result contracts. Keep the written bound's origin with the member.
        self.projection_member_mut(member)?.written_outlives = true;
        Ok(())
    }

    pub(super) fn projection_has_written_outlives(&self, member: super::DefId) -> bool {
        self.projections
            .get()
            .and_then(|table| table.members.get(&member))
            .is_some_and(|entry| entry.written_outlives)
    }

    pub(super) fn is_formal_projection(&self, member: super::DefId, ty: TypeId) -> bool {
        self.projections
            .get()
            .and_then(|table| table.members.get(&member))
            .and_then(|entry| entry.formal)
            == Some(ty)
    }

    pub(super) fn is_formal_projection_at(
        &self,
        member: super::DefId,
        ty: TypeId,
        depth: u32,
    ) -> Result<bool, Missing> {
        let Some(formal) = self
            .projections
            .get()
            .and_then(|projections| projections.members.get(&member))
            .ok_or(Missing("projection member"))?
            .formal
        else {
            return Ok(false);
        };
        if depth == 0 {
            return Ok(formal == ty);
        }
        let Shape::Projection(_, subject, lifetimes, arguments) = self.get(formal) else {
            unreachable!();
        };
        let Shape::Projection(_, actual_subject, actual_lifetimes, actual_args) = self.get(ty)
        else {
            unreachable!();
        };
        let (family_regions, family_args) = self.arguments.family_arguments(arguments);
        let (actual_family_regions, actual_family_args) =
            self.arguments.family_arguments(actual_args);
        let matches_regions = |expected, actual| {
            let expected = self.region_lists.get(expected);
            let actual = self.region_lists.get(actual);
            expected.len() == actual.len()
                && expected.iter().zip(actual).all(|(&formal, &actual)| {
                    super::regions::substitute::shift(formal, depth) == actual
                })
        };
        Ok(subject == actual_subject
            && self.arguments.trait_arguments(arguments)
                == self.arguments.trait_arguments(actual_args)
            && family_args == actual_family_args
            && matches_regions(lifetimes, actual_lifetimes)
            && matches_regions(family_regions, actual_family_regions))
    }

    pub(super) fn has_regions(&self, ty: TypeId) -> bool {
        self.properties[ty.index()] & HAS_REGIONS != 0
    }

    pub(super) fn well_formed(&self, id: TypeId) -> bool {
        self.properties[id.index()] & WELL_FORMED != 0
    }

    /// The element types whose sizedness `ty` needs to be well-formed and
    /// that are not sized without assumptions: array, slice and non-final
    /// tuple elements, also behind pointers and references. A scope's
    /// assumptions can supply these capabilities. Returns false when another
    /// part of `ty` is ill-formed, which no assumption repairs.
    pub(super) fn formation_sized_requirements(&self, ty: TypeId, out: &mut Vec<TypeId>) -> bool {
        let mut work = vec![ty];
        while let Some(ty) = work.pop() {
            if self.well_formed(ty) {
                continue;
            }
            match self.get(ty) {
                Shape::Array(element, _)
                | Shape::DependentArray(element, _)
                | Shape::Slice(element) => {
                    if !self.sized(element) {
                        out.push(element);
                    }
                    work.push(element);
                }
                Shape::Tuple(list) => {
                    let elements = self.lists.get(list);
                    if let Some((_, prefix)) = elements.split_last() {
                        out.extend(
                            prefix
                                .iter()
                                .copied()
                                .filter(|&element| !self.sized(element)),
                        );
                    }
                    work.extend_from_slice(elements);
                }
                Shape::Pointer(_, referent) | Shape::Reference(_, _, referent) => {
                    work.push(referent);
                }
                _ => return false,
            }
        }
        true
    }

    pub(super) fn sized(&self, id: TypeId) -> bool {
        self.properties[id.index()] & SIZED != 0
    }

    pub(super) fn general_register_value(&self, ty: TypeId) -> bool {
        use crate::numeric::FloatType;
        match self.get(ty) {
            Shape::Primitive(Primitive::Integer(kind)) => matches!(kind.width(), 16 | 32 | 64),
            Shape::Primitive(Primitive::Float(FloatType::F32 | FloatType::F64))
            | Shape::Function { .. } => true,
            Shape::Pointer(_, pointee) => self.thin_pointee(pointee),
            _ => false,
        }
    }

    pub(super) fn foreign_tail(&self, id: TypeId) -> bool {
        self.properties[id.index()] & (SIZED | FOREIGN_TAIL) == FOREIGN_TAIL
    }

    pub(super) fn thin_pointee(&self, id: TypeId) -> bool {
        self.properties[id.index()] & (SIZED | FOREIGN_TAIL) != 0
    }

    pub(super) fn retain_pointee_width(&mut self, ty: TypeId, tail: TypeId) {
        let mask = SIZED | FOREIGN_TAIL;
        // The shared flag describes a foreign tail only in unsized storage.
        // A Copy proof belongs to the type on which it was established.
        let flags = if self.sized(tail) {
            SIZED | (u8::from(self.has_nominal_copy_proof(ty)) * NOMINAL_COPY_PROOF)
        } else {
            u8::from(self.foreign_tail(tail)) * FOREIGN_TAIL
        };
        let properties = &mut self.properties[ty.index()];
        *properties = (*properties & !mask) | flags;
    }

    pub(super) fn function_io_sized(&self, id: TypeId) -> bool {
        self.properties[id.index()] & SIZED_FUNCTION_IO != 0
    }

    pub(super) fn existing_shape(&self, shape: Shape<TypeId>) -> Option<TypeId> {
        self.find_hashed_shape(self.hash.hash_one(shape), shape)
    }

    pub(super) fn intern(&mut self, shape: Shape<TypeId>) -> TypeId {
        let hash = self.hash.hash_one(shape);
        if let Some(id) = self.find_hashed_shape(hash, shape) {
            return id;
        }
        let id = TypeId::new(self.shapes.len());
        let properties = self.shape_properties(shape);
        if properties & HAS_PARAMETERS != 0
            && self.projections.get().is_some()
            && self.shape_contains_projection(shape)
            && let Some(table) = self.projections.get_mut()
        {
            let bits = &mut table.containing_types;
            let word = id.index() / 64;
            if word >= bits.len() {
                bits.resize(word + 1, 0);
            }
            bits[word] |= 1 << (id.index() % 64);
        }
        if matches!(shape, Shape::Opaque(..))
            || self.opaque_containing.get().is_some() && self.shape_contains_opaque(shape)
        {
            let bits = self.opaque_containing.ensure();
            let word = id.index() / 64;
            if word >= bits.len() {
                bits.resize(word + 1, 0);
            }
            bits[word] |= 1 << (id.index() % 64);
        }
        self.present.generic_aggregates |=
            matches!(shape, Shape::Aggregate(_, _, _, args) if args != List::EMPTY);
        self.present.aggregates |= id != UNIT
            && matches!(
                shape,
                Shape::Aggregate(..)
                    | Shape::Closure(..)
                    | Shape::Array(..)
                    | Shape::DependentArray(..)
                    | Shape::Tuple(_)
            );
        self.shapes.push(shape);
        self.properties.push(properties);
        let shapes = &self.shapes;
        let hasher = &self.hash;
        self.table
            .insert_unique(hash, id, |id| hasher.hash_one(shapes[id.index()]));
        id
    }

    pub(super) fn checkpoint(&self) -> TypeCheckpoint {
        TypeCheckpoint {
            publication_revision: self.publication_revision,
            shapes: self.shapes.len(),
            lists: self.lists.checkpoint(),
            regions: self.region_lists.checkpoint(),
            patterns: self
                .type_patterns
                .as_ref()
                .map_or(0, |patterns| patterns.checkpoint()),
            arguments: self.arguments.ordinary.checkpoint(),
            families: self.arguments.families.get().map_or(1, Lists::checkpoint),
            objects: self.object_bounds.get().map_or(1, Lists::checkpoint),
            has_aggregates: self.present.aggregates,
            has_generic_aggregates: self.present.generic_aggregates,
        }
    }

    #[expect(
        clippy::needless_pass_by_value,
        reason = "rewinding invalidates the saved table lengths, so a checkpoint must be consumed once"
    )]
    pub(super) fn rewind(&mut self, checkpoint: TypeCheckpoint) {
        // An on-demand declaration can publish canonical IDs during a probe.
        if checkpoint.publication_revision != self.publication_revision {
            return;
        }
        for index in (checkpoint.shapes..self.shapes.len()).rev() {
            let id = TypeId::new(index);
            if let Some(digests) = self.type_digests.get_mut() {
                digests.remove(&id);
            }
            let hash = self.hash.hash_one(self.shapes[index]);
            assert!(self.table.remove(hash, |other| *other == id));
        }
        self.shapes.truncate(checkpoint.shapes);
        self.properties.truncate(checkpoint.shapes);
        if let Some(projections) = self.projections.get_mut() {
            let bits = &mut projections.containing_types;
            bits.truncate(checkpoint.shapes.div_ceil(64));
            let remainder = checkpoint.shapes % 64;
            if remainder != 0
                && let Some(word) = bits.get_mut(checkpoint.shapes / 64)
            {
                *word &= (1 << remainder) - 1;
            }
        }
        if let Some(bits) = self.opaque_containing.get_mut() {
            bits.truncate(checkpoint.shapes.div_ceil(64));
            let remainder = checkpoint.shapes % 64;
            if remainder != 0
                && let Some(word) = bits.get_mut(checkpoint.shapes / 64)
            {
                *word &= (1 << remainder) - 1;
            }
        }
        self.lists.rewind(checkpoint.lists);
        self.region_lists.rewind(checkpoint.regions);
        if let Some(patterns) = &mut self.type_patterns {
            patterns.rewind(checkpoint.patterns);
        }
        if let Some(bounds) = self.object_bounds.get_mut() {
            bounds.rewind(checkpoint.objects);
        }
        if let Some(families) = self.arguments.families.get_mut() {
            families.rewind(checkpoint.families);
        }
        self.arguments.ordinary.rewind(checkpoint.arguments);
        self.present.aggregates = checkpoint.has_aggregates;
        self.present.generic_aggregates = checkpoint.has_generic_aggregates;
    }
    pub(super) fn set_aggregate_properties(
        &mut self,
        id: TypeId,
        (sized, foreign_tail): (bool, bool),
        copy: bool,
        clone: bool,
        needs_drop: bool,
    ) {
        let properties = WELL_FORMED
            | (u8::from(sized) * SIZED)
            | (u8::from(foreign_tail) * FOREIGN_TAIL)
            | (u8::from(copy) * COPY)
            | (u8::from(clone) * CLONE)
            | (u8::from(needs_drop) * NEEDS_DROP);
        let previous = self.properties[id.index()];
        let properties = properties | previous & HAS_PARAMETERS;
        let checked = if sized && previous & SIZED != 0 {
            previous & NOMINAL_COPY_PROOF
        } else {
            0
        };
        self.properties[id.index()] = if checked == 0 {
            properties
        } else {
            (properties & !NEEDS_DROP) | checked | COPY | CLONE
        } | previous & HAS_REGIONS;
        if previous & HAS_REGIONS != 0
            && let Shape::Aggregate(_, nominal, _, List::EMPTY) = self.get(id)
        {
            self.nominal_properties.insert(nominal, properties);
        }
    }

    pub(super) fn callable_layers(&self, mut ty: TypeId) -> (TypeId, u32) {
        let mut layers = 0u32;
        for _ in 0..128 {
            ty = match self.get(ty) {
                Shape::Reference(_, _, referent) => {
                    layers += 1;
                    referent
                }
                Shape::Opaque(..) => match self.revealed(ty) {
                    Some(hidden) if hidden != ty => hidden,
                    _ => break,
                },
                _ => break,
            };
        }
        (ty, layers)
    }

    pub(super) fn callable_leaf(&self, ty: TypeId) -> TypeId {
        self.callable_layers(ty).0
    }

    pub(super) fn callable_storage(&self, ty: TypeId) -> TypeId {
        if matches!(self.get(ty), Shape::Opaque(..)) {
            self.revealed(ty).unwrap_or(ty)
        } else {
            ty
        }
    }

    pub(super) fn captured_callable(&self, ty: TypeId) -> bool {
        matches!(self.get(self.callable_leaf(ty)), Shape::Closure(_, _, _, env) if env != UNIT)
    }

    pub(super) fn tuple_storage(&self, ty: TypeId) -> Option<(TypeId, List)> {
        let storage = match self.get(ty) {
            Shape::Closure(_, _, _, environment) => environment,
            _ => ty,
        };
        match self.get(storage) {
            Shape::Tuple(fields) => Some((storage, fields)),
            _ => None,
        }
    }

    pub(super) fn is_copy(&self, id: TypeId) -> bool {
        self.properties[id.index()] & COPY != 0
    }

    pub(super) fn is_clone(&self, id: TypeId) -> bool {
        self.properties[id.index()] & CLONE != 0
    }

    pub(super) fn retain_nominal_copy(&mut self, id: TypeId) {
        debug_assert!(matches!(self.get(id), Shape::Aggregate(..)));
        self.properties[id.index()] =
            (self.properties[id.index()] & !NEEDS_DROP) | NOMINAL_COPY_PROOF | COPY | CLONE;
    }

    pub(super) fn has_nominal_copy_proof(&self, id: TypeId) -> bool {
        self.properties[id.index()] & (SIZED | NOMINAL_COPY_PROOF) == SIZED | NOMINAL_COPY_PROOF
            && matches!(self.get(id), Shape::Aggregate(..))
    }

    pub(super) fn needs_drop(&self, id: TypeId) -> bool {
        self.properties[id.index()] & NEEDS_DROP != 0
    }

    // The caller cannot assume that a non-Copy opaque value leaves its
    // captured lifetimes unused during destruction, even if the revealed
    // storage needs no destructor.
    pub(super) fn opaque_drop_borrows(&self, ty: TypeId) -> bool {
        self.needs_drop(ty)
            && self.has_regions(ty)
            && (matches!(self.get(ty), Shape::Opaque(..))
                || self.opaque_storage.is_some()
                    && matches!(
                        self.get(ty),
                        Shape::Tuple(_) | Shape::Array(..) | Shape::Aggregate(..)
                    ))
    }

    pub(super) fn storage_needs_drop(&self, id: TypeId) -> bool {
        self.needs_drop(self.revealed(id).unwrap_or(id))
    }

    pub(super) fn refresh_properties(&mut self, id: TypeId) {
        let shape = self.get(id);
        let retained = matches!(shape, Shape::Aggregate(..))
            && self.sized(id)
            && self.properties[id.index()] & NOMINAL_COPY_PROOF != 0;
        let properties = self.shape_properties(shape);
        self.properties[id.index()] = if retained {
            (properties & !NEEDS_DROP) | NOMINAL_COPY_PROOF | COPY | CLONE
        } else {
            properties
        };
    }

    pub(super) fn contains_projection(&self, ty: TypeId) -> bool {
        self.projections
            .get()
            .and_then(|projections| projections.containing_types.get(ty.index() / 64))
            .is_some_and(|word| word & (1 << (ty.index() % 64)) != 0)
    }

    pub(super) fn contains_opaque(&self, ty: TypeId) -> bool {
        self.opaque_containing
            .get()
            .and_then(|bits| bits.get(ty.index() / 64))
            .is_some_and(|word| word & (1 << (ty.index() % 64)) != 0)
    }

    pub(super) fn for_each_type_argument(&self, list: List, mut visit: impl FnMut(TypeId)) {
        for &arg in self.arguments.get(list) {
            if let Argument::Type(term) = arg
                && let Some(inner) = term.concrete()
            {
                visit(inner);
            }
        }
    }

    pub(super) fn for_each_child(&self, ty: TypeId, mut visit: impl FnMut(Child)) {
        match self.get(ty) {
            Shape::Reference(_, _, inner)
            | Shape::Pointer(_, inner)
            | Shape::Slice(inner)
            | Shape::Array(inner, _)
            | Shape::DependentArray(inner, _) => visit(Child::Direct(inner)),
            Shape::Tuple(items) => {
                for &item in self.lists.get(items) {
                    visit(Child::Direct(item));
                }
            }
            Shape::Aggregate(_, _, _, args) => {
                self.for_each_type_argument(args, |inner| visit(Child::Direct(inner)));
            }
            Shape::Opaque(_, _, _, args) => visit(Child::Opaque(args)),
            Shape::Projection(_, base, _, args) => visit(Child::Projection(base, args)),
            Shape::Future(_, _, args) => visit(Child::Future(args)),
            Shape::Function {
                binders,
                parameters,
                result,
                ..
            } => visit(Child::Function(binders, parameters, result)),
            Shape::Pattern(inner, _) => visit(Child::Pattern(inner)),
            Shape::Object(_, bounds) => visit(Child::Object(bounds)),
            Shape::Item(_, signature, args, _) => visit(Child::Item(signature, args)),
            Shape::Closure(_, signature, args, env) => {
                visit(Child::Closure(signature, args, env));
            }
            Shape::Generator(_, item, args) => visit(Child::Generator(item, args)),
            Shape::Coroutine(_, args) => visit(Child::Coroutine(args)),
            Shape::Never | Shape::Primitive(_) | Shape::Parameter(..) | Shape::Foreign(_) => {}
        }
    }

    fn shape_contains_opaque(&self, shape: Shape<TypeId>) -> bool {
        let types = |list| {
            self.lists
                .get(list)
                .iter()
                .any(|&ty| self.contains_opaque(ty))
        };
        let arguments = |list| {
            self.arguments
                .get(list)
                .iter()
                .any(|argument| match *argument {
                    Argument::Type(ty) => ty.concrete().is_none_or(|id| self.contains_opaque(id)),
                    Argument::Const(_) => false,
                })
        };
        match shape {
            Shape::Opaque(..) => true,
            Shape::Projection(_, base, _, args) => {
                self.contains_opaque(base)
                    || arguments(args)
                    || arguments(self.arguments.family_arguments(args).1)
            }
            Shape::Object(_, bounds) => self.object_bound_list(bounds).iter().any(|bound| {
                bound
                    .inputs()
                    .is_some_and(|inputs| arguments(inputs.arguments))
                    || bound.result().is_some_and(|ty| self.contains_opaque(ty))
            }),
            Shape::Aggregate(_, _, _, args)
            | Shape::Future(_, _, args)
            | Shape::Coroutine(_, args) => arguments(args),
            Shape::Generator(_, item, args) => self.contains_opaque(item) || arguments(args),
            Shape::Item(_, signature, args, _) => {
                self.contains_opaque(signature) || arguments(args)
            }
            Shape::Closure(_, signature, args, env) => {
                self.contains_opaque(signature) || self.contains_opaque(env) || arguments(args)
            }
            Shape::Function {
                parameters, result, ..
            } => self.contains_opaque(result) || types(parameters),
            Shape::Tuple(list) => types(list),
            Shape::Pointer(_, child)
            | Shape::Reference(_, _, child)
            | Shape::Array(child, _)
            | Shape::DependentArray(child, _)
            | Shape::Pattern(child, _)
            | Shape::Slice(child) => self.contains_opaque(child),
            _ => false,
        }
    }

    fn shape_contains_projection(&self, shape: Shape<TypeId>) -> bool {
        use super::declarations::generics::Argument;
        let types = |list| {
            self.lists
                .get(list)
                .iter()
                .any(|&ty| self.contains_projection(ty))
        };
        let arguments = |list| {
            self.arguments.get(list).iter().any(|argument| {
                matches!(*argument, Argument::Type(ty) if ty.may_contain_projection(self))
            })
        };
        match shape {
            Shape::Projection(..) => true,
            Shape::Object(_, bounds) => self.object_bound_list(bounds).iter().any(|bound| {
                bound
                    .inputs()
                    .is_some_and(|inputs| arguments(inputs.arguments))
                    || bound
                        .result()
                        .is_some_and(|ty| self.contains_projection(ty))
            }),
            Shape::Aggregate(_, _, _, args) | Shape::Opaque(_, _, _, args) => arguments(args),
            Shape::Item(_, signature, args, _) => {
                self.contains_projection(signature) || arguments(args)
            }
            Shape::Closure(_, signature, args, env) => {
                self.contains_projection(signature)
                    || self.contains_projection(env)
                    || arguments(args)
            }
            Shape::Function {
                parameters, result, ..
            } => self.contains_projection(result) || types(parameters),
            Shape::Tuple(list) => types(list),
            Shape::Pointer(_, child)
            | Shape::Reference(_, _, child)
            | Shape::Array(child, _)
            | Shape::DependentArray(child, _)
            | Shape::Pattern(child, _)
            | Shape::Slice(child) => self.contains_projection(child),
            _ => false,
        }
    }

    fn argument_properties(&self, arguments: List) -> u8 {
        use super::declarations::generics::{Argument, ConstArgument};
        self.arguments.get(arguments).iter().fold(0, |flags, arg| {
            flags
                | match *arg {
                    Argument::Type(ty) => {
                        let inherited = HAS_PARAMETERS | HAS_REGIONS;
                        ty.concrete()
                            .map_or(inherited, |ty| self.properties[ty.index()] & inherited)
                    }
                    Argument::Const(ConstArgument::Parameter(_)) => HAS_PARAMETERS,
                    Argument::Const(_) => 0,
                }
        })
    }

    fn shape_properties(&self, shape: Shape<TypeId>) -> u8 {
        let inherited = HAS_REGIONS | HAS_PARAMETERS;
        let mut properties = COPY | CLONE;
        let (valid, sized) = match shape {
            Shape::Foreign(_) => return WELL_FORMED | FOREIGN_TAIL,
            Shape::Primitive(Primitive::Str) => {
                properties = 0;
                (true, false)
            }
            Shape::Parameter(_, flags) => return WELL_FORMED | HAS_PARAMETERS | flags,
            Shape::Object(region, bounds) => {
                properties = NEEDS_DROP | (u8::from(region != Region::Static) * HAS_REGIONS);
                for &bound in self.object_bound_list(bounds) {
                    if let ObjectBound::SelfOutlives(region) = bound {
                        properties |= u8::from(region != Region::Static) * HAS_REGIONS;
                    }
                    if let Some(inputs) = bound.inputs() {
                        properties |= self.argument_properties(inputs.arguments)
                            | (u8::from(inputs.lifetimes != List::EMPTY) * HAS_REGIONS);
                    }
                    if let Some(result) = bound.result() {
                        properties |= self.properties[result.index()] & inherited;
                    }
                }
                (true, false)
            }
            Shape::Opaque(_, flags, regions, arguments) => {
                return WELL_FORMED
                    | flags
                    | self.argument_properties(arguments)
                    | (u8::from(regions != List::EMPTY) * HAS_REGIONS);
            }
            Shape::Generator(_, item, arguments) => {
                return WELL_FORMED
                    | SIZED
                    | (self.properties[item.index()] & inherited)
                    | self.argument_properties(arguments);
            }
            Shape::Future(_, regions, arguments) => {
                return WELL_FORMED
                    | SIZED
                    | NEEDS_DROP
                    | self.argument_properties(arguments)
                    | (u8::from(regions != List::EMPTY) * HAS_REGIONS);
            }
            Shape::Coroutine(_, arguments) => {
                return WELL_FORMED | SIZED | self.argument_properties(arguments);
            }
            Shape::Projection(member, subject, regions, arguments) => {
                let (family_regions, family_arguments) = self.arguments.family_arguments(arguments);
                return WELL_FORMED
                    | HAS_PARAMETERS
                    | self.projections.indexed().members[&member].properties
                    | (self.properties[subject.index()] & HAS_REGIONS)
                    | (self.argument_properties(arguments) & HAS_REGIONS)
                    | (self.argument_properties(family_arguments) & HAS_REGIONS)
                    | (u8::from(regions != List::EMPTY || family_regions != List::EMPTY)
                        * HAS_REGIONS);
            }
            Shape::Tuple(list) => {
                let children = self.lists.get(list);
                let common = children
                    .iter()
                    .fold(WELL_FORMED | COPY | CLONE, |flags, ty| {
                        merge_properties(flags, self.properties[ty.index()])
                    });
                properties = common & (COPY | CLONE | inherited | NEEDS_DROP);
                let valid = common & WELL_FORMED != 0
                    && children
                        .split_last()
                        .is_none_or(|(_, rest)| rest.iter().all(|&ty| self.sized(ty)));
                if children.last().is_some_and(|&ty| self.foreign_tail(ty)) {
                    properties |= FOREIGN_TAIL;
                }
                (valid, children.last().is_none_or(|&ty| self.sized(ty)))
            }
            Shape::Array(ty, length) => {
                properties = self.properties[ty.index()] & (COPY | CLONE | inherited);
                if length != [0, 0] {
                    properties |= self.properties[ty.index()] & NEEDS_DROP;
                }
                (self.well_formed(ty) && self.sized(ty), true)
            }
            Shape::DependentArray(ty, _) => {
                properties = HAS_PARAMETERS
                    | self.properties[ty.index()] & (COPY | CLONE | inherited | NEEDS_DROP);
                (self.well_formed(ty) && self.sized(ty), true)
            }
            Shape::Slice(ty) => {
                properties = self.properties[ty.index()] & (inherited | NEEDS_DROP);
                (self.well_formed(ty) && self.sized(ty), false)
            }
            Shape::Pointer(_, ty) => {
                properties |= self.properties[ty.index()] & inherited;
                (self.well_formed(ty), true)
            }
            Shape::Pattern(base, _) => return self.properties[base.index()],
            Shape::Reference(mutable, _, ty) => {
                properties = if mutable {
                    HAS_REGIONS
                } else {
                    HAS_REGIONS | COPY | CLONE
                };
                properties |= self.properties[ty.index()] & HAS_PARAMETERS;
                (self.well_formed(ty), true)
            }
            Shape::Aggregate(_, nominal, regions, arguments) => {
                let region = if regions == List::EMPTY {
                    0
                } else {
                    HAS_REGIONS
                };
                if arguments != List::EMPTY {
                    return WELL_FORMED | SIZED | region | self.argument_properties(arguments);
                }
                if region == 0 {
                    return WELL_FORMED | SIZED;
                }
                return self
                    .nominal_properties
                    .get(&nominal)
                    .copied()
                    .unwrap_or(WELL_FORMED | SIZED)
                    | region;
            }
            Shape::Function {
                parameters, result, ..
            } => {
                let common = self
                    .lists
                    .get(parameters)
                    .iter()
                    .fold(self.properties[result.index()], |flags, &ty| {
                        merge_properties(flags, self.properties[ty.index()])
                    });
                properties |= common & inherited;
                if common & SIZED != 0 {
                    properties |= SIZED_FUNCTION_IO;
                }
                (common & WELL_FORMED != 0, true)
            }
            Shape::Item(_, signature, arguments, ..) => {
                properties |= self.properties[signature.index()] & inherited;
                properties |= self.argument_properties(arguments);
                (true, true)
            }
            Shape::Closure(_, signature, arguments, env) => {
                properties |= self.properties[signature.index()] & inherited;
                properties = (properties & inherited)
                    | self.properties[env.index()] & (COPY | CLONE | inherited | NEEDS_DROP);
                properties |= self.argument_properties(arguments);
                (true, true)
            }
            _ => (true, true),
        };
        properties | (u8::from(valid) * WELL_FORMED) | (u8::from(sized) * SIZED)
    }
}

fn merge_properties(left: u8, right: u8) -> u8 {
    (left & right) | ((left | right) & (HAS_REGIONS | NEEDS_DROP | HAS_PARAMETERS))
}

#[cfg(test)]
mod opaque_summary_tests {
    use super::*;

    #[test]
    fn shared_dag_opaque_summary_and_rewind() {
        let mut types = Types::default();
        let mut plain = Primitive::Integer(IntType::U8).ty();
        for _ in 0..24 {
            let list = types.lists.intern(&[plain, plain]);
            plain = types.intern(Shape::Tuple(list));
        }
        assert!(!types.contains_opaque(plain));

        let checkpoint = types.checkpoint();
        let opaque = types.intern(Shape::Opaque(
            OpaqueId {
                owner: super::super::DefId::new(1),
                index: 0,
            },
            0,
            List::EMPTY,
            List::EMPTY,
        ));
        let mut with_opaque = opaque;
        for _ in 0..24 {
            let list = types.lists.intern(&[with_opaque, with_opaque]);
            with_opaque = types.intern(Shape::Tuple(list));
        }
        assert!(types.contains_opaque(opaque));
        assert!(types.contains_opaque(with_opaque));
        assert!(!types.contains_opaque(plain));

        types.rewind(checkpoint);
        let after_rewind = types.intern(Shape::Tuple(types.lists.intern(&[plain, plain])));
        assert!(!types.contains_opaque(after_rewind));
    }
}
