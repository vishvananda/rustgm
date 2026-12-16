use crate::literal::{Literal, number::IntType};
use crate::names::types::FactResult;
use crate::source::output_index;
use crate::syntax::configuration::NameAttribute;
use crate::syntax::items::{FieldName, ItemKind, Shape as Form};
use crate::token_tree::{Delimiter, TreeId, TreeKind};
use std::ops::Range;

use super::declarations::generics::Argument;
use super::store::{List, Primitive, Shape};
use super::terms::{Term, Terms};
use super::{
    Checker, Children, DefId, FileId, Graph, HashMap, HashSet, Missing, Namespace, NodeId,
    NonZeroU32, Region, Result, Site, Syntax, TypeId, TypedCrate, Types, equality, instances,
    layout, regions, store,
};
use crate::names::{Access, Kind};

mod applications;
mod fields;
mod interior;
mod library_record;
mod option;
mod ordering;
pub(super) use applications::{ApplicationWork, StorageProperties};
pub(super) use fields::FieldDeclarations;
pub(super) use interior::InteriorMutability;

#[derive(Clone, Copy, Default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "record all written repr hints before checking for conflicting representations"
)]
pub(super) struct Repr {
    pub(super) c: bool,
    pub(super) rust: bool,
    pub(super) transparent: bool,
    pub(super) simd: bool,
    pub(super) simd_limit: u16,
    pub(super) packed: u32,
    pub(super) align: u32,
    pub(super) integer: Option<IntType>,
}

#[cfg(test)]
const _: () = assert!(std::mem::size_of::<Repr>() == 16);
pub(super) const MAX_SIMD_LANES: u16 = 32768;

pub(super) struct VariantProperties {
    pub(super) open_enum: bool,
    pub(super) integer_cast: bool,
    pub(super) fieldless: bool,
}

pub(super) struct Derives {
    pub(super) copy: bool,
    pub(super) clone: bool,
    pub(super) equality: u8,
}

pub(super) struct Discriminants {
    pub(super) explicit: bool,
    pub(super) discr_start: Option<NonZeroU32>,
}

pub(super) struct Nominal {
    pub(super) source: Site,
    pub(super) ty: TypeId,
    pub(super) variants: Range<u32>,
    pub(super) repr: Repr,
    pub(super) is_enum: bool,
    pub(super) variants_info: VariantProperties,
    pub(super) is_union: bool,
    pub(super) projected_fields: bool,
    pub(super) derives: Derives,
    pub(super) discriminants: Discriminants,
    pub(super) constructor: Option<DefId>,
}

pub(super) struct Variant {
    pub(super) source: Site,
    pub(super) owner: u32,
    pub(super) fields: Range<u32>,
    pub(super) form: Form,
    pub(super) expression: Option<NodeId>,
}

#[derive(Clone, Copy)]
pub(super) struct Field {
    pub(super) ty: TypeId,
    pub(super) access: Access,
    pub(super) name: Option<FieldName>,
}

pub(super) fn has_independent_reference_region(types: &Types, field: TypeId) -> bool {
    matches!(types.get(field), Shape::Reference(_, Region::Bound { depth: 0, .. }, referent)
        if !types.has_regions(referent) && !types.has_parameters(referent))
}

// A stored field without a type still needs the owner's substitutions.
// A declaration without a slot can use its original type directly.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum AppliedField {
    Declared,
    Deferred,
    Resolved(TypeId),
}

impl AppliedField {
    pub(super) fn resolved(self) -> Option<TypeId> {
        if let Self::Resolved(ty) = self {
            Some(ty)
        } else {
            None
        }
    }
}

#[derive(Default)]
pub(super) struct Aggregates {
    pub(super) nominals: Vec<Nominal>,
    pub(super) variants: Vec<Variant>,
    pub(super) fields: Vec<Field>,
    pub(super) constructors: HashMap<DefId, (TypeId, u32)>,
    pub(super) destructors: HashMap<u32, DefId>,
    pub(super) drop_arguments: HashMap<u32, Box<[u32]>>,
    pub(super) drop_may_dangle: Option<Box<HashMap<u32, Box<[u32]>>>>,
    pub(super) discriminants: Vec<[u8; 16]>,
    pub(super) restrictions: HashMap<u32, ScalarRestriction>,
    pub(super) prelude_option: Option<NonZeroU32>,
    pub(super) atomic_nominal: Option<NonZeroU32>,
    pub(super) unsafe_cell: Option<DefId>,
    owned_box: Option<DefId>,
    pub(super) manually_drop_nominal: Option<NonZeroU32>,
    pub(super) phantom_data: Option<DefId>,
    pub(super) slice_iter_nominal: Option<NonZeroU32>,
    pub(super) has_unparameterized_projected_fields: bool,
    pub(super) has_projected_fields: bool,
    pub(super) unsizing_preserved_arguments: HashMap<u32, Box<[u32]>>,
    applied_fields: HashMap<TypeId, u32>,
    // Each nominal indexes fields requiring substitution or normalization.
    // Applications share that index and allocate only the indexed slots.
    application_field_ranges: HashMap<u32, Range<u32>>,
    application_field_ids: Vec<u32>,
    application_field_slots: Vec<Option<NonZeroU32>>,
    field_types: Vec<Option<TypeId>>,
}

#[derive(Default)]
pub(super) struct ScalarRestriction {
    pub(super) start: Option<u128>,
    pub(super) end: Option<u128>,
    pub(super) non_null: bool,
}

impl Aggregates {
    pub(super) fn new(
        unsafe_cell: Option<DefId>,
        owned_box: Option<DefId>,
        phantom_data: Option<DefId>,
    ) -> Self {
        Self {
            unsafe_cell,
            owned_box,
            phantom_data,
            ..Self::default()
        }
    }

    pub(super) fn may_dangle(&self, nominal: u32) -> Option<&[u32]> {
        self.drop_may_dangle
            .as_ref()?
            .get(&nominal)
            .map(Box::as_ref)
    }

    pub(super) fn is_owned_box(&self, def: DefId) -> bool {
        self.owned_box == Some(def)
    }

    pub(super) fn destruction_type(&self, types: &Types, ty: TypeId) -> TypeId {
        let ty = types.revealed(ty).unwrap_or(ty);
        match types.get(ty) {
            Shape::Aggregate(_, id, _, List::EMPTY) => self.nominals[id as usize].ty,
            _ => ty,
        }
    }

    pub(super) fn box_storage(&self, types: &Types, owner: TypeId) -> Option<(u32, TypeId)> {
        let Shape::Aggregate(def, nominal, _, arguments) = types.get(owner) else {
            return None;
        };
        if !self.is_owned_box(def) {
            return None;
        }
        let Argument::Type(payload) = *types.arguments.get(arguments).first()? else {
            return None;
        };
        let field = self.variants(nominal).first()?.fields.clone().next()?;
        Some((field, payload.concrete()?))
    }

    pub(super) fn forwarded_record_field(
        &self,
        types: &Types,
        nominal: u32,
        ty: TypeId,
    ) -> Option<(DefId, u32)> {
        let outer = &self.nominals[nominal as usize];
        let Shape::Aggregate(_, _, regions, arguments) = types.get(outer.ty) else {
            unreachable!();
        };
        let Shape::Aggregate(child, inner, lifetimes, args) = types.get(ty) else {
            return None;
        };
        // Each slot keeps its index through the by-value field.
        (!outer.is_enum
            && !self.nominals[inner as usize].is_enum
            && regions != List::EMPTY
            && arguments != List::EMPTY
            && lifetimes == regions
            && args == arguments)
            .then_some((child, inner))
    }

    pub(super) fn discriminant(&self, variant: u32) -> u128 {
        let nominal = &self.nominals[self.variants[variant as usize].owner as usize];
        let ordinal = variant - nominal.variants.start;
        nominal.discriminants.discr_start.map_or_else(
            || u128::from(ordinal),
            |start| u128::from_le_bytes(self.discriminants[(start.get() - 1 + ordinal) as usize]),
        )
    }

    pub(super) fn discriminant_kind(&self, types: &Types, ty: TypeId) -> Option<IntType> {
        match types.get(ty) {
            Shape::Aggregate(_, nominal, ..) if self.nominals[nominal as usize].is_enum => Some(
                self.nominals[nominal as usize]
                    .repr
                    .integer
                    .unwrap_or(IntType::Isize),
            ),
            Shape::Parameter(..) | Shape::Projection(..) | Shape::Opaque(..) => None,
            _ => Some(IntType::U8),
        }
    }

    pub(super) fn variants(&self, index: u32) -> &[Variant] {
        &self.variants[self.nominals[index as usize].variants.as_usize()]
    }

    pub(super) fn variant_count(&self, types: &Types, mut ty: TypeId) -> u64 {
        loop {
            match types.get(ty) {
                Shape::Aggregate(_, nominal, ..) => return self.variants(nominal).len() as u64,
                Shape::Pattern(base, _) => ty = base,
                _ => return 0,
            }
        }
    }

    pub(super) fn struct_tail(&self, nominal: u32) -> Option<u32> {
        let item = &self.nominals[nominal as usize];
        if item.is_enum || item.is_union {
            return None;
        }
        self.variants(nominal).first()?.fields.clone().next_back()
    }

    pub(super) fn is_union(&self, types: &Types, ty: TypeId) -> bool {
        matches!(types.get(ty), Shape::Aggregate(_, nominal, ..) if self.nominals[nominal as usize].is_union)
    }

    pub(super) fn copy_inputs<'a>(
        &'a self,
        types: &'a Types,
        ty: TypeId,
    ) -> Option<impl Iterator<Item = TypeId> + 'a> {
        let Shape::Aggregate(_, id, _, arguments) = types.get(ty) else {
            return None;
        };
        if !self.nominals[id as usize].derives.copy {
            return None;
        }
        let check_arguments = self
            .slice_iter_nominal
            .is_none_or(|owner| owner.get() != id + 1);
        let arguments = types
            .arguments
            .get(arguments)
            .iter()
            .filter_map(move |argument| match *argument {
                Argument::Type(arg) if check_arguments => arg.concrete(),
                _ => None,
            });
        let fields = self.variants(id).iter().flat_map(move |variant| {
            variant
                .fields
                .clone()
                .map(move |field| self.field_type(ty, field))
        });
        Some(fields.chain(arguments))
    }

    pub(super) fn fields(&self, variant: &Variant) -> &[Field] {
        &self.fields[variant.fields.as_usize()]
    }

    pub(super) fn field_type(&self, owner: TypeId, field: u32) -> TypeId {
        self.applied_field(owner, field)
            .resolved()
            .unwrap_or(self.fields[field as usize].ty)
    }

    pub(super) fn has_applied_fields(&self, owner: TypeId) -> bool {
        self.applied_fields.contains_key(&owner)
    }

    fn uses_applied_fields(&self, nominal: u32, arguments: List) -> bool {
        arguments != List::EMPTY || self.nominals[nominal as usize].projected_fields
    }

    fn index_application_fields(&mut self, types: &Types, nominal: u32) -> FactResult<Range<u32>> {
        if let Some(range) = self.application_field_ranges.get(&nominal) {
            return Ok(range.clone());
        }
        let variants = self.variants(nominal);
        let fields = variants
            .first()
            .zip(variants.last())
            .map_or(0..0, |(first, last)| first.fields.start..last.fields.end);
        let start = output_index(self.application_field_ids.len())?;
        let projected = self.nominals[nominal as usize].projected_fields;
        for field in fields {
            let ty = self.fields[field as usize].ty;
            if types.has_parameters(ty)
                || types.has_regions(ty)
                || projected && types.contains_projection(ty)
            {
                let slot = output_index(self.application_field_ids.len())? - start;
                if field as usize >= self.application_field_slots.len() {
                    self.application_field_slots
                        .resize(field as usize + 1, None);
                }
                self.application_field_slots[field as usize] = NonZeroU32::new(slot + 1);
                self.application_field_ids.push(field);
            }
        }
        let range = start..output_index(self.application_field_ids.len())?;
        self.application_field_ranges.insert(nominal, range.clone());
        Ok(range)
    }

    pub(super) fn application_fields(&self, nominal: u32) -> &[u32] {
        let range = self.application_field_ranges[&nominal].as_usize();
        &self.application_field_ids[range]
    }

    fn applied_field_slot(&self, owner: TypeId, field: u32) -> Option<usize> {
        let offset = self
            .application_field_slots
            .get(field as usize)
            .copied()
            .flatten()?;
        let &start = self.applied_fields.get(&owner)?;
        Some(start as usize + (offset.get() - 1) as usize)
    }

    pub(super) fn applied_field(&self, owner: TypeId, field: u32) -> AppliedField {
        let Some(slot) = self.applied_field_slot(owner, field) else {
            return AppliedField::Declared;
        };
        self.field_types[slot].map_or(AppliedField::Deferred, AppliedField::Resolved)
    }

    pub(super) fn cache_field_type(
        &mut self,
        owner: TypeId,
        field: u32,
        ty: TypeId,
    ) -> FactResult<()> {
        let slot = self
            .applied_field_slot(owner, field)
            .ok_or(Missing("applied aggregate field"))?;
        self.field_types[slot] = Some(ty);
        Ok(())
    }
}

pub(super) trait ArenaRange {
    fn as_usize(&self) -> Range<usize>;
}

impl ArenaRange for Range<u32> {
    fn as_usize(&self) -> Range<usize> {
        self.start as usize..self.end as usize
    }
}

#[derive(Default)]
struct ConstructorWork {
    parameters: Vec<TypeId>,
    regions: super::regions::types::Walk,
}

#[derive(Default)]
pub(super) struct AggregateDeclarations {
    source_nominals: Range<usize>,
    attributes: HashMap<Site, Vec<(Site, NameAttribute)>>,
    variant_defs: HashMap<Site, Constructors>,
    pending_constructors: Vec<(DefId, TypeId, u32)>,
    deferred_fields: Option<Vec<Site>>,
}

#[derive(Default)]
struct Constructors {
    type_: Option<DefId>,
    value: Option<DefId>,
}

impl AggregateDeclarations {
    pub(super) fn complete_all(
        mut self,
        checker: &mut Checker<'_>,
        terms: &mut Terms,
        facts: &mut Vec<(Site, Term)>,
    ) -> Result<Vec<(DefId, TypeId, u32)>> {
        // Explicit declarations only need the reserved nominal identity.
        // Complete fields and their synthesized constructors once those
        // declarations and the field annotations' aliases are available.
        for index in self.source_nominals.clone() {
            let nominal = &checker.typed.aggregates.nominals[index];
            let Shape::Aggregate(def, _, _, _) = checker.typed.types.get(nominal.ty) else {
                unreachable!()
            };
            let Syntax::Item(item, _) = checker.syntax(nominal.source) else {
                unreachable!()
            };
            let file = checker.graph.modules.file(nominal.source.file);
            let item = file.arena.items.records[item.0 as usize].clone();
            let (source, ty) = (nominal.source, nominal.ty);
            if self.deferred_fields.is_none() {
                checker.complete_nominal_predicates(def, source, &item)?;
            }
            self.complete(checker, def, ty, &item.kind, terms, facts)?;
        }
        self.finish(checker)
    }

    pub(super) fn defer_fields(&mut self) {
        self.deferred_fields = Some(Vec::new());
    }

    fn finish(self, checker: &mut Checker<'_>) -> Result<Vec<(DefId, TypeId, u32)>> {
        if let Some(annotations) = self.deferred_fields {
            checker.pending_fields = Some(Box::new(FieldDeclarations::new(
                annotations,
                self.pending_constructors,
                &checker.typed.aggregates,
                self.source_nominals,
            )));
            return Ok(Vec::new());
        }
        if checker.listing.semantics
            && checker.generics.has_parameter_defaults()
            && checker.has_trait_predicates()
        {
            // The semantic table records default proofs before synthesized
            // constructor signatures. Type-level queries take the path above.
            return Ok(self.pending_constructors);
        }
        Self::finish_constructors(checker, self.pending_constructors)?;
        Ok(Vec::new())
    }

    pub(super) fn finish_constructors(
        checker: &mut Checker<'_>,
        constructors: Vec<(DefId, TypeId, u32)>,
    ) -> FactResult<()> {
        let mut work = ConstructorWork::default();
        for (def, result, variant) in constructors {
            Self::finish_constructor(checker, def, result, variant, &mut work);
        }
        checker.finish_scoped_constant_types()?;
        Ok(())
    }

    fn finish_constructor(
        checker: &mut Checker<'_>,
        def: DefId,
        result: TypeId,
        variant: u32,
        work: &mut ConstructorWork,
    ) {
        let ConstructorWork {
            parameters,
            regions,
        } = work;
        let typed = &mut checker.typed;
        let variant = &typed.aggregates.variants[variant as usize];
        parameters.clear();
        parameters.extend(
            typed
                .aggregates
                .fields(variant)
                .iter()
                .map(|field| field.ty),
        );
        let parameters = typed.types.lists.intern(parameters);
        let Shape::Aggregate(owner, _, _, _) = typed.types.get(result) else {
            unreachable!()
        };
        let binders = typed.contracts.arities.get(&owner).copied().unwrap_or(0);
        let signature = typed.types.intern(Shape::Function {
            binders,
            parameters,
            result,
            unsafe_: false,
            abi: super::store::Abi::Rust,
            variadic: false,
        });
        let range = checker.generics.range(owner);
        if !range.is_empty()
            || typed.types.contains_projection(signature)
            || checker.graph.source_client()
        {
            typed.templates.insert(
                def,
                instances::Template::new(
                    checker.generics.parameters[range]
                        .iter()
                        .map(|parameter| parameter.def),
                ),
            );
        }
        if checker.flow.regions {
            typed.contracts.constructors.push((def, signature));
            if binders != 0 {
                // All nominal lifetimes occur in the result, but only
                // this variant's fields can tie them to an input.
                let mut early: Vec<_> = (0..binders)
                    .map(|index| super::regions::EarlyParameter {
                        index,
                        input: false,
                        output: true,
                    })
                    .collect();
                for &field in typed.types.lists.get(parameters) {
                    if typed.types.has_regions(field) {
                        for &region in &regions.summary(typed, field).free {
                            if let Region::Bound { depth: 0, index } = region
                                && let Some(parameter) = early.get_mut(index as usize)
                            {
                                parameter.input = true;
                            }
                        }
                    }
                }
                if regions.exhausted {
                    for parameter in &mut early {
                        parameter.input = true;
                    }
                    regions.clear();
                }
                typed.contracts.signatures.insert(
                    def,
                    super::regions::Signature {
                        predicates: Vec::new(),
                        early,
                    },
                );
            }
        }
        if checker.listing.semantics {
            checker.retain_captured_signature(def, signature);
        }
        let typed = &mut checker.typed;
        let item = typed
            .types
            .intern(Shape::Item(def, signature, List::EMPTY, List::EMPTY));
        typed.definitions[def.index()] = Some(item);
    }

    pub(super) fn reserve(checker: &mut Checker<'_>) -> Result<Self> {
        let mut result = Self::default();
        let first = checker.typed.aggregates.nominals.len();
        let source_order;
        let mut definitions = checker.graph.aggregate_definitions.as_slice();
        if checker.typed.source_constant_ids.is_some() {
            // Rigid nominal identities reserve their slots before applications
            // whose type or const inputs can still demand another declaration.
            source_order = definitions
                .iter()
                .copied()
                .filter(|&def| !checker.parameterized(def))
                .chain(
                    definitions
                        .iter()
                        .copied()
                        .filter(|&def| checker.parameterized(def)),
                )
                .collect::<Vec<_>>();
            definitions = &source_order;
        }
        for &id in definitions {
            let def = checker.graph.def(id);
            let source = def.site.ok_or(Missing("local definition site"))?;
            if matches!(def.kind, Kind::Constructor | Kind::Variant) {
                // A unit or tuple variant has separate type and value names.
                // Both select the same variant, with the value definition
                // providing the function-item identity when it has arguments.
                let constructors = result.variant_defs.entry(source).or_default();
                match def.namespace {
                    Namespace::Type => constructors.type_ = Some(id),
                    Namespace::Value => constructors.value = Some(id),
                    _ => unreachable!(),
                }
            }
            if !matches!(def.kind, Kind::Struct | Kind::Enum) {
                continue;
            }
            let Syntax::Item(item, _) = checker.syntax(source) else {
                continue;
            };
            let item =
                &checker.graph.modules.file(source.file).arena.items.records[item.0 as usize];
            if !matches!(
                item.kind,
                ItemKind::Struct(..) | ItemKind::Enum(..) | ItemKind::Union(..)
            ) {
                continue;
            }
            let index = u32::try_from(checker.typed.aggregates.nominals.len())?;
            let arity = checker
                .typed
                .contracts
                .arities
                .get(&id)
                .copied()
                .unwrap_or(0);
            let regions: Vec<_> = (0..arity)
                .map(|index| Region::Bound { depth: 0, index })
                .collect();
            let ty = if checker.parameterized(id) {
                for slot in checker.generics.range(id) {
                    checker.reserve_rigid_parameter(slot)?;
                }
                let arguments = checker.rigid_arguments(id)?;
                let types = &mut checker.typed.types;
                let arguments = types.arguments.intern(&arguments);
                let regions = types.region_lists.intern(&regions);
                types.intern(Shape::Aggregate(id, index, regions, arguments))
            } else {
                checker.typed.types.aggregate(id, index, &regions)
            };
            checker.typed.aggregates.nominals.push(Nominal {
                source,
                ty,
                variants: 0..0,
                repr: Repr::default(),
                is_enum: def.kind == Kind::Enum,
                variants_info: VariantProperties {
                    open_enum: false,
                    integer_cast: false,
                    fieldless: false,
                },
                is_union: matches!(item.kind, ItemKind::Union(..)),
                projected_fields: false,
                derives: Derives {
                    copy: false,
                    clone: false,
                    equality: 0,
                },
                discriminants: Discriminants {
                    explicit: false,
                    discr_start: None,
                },
                constructor: None,
            });
            if checker
                .graph
                .role(crate::names::source_bindings::Role::ManuallyDrop)
                == Some(id)
            {
                checker.typed.aggregates.manually_drop_nominal = NonZeroU32::new(index + 1);
            }
            checker.typed.definitions[id.index()] = Some(ty);
            checker.record(source, ty, None);
        }
        result.source_nominals = first..checker.typed.aggregates.nominals.len();
        for (file, data) in checker.graph.modules.files.iter().enumerate() {
            for &(node, attr) in &data.configuration.name_attributes {
                if matches!(
                    attr,
                    NameAttribute::Representation(_)
                        | NameAttribute::SimdLaneLimit(_)
                        | NameAttribute::Derive { .. }
                        | NameAttribute::ScalarRange { .. }
                        | NameAttribute::NonNullGuarantee
                ) {
                    let owner = Site {
                        file: FileId::new(file),
                        node,
                    };
                    if let Some(item) = checker.graph.unwrapped(owner) {
                        let nominal = match checker.syntax(item) {
                            Syntax::Item(id, _) => matches!(
                                data.arena.items.records[id.0 as usize].kind,
                                ItemKind::Struct(..) | ItemKind::Enum(..) | ItemKind::Union(..),
                            ),
                            _ => false,
                        };
                        if !nominal && !matches!(attr, NameAttribute::Derive { .. }) {
                            return Err(
                                checker.error(owner, "representation requires a nominal type")
                            );
                        }
                        if nominal {
                            result
                                .attributes
                                .entry(item)
                                .or_default()
                                .push((owner, attr));
                        }
                    }
                }
            }
        }
        Ok(result)
    }

    pub(super) fn field_lists(
        graph: &Graph,
        site: Site,
        kind: &ItemKind,
    ) -> impl Iterator<Item = (Site, Children)> {
        let file = graph.modules.file(site.file);
        let (one, variants) = match *kind {
            ItemKind::Struct(_, fields) | ItemKind::Union(fields) => {
                (Some((site, fields)), Children::default())
            }
            ItemKind::Enum(variants) => (None, variants),
            _ => (None, Children::default()),
        };
        one.into_iter()
            .chain(file.arena.children(variants).filter_map(move |node| {
                let site = graph.unwrapped(site.child(node))?;
                let Syntax::Variant(id) = graph.syntax(site) else {
                    unreachable!()
                };
                Some((site, file.arena.items.variants[id as usize].fields))
            }))
    }

    fn complete(
        &mut self,
        checker: &mut Checker<'_>,
        def: DefId,
        ty: TypeId,
        kind: &ItemKind,
        terms: &mut Terms,
        facts: &mut Vec<(Site, Term)>,
    ) -> Result<()> {
        let Shape::Aggregate(_, index, _, _) = checker.typed.types.get(ty) else {
            unreachable!()
        };
        let source = checker.typed.aggregates.nominals[index as usize].source;
        let is_enum = matches!(kind, ItemKind::Enum(_));
        let is_union = matches!(kind, ItemKind::Union(_));
        let mut repr = Repr::default();
        let mut restriction: Option<ScalarRestriction> = None;
        let (mut clone, mut copy) = (false, false);
        let mut equality = 0;
        for &(owner, attribute) in self.attributes.get(&source).into_iter().flatten() {
            match attribute {
                NameAttribute::Representation(group) => repr.read(checker, owner, group)?,
                NameAttribute::SimdLaneLimit(value) => {
                    repr.read_simd_limit(checker, owner, value)?;
                }
                // Generated source impls use ordinary trait conformance and field proofs.
                NameAttribute::Derive { group, path_start }
                    if group == path_start + 1
                        && !checker.graph.expansion.as_ref().is_some_and(|expansion| {
                            expansion.derived_items.contains_key(&source)
                        }) =>
                {
                    let file = checker.graph.modules.file(owner.file);
                    let mut arguments = file.arena.forest.group_contents(group).peekable();
                    while let Some((_, argument)) = arguments.next() {
                        let spelling = file.source.spelling(argument.span);
                        let word = spelling.strip_prefix("r#").unwrap_or(spelling);
                        if arguments
                            .peek()
                            .is_none_or(|(_, token)| file.source.spelling(token.span) == ",")
                        {
                            if word == "Clone" && clone || word == "Copy" && copy {
                                return Err(checker
                                    .error(owner, "conflicting derived trait implementations"));
                            }
                            clone |= word == "Clone";
                            copy |= word == "Copy";
                            let flag = match word {
                                "PartialEq" => super::equality::PARTIAL_EQ,
                                "Eq" => super::equality::EQ,
                                _ => 0,
                            };
                            if equality & flag != 0 {
                                return Err(checker
                                    .error(owner, "conflicting derived trait implementations"));
                            }
                            equality |= flag;
                        }
                        while arguments
                            .next()
                            .is_some_and(|(_, token)| file.source.spelling(token.span) != ",")
                        {
                        }
                    }
                }
                NameAttribute::Derive { .. } => {}
                NameAttribute::ScalarRange { start, group } => {
                    if !checker.features.rustc_attrs {
                        return Err(
                            checker.error(owner, "scalar-validity attributes require rustc_attrs")
                        );
                    }
                    let value = group
                        .and_then(|group| attribute_integer(checker, owner, group))
                        .ok_or_else(|| {
                            checker
                                .error(owner, "scalar validity range requires an integer literal")
                        })?;
                    let restriction = restriction.get_or_insert_with(ScalarRestriction::default);
                    let bound = if start {
                        &mut restriction.start
                    } else {
                        &mut restriction.end
                    };
                    if bound.replace(value).is_some() {
                        return Err(checker.error(owner, "duplicate scalar validity bound"));
                    }
                }
                NameAttribute::NonNullGuarantee => {
                    if !checker.features.rustc_attrs {
                        return Err(
                            checker.error(owner, "scalar-validity attributes require rustc_attrs")
                        );
                    }
                    restriction
                        .get_or_insert_with(ScalarRestriction::default)
                        .non_null = true;
                }
                _ => unreachable!(),
            }
        }
        let first = u32::try_from(checker.typed.aggregates.variants.len())?;
        if repr.simd_limit != 0 && !repr.simd {
            return Err(checker.error(source, "a SIMD lane limit requires SIMD representation"));
        }
        let (mut explicit, mut explicit_nonunit) = (false, false);
        let (mut nonunit, mut fields_present) = (false, false);
        for (variant, fields) in Self::field_lists(checker.graph, source, kind) {
            let (form, expression) = match *kind {
                ItemKind::Struct(form, _) => (form, None),
                ItemKind::Union(_) => (Form::Record, None),
                _ => {
                    let Syntax::Variant(id) = checker.syntax(variant) else {
                        unreachable!()
                    };
                    let record = &checker
                        .graph
                        .modules
                        .file(variant.file)
                        .arena
                        .items
                        .variants[id as usize];
                    (record.shape, record.discriminant)
                }
            };
            explicit |= expression.is_some();
            nonunit |= !matches!(form, Form::Unit);
            explicit_nonunit |= expression.is_some() && !matches!(form, Form::Unit);
            let variant_id = Self::complete_variant(
                checker,
                def,
                index,
                variant,
                (form, fields, expression),
                (terms, facts),
                self.deferred_fields.as_mut(),
            )?;
            fields_present |= !checker.typed.aggregates.variants[variant_id as usize]
                .fields
                .is_empty();
            if let Some(constructors) = self.variant_defs.get(&variant) {
                if let Some(type_) = constructors.type_ {
                    checker.typed.definitions[type_.index()] = Some(ty);
                    checker
                        .typed
                        .aggregates
                        .constructors
                        .insert(type_, (ty, variant_id));
                }
                let Some(constructor) = constructors.value else {
                    continue;
                };
                if matches!(form, Form::Tuple) {
                    self.pending_constructors
                        .push((constructor, ty, variant_id));
                } else {
                    checker.typed.definitions[constructor.index()] = Some(ty);
                }
                checker
                    .typed
                    .aggregates
                    .constructors
                    .insert(constructor, (ty, variant_id));
                if !is_enum {
                    checker.typed.aggregates.nominals[index as usize].constructor =
                        Some(constructor);
                }
            }
        }
        let end = u32::try_from(checker.typed.aggregates.variants.len())?;
        if is_union {
            if !fields_present {
                return Err(checker.error(source, "union requires at least one field"));
            }
            if repr.transparent && !checker.graph.requests_feature("transparent_unions") {
                return Err(checker.error(
                    source,
                    "transparent union representation requires transparent_unions",
                ));
            }
            if clone && !copy {
                return Err(checker.error(source, "derived Clone for a union requires Copy"));
            }
            if equality != 0 {
                return Err(checker.error(source, "equality traits cannot be derived for a union"));
            }
        }
        if repr.integer.is_some() && !is_enum {
            return Err(checker.error(source, "integer representation requires an enum"));
        }
        if repr.packed != 0 && is_enum {
            return Err(checker.error(source, "packed representation requires a struct"));
        }
        if repr.packed != 0 && repr.align != 0 {
            return Err(checker.error(source, "packed and align representations conflict"));
        }
        if is_enum
            && first == end
            && (repr.c || repr.integer.is_some() || repr.align != 0 || repr.transparent)
        {
            return Err(checker.error(source, "empty enum cannot have an explicit representation"));
        }
        if is_enum && repr.transparent && end - first != 1 {
            return Err(checker.error(source, "transparent enum must have exactly one variant"));
        }
        if is_enum && nonunit && explicit && repr.integer.is_none() {
            return Err(checker.error(
                source,
                "explicit discriminants on data variants require an integer representation",
            ));
        }
        if copy && !clone {
            return Err(checker.error(source, "Copy requires a Clone implementation"));
        }
        if let Some(restriction) = restriction {
            checker
                .typed
                .aggregates
                .restrictions
                .insert(index, restriction);
        }
        let nominal = &mut checker.typed.aggregates.nominals[index as usize];
        nominal.variants = first..end;
        nominal.repr = repr;
        nominal.variants_info.fieldless = is_enum && !fields_present;
        nominal.variants_info.integer_cast = nominal.variants_info.fieldless && !explicit_nonunit;
        nominal.discriminants.explicit = explicit;
        nominal.derives.copy = copy;
        nominal.derives.clone = clone;
        nominal.derives.equality = equality;
        Ok(())
    }

    fn complete_variant(
        checker: &mut Checker<'_>,
        def: DefId,
        owner: u32,
        source: Site,
        (form, list, expression): (Form, Children, Option<NodeId>),
        (terms, facts): (&mut Terms, &mut Vec<(Site, Term)>),
        mut deferred_fields: Option<&mut Vec<Site>>,
    ) -> Result<u32> {
        let module = checker.graph.scope(checker.graph.def(def).scope).module;
        let first = u32::try_from(checker.typed.aggregates.fields.len())?;
        let mut names = crate::fasthash::HashSet::default();
        let mut normalization = String::new();
        let file = checker.graph.modules.file(source.file);
        let mut members = file
            .arena
            .children(list)
            .filter_map(|node| checker.graph.unwrapped(source.child(node)));
        let reverse = checker.listing.semantics && deferred_fields.is_none();
        while let Some(site) = if reverse {
            members.next_back()
        } else {
            members.next()
        } {
            let (name, access, annotation) = checker
                .syntax(site)
                .field()
                .ok_or(Missing("field syntax"))?;
            if let Some(name) = name {
                let raw = file.source.spelling(name);
                let normalized = crate::interner::normalize(raw, &mut normalization);
                let spelling = raw.strip_prefix("r#").unwrap_or(raw);
                let canonical = if normalized == spelling {
                    std::borrow::Cow::Borrowed(spelling)
                } else {
                    std::borrow::Cow::Owned(normalized.to_owned())
                };
                if !names.insert(canonical) {
                    return Err(checker.error(source, "duplicate aggregate field"));
                }
            }
            let access = if checker.graph.def(def).kind == Kind::Enum {
                Access::PUBLIC
            } else {
                checker
                    .graph
                    .field_visibility(source.file, access, module)?
            };
            let annotation = site.child(annotation);
            let ty = if let Some(fields) = &mut deferred_fields {
                fields.push(annotation);
                super::store::UNIT
            } else {
                let ty = checker.nominal_annotation(terms, facts, def, annotation)?;
                checker.record_projected_field(owner, ty);
                ty
            };
            checker.typed.aggregates.fields.push(Field {
                ty,
                name: name.map(FieldName::new),
                access,
            });
        }
        if reverse {
            // Type formation visits the last field first. Field IDs and
            // constructor inputs still follow declaration order.
            checker.typed.aggregates.fields[first as usize..].reverse();
        }
        let id = u32::try_from(checker.typed.aggregates.variants.len())?;
        let end = u32::try_from(checker.typed.aggregates.fields.len())?;
        checker.typed.aggregates.variants.push(Variant {
            source,
            owner,
            fields: first..end,
            form,
            expression,
        });
        Ok(id)
    }
}

fn attribute_integer(checker: &Checker<'_>, owner: Site, group: TreeId) -> Option<u128> {
    let file = checker.graph.modules.file(owner.file);
    let forest = &file.arena.forest;
    if !matches!(
        forest.nodes[group as usize].kind,
        TreeKind::Group(Delimiter::Paren)
    ) {
        return None;
    }
    let mut tokens = forest.group_contents(group);
    let lexed = tokens.next()?.1.lexed()?;
    if tokens.next().is_some() {
        return None;
    }
    match crate::literal::decode(&file.source, lexed).ok().flatten()? {
        Literal::Integer(integer) if integer.suffix.is_none() => Some(integer.magnitude()),
        _ => None,
    }
}

impl Repr {
    fn read_simd_limit(
        &mut self,
        checker: &Checker<'_>,
        owner: Site,
        value: Option<TreeId>,
    ) -> Result<()> {
        if !checker.features.rustc_attrs {
            return Err(checker.error(owner, "SIMD lane limits require rustc_attrs"));
        }
        if self.simd_limit != 0 {
            return Err(checker.error(owner, "duplicate SIMD lane limit"));
        }
        let file = checker.graph.modules.file(owner.file);
        self.simd_limit = value
            .and_then(|token| crate::names::source_bindings::string_value(file, token))
            .and_then(|digits| digits.parse::<u16>().ok())
            .filter(|value| (1..=MAX_SIMD_LANES).contains(value))
            .ok_or_else(|| {
                checker.error(
                    owner,
                    "SIMD lane limit requires a string integer from 1 to 32768",
                )
            })?;
        Ok(())
    }

    fn read(&mut self, checker: &Checker<'_>, owner: Site, group: Option<TreeId>) -> Result<()> {
        let file = checker.graph.modules.file(owner.file);
        let forest = &file.arena.forest;
        let invalid = || checker.error(owner, "invalid representation hint");
        let group = group
            .filter(|&id| {
                matches!(
                    forest.nodes[id as usize].kind,
                    TreeKind::Group(Delimiter::Paren)
                )
            })
            .ok_or_else(invalid)?;
        let mut input = forest.group_contents(group).peekable();
        while let Some((_, token)) = input.next() {
            let hint = file.source.spelling(token.span);
            match hint {
                "C" => self.c = true,
                "Rust" => self.rust = true,
                "transparent" => self.transparent = true,
                "simd" => {
                    if !checker.graph.requests_feature("repr_simd")
                        && !checker.graph.expansion.as_ref().is_some_and(|expansion| {
                            expansion.permits_feature(
                                owner.file,
                                checker.span(owner).start,
                                "repr_simd",
                            )
                        })
                    {
                        return Err(checker.error(owner, "SIMD representation requires repr_simd"));
                    }
                    self.simd = true;
                }
                "align" | "packed" => {
                    let value = if let Some((id, _)) = input
                        .next_if(|(_, node)| matches!(node.kind, TreeKind::Group(Delimiter::Paren)))
                    {
                        attribute_integer(checker, owner, id)
                            .and_then(|value| u32::try_from(value).ok())
                    } else if hint == "packed" {
                        Some(1)
                    } else {
                        None
                    };
                    let value = value
                        .filter(|val| val.is_power_of_two() && *val <= 1 << 29)
                        .ok_or_else(|| {
                            checker.error(
                                owner,
                                "alignment must be a power of two no greater than 2^29",
                            )
                        })?;
                    if hint == "align" {
                        self.align = self.align.max(value);
                    } else if self.packed == 0 || self.packed == value {
                        self.packed = value;
                    } else {
                        return Err(checker.error(owner, "conflicting representation hints"));
                    }
                }
                _ => {
                    let integer = Primitive::ALL
                        .into_iter()
                        .find_map(|primitive| match primitive {
                            Primitive::Integer(kind) if kind.spelling() == hint => Some(kind),
                            _ => None,
                        })
                        .ok_or_else(invalid)?;
                    if self
                        .integer
                        .replace(integer)
                        .is_some_and(|previous| previous != integer)
                    {
                        return Err(checker.error(owner, "conflicting representation hints"));
                    }
                }
            }
            if let Some((_, separator)) = input.next()
                && file.source.spelling(separator.span) != ","
            {
                return Err(invalid());
            }
        }
        if self.simd && (self.c || self.rust || self.transparent || self.integer.is_some())
            || self.rust && (self.c || self.integer.is_some())
            || self.transparent
                && (self.c
                    || self.rust
                    || self.integer.is_some()
                    || self.packed != 0
                    || self.align != 0)
        {
            return Err(checker.error(owner, "conflicting representation hints"));
        }
        Ok(())
    }
}
