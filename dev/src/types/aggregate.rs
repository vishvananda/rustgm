//! Completed nominal shapes are separate from canonical, potentially recursive identity.
mod field_forms;
mod fields;
pub(crate) use fields::SemanticFields;
pub mod finiteness;
mod instances;
mod metadata;
mod nullable;
pub(crate) use nullable::{Companion, NullableEnum};
mod lane_limits;
mod packing;
mod phantom;
mod preparation;
pub(crate) use preparation::PendingFields;
mod prepared_shapes;
pub(crate) use prepared_shapes::{
    ImportedEnum, ImportedPolicy, ImportedStruct, Prepared as PreparedShapes,
};
mod simd;
mod zero_bytes;
use super::{ItemId, ListId, Primitive, Store, TypeId};
pub use instances::Shape;
pub use metadata::MetadataPreparation;
pub(crate) use simd::SimdShape;
pub(crate) use zero_bytes::ZeroFields;

/// Completed fields may still await concrete substitution or storage normalization.
pub enum ShapeReadiness<'a> {
    Pending,
    Ready(Shape<'a>),
}

/// Permission to mutate owned storage through a shared reference is nominal metadata.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SharedMutation {
    #[default]
    Ordinary,
    Interior,
}
use crate::support::hash::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Struct,
    Enum,
    Union,
    /// Checked source `PhantomData`: physical fields stay empty; the argument is logical ownership.
    PhantomData,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Representation {
    #[default]
    Rust,
    C,
    Transparent,
    Simd,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ArgumentPassing {
    #[default]
    Ordinary,
    Indirect,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Repr {
    pub representation: Representation,
    pub packed: Option<u32>,
    pub align: Option<u32>,
    pub tag: Option<Primitive>,
    /// Non-Rustic arguments use a pointer to an owned copy; returns are unaffected.
    pub arguments: ArgumentPassing,
}
#[derive(Clone, Copy, Debug)]
pub struct Variant {
    pub fields: ListId,
    /// Target-width two's-complement bits; the semantic checker validates its range.
    pub discriminant: u128,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FieldDestruction {
    #[default]
    Fields,
    Suppressed,
    /// The actual `ManuallyDrop` role suppresses even an authored destructor.
    Never,
}
#[derive(Default)]
struct NominalPolicy {
    destruction: FieldDestruction,
    may_dangle: bool,
    invariant_contents: bool,
    global_allocator: bool,
    drop_eyepatches: Option<Box<[u32]>>,
}
#[derive(Clone, Copy, Debug)]
pub struct Definition {
    pub item: ItemId,
    pub kind: Kind,
    pub repr: Repr,
    pub start: u32,
    pub end: u32,
}
#[derive(Default)]
pub struct Definitions {
    identity: Option<super::arena::Identity>,
    pending_discriminants: HashMap<ItemId, crate::support::hash::HashSet<u32>>,
    discriminant_indexing: usize,
    discriminant_publications: usize,
    unions: bool,
    packing_checked: bool,
    projected_templates: bool,
    argument_policy: ArgumentPassing,
    entries: Vec<Definition>,
    index: HashMap<ItemId, u32>,
    variants: Vec<Variant>,
    instances: Option<Box<instances::Instances>>,
    storage: Option<Box<field_forms::Fields>>,
    metadata_ready: HashMap<TypeId, metadata::Readiness>,
    nominal_policies: HashMap<ItemId, NominalPolicy>,
    interior_storage: crate::support::hash::HashSet<ItemId>,
    nullable_enums: Option<Box<nullable::Policies>>,
    simd_limits: Option<Box<lane_limits::Limits>>,
    /// The struct that the session's validated `owned_box` role names.
    owned_box: Option<ItemId>,
}
impl Definitions {
    pub(crate) fn existing_arena_identity(&self) -> Option<&super::arena::Identity> {
        self.identity.as_ref()
    }
    pub(crate) fn arena_identity(&mut self) -> super::arena::Identity {
        self.identity
            .get_or_insert_with(super::arena::Identity::new)
            .clone()
    }
    pub(crate) fn has_identity(&self, expected: &super::arena::Identity) -> bool {
        self.identity
            .as_ref()
            .is_some_and(|found| found.same(expected))
    }
    pub(crate) fn mark_discriminants_pending(&mut self, item: ItemId) -> Result<(), &'static str> {
        let definition = self.get(item).ok_or("missing pending enum declaration")?;
        if definition.kind != Kind::Enum || self.pending_discriminants.contains_key(&item) {
            return Err("invalid pending enum discriminants");
        }
        let count = definition.end - definition.start;
        self.discriminant_indexing = self
            .discriminant_indexing
            .checked_add(count as usize)
            .filter(|&work| work <= 1_000_000)
            .ok_or("enum discriminant indexing budget exceeded")?;
        if count != 0 {
            self.pending_discriminants
                .insert(item, (0..count).collect());
        }
        Ok(())
    }
    #[must_use]
    pub(crate) fn discriminants_ready(&self, item: ItemId) -> bool {
        !self.pending_discriminants.contains_key(&item)
    }
    #[must_use]
    pub(crate) fn discriminant_ready(&self, item: ItemId, ordinal: u32) -> bool {
        self.pending_discriminants
            .get(&item)
            .is_none_or(|pending| !pending.contains(&ordinal))
    }
    /// Actual indexed variant ordinals and first completed publications.
    #[must_use]
    pub fn discriminant_work(&self) -> (usize, usize) {
        (self.discriminant_indexing, self.discriminant_publications)
    }
    #[must_use]
    pub const fn has_unions(&self) -> bool {
        self.unions
    }
    /// Skip nominal argument-policy queries when no declaration requests them.
    #[must_use]
    pub const fn has_indirect_arguments(&self) -> bool {
        matches!(self.argument_policy, ArgumentPassing::Indirect)
    }
    /// This direct nominal policy does not inspect children or grant an auto trait.
    #[must_use]
    pub fn shared_mutation(&self, item: ItemId) -> Option<SharedMutation> {
        self.get(item)?;
        Some(if self.interior_storage.contains(&item) {
            SharedMutation::Interior
        } else {
            SharedMutation::Ordinary
        })
    }
    /// Avoid constructing storage queries when no nominal family permits shared mutation.
    #[must_use]
    pub fn has_shared_mutation(&self) -> bool {
        !self.interior_storage.is_empty()
    }
    pub(crate) fn shared_mutation_growth(&self, item: ItemId) -> crate::support::retained::Growth {
        crate::support::retained::Growth::map::<ItemId, ()>(
            self.interior_storage.len(),
            self.interior_storage.capacity(),
            usize::from(!self.interior_storage.contains(&item)),
        )
    }
    /// Declaration policy suppresses implicit field cleanup, preserving an explicit destructor.
    #[must_use]
    pub fn destruction(&self, item: ItemId) -> Option<FieldDestruction> {
        self.get(item)?;
        Some(
            self.nominal_policies
                .get(&item)
                .map_or(FieldDestruction::Fields, |policy| policy.destruction),
        )
    }
    pub(crate) fn suppress_field_destruction(&mut self, item: ItemId) -> Result<(), &'static str> {
        self.get(item)
            .ok_or("missing destruction policy declaration")?;
        let policy = self.nominal_policies.entry(item).or_default();
        if policy.destruction != FieldDestruction::Fields {
            return Err("field destruction policy is already registered");
        }
        policy.destruction = FieldDestruction::Suppressed;
        Ok(())
    }
    pub(crate) fn nominal_policy_growth(&self, item: ItemId) -> crate::support::retained::Growth {
        crate::support::retained::Growth::map::<ItemId, NominalPolicy>(
            self.nominal_policies.len(),
            self.nominal_policies.capacity(),
            usize::from(!self.nominal_policies.contains_key(&item)),
        )
    }
    pub(crate) fn suppress_destruction(&mut self, item: ItemId) -> Result<(), &'static str> {
        self.get(item)
            .ok_or("missing source destruction policy declaration")?;
        let policy = self.nominal_policies.entry(item).or_default();
        if policy.destruction != FieldDestruction::Fields {
            return Err("source destruction policy is already registered");
        }
        policy.destruction = FieldDestruction::Never;
        Ok(())
    }
    pub(crate) fn permit_dangling_pointers(&mut self, item: ItemId) -> Result<(), &'static str> {
        self.get(item)
            .ok_or("missing source pointer policy declaration")?;
        let policy = self.nominal_policies.entry(item).or_default();
        if policy.may_dangle {
            return Err("source pointer policy is already registered");
        }
        policy.may_dangle = true;
        Ok(())
    }
    /// Record the validated built-in owning pointer, once per session.
    pub(crate) fn declare_owned_box(&mut self, item: ItemId) -> Result<(), &'static str> {
        self.get(item).ok_or("missing owned box declaration")?;
        match self.owned_box {
            None => {
                self.owned_box = Some(item);
                Ok(())
            }
            Some(existing) if existing == item => Ok(()),
            Some(_) => Err("owned box role names two declarations"),
        }
    }
    /// The built-in owning pointer, when the session declares one.
    #[must_use]
    pub const fn owned_box(&self) -> Option<ItemId> {
        self.owned_box
    }
    /// The first type argument of the validated built-in owning pointer.
    pub(crate) fn box_content(
        &self,
        types: &Store,
        ty: TypeId,
    ) -> Result<Option<TypeId>, &'static str> {
        let (Some(owner), Some(super::Kind::Adt(item, arguments))) =
            (self.owned_box, types.kind(ty))
        else {
            return Ok(None);
        };
        if item != owner {
            return Ok(None);
        }
        let first = types.arguments(arguments).and_then(|mut arguments| {
            arguments.find(|argument| !matches!(argument, super::arguments::Argument::Lifetime(_)))
        });
        match first {
            Some(super::arguments::Argument::Type(content)) => Ok(Some(content)),
            _ => Err("owned box requires its leading content type argument"),
        }
    }
    /// rustc forces the actual `UnsafeCell` invariant in what it stores; other
    /// interior storage keeps the variance of its fields.
    #[must_use]
    pub fn invariant_contents(&self, item: ItemId) -> bool {
        self.nominal_policies
            .get(&item)
            .is_some_and(|policy| policy.invariant_contents)
    }
    pub(crate) fn force_invariant_contents(&mut self, item: ItemId) -> Result<(), &'static str> {
        if self.shared_mutation(item) != Some(SharedMutation::Interior) {
            return Err("invariant contents require interior storage");
        }
        let policy = self.nominal_policies.entry(item).or_default();
        if policy.invariant_contents {
            return Err("invariant contents policy is already registered");
        }
        policy.invariant_contents = true;
        Ok(())
    }
    pub(crate) fn declare_global_allocator(&mut self, item: ItemId) -> Result<(), &'static str> {
        if !self
            .get(item)
            .is_some_and(|definition| definition.kind == Kind::Struct)
        {
            return Err("global allocator role requires a checked struct");
        }
        self.nominal_policies
            .entry(item)
            .or_default()
            .global_allocator = true;
        Ok(())
    }
    /// The pointee of a built-in owning pointer using the declared global allocator.
    pub(crate) fn global_box_content(&self, types: &Store, ty: TypeId) -> Option<TypeId> {
        let super::Kind::Adt(item, arguments) = types.kind(ty)? else {
            return None;
        };
        if self.owned_box != Some(item) {
            return None;
        }
        let mut arguments = types.arguments(arguments)?;
        let super::arguments::Argument::Type(content) = arguments.next()? else {
            return None;
        };
        match (arguments.next(), arguments.next()) {
            (None, None) => Some(content),
            (Some(super::arguments::Argument::Type(allocator)), None) => {
                let super::Kind::Adt(allocator, _) = types.kind(allocator)? else {
                    return None;
                };
                self.nominal_policies
                    .get(&allocator)?
                    .global_allocator
                    .then_some(content)
            }
            _ => None,
        }
    }
    pub(crate) fn permits_dangling_pointers(&self, item: ItemId) -> Option<bool> {
        self.get(item)?;
        Some(
            self.nominal_policies
                .get(&item)
                .is_some_and(|policy| policy.may_dangle),
        )
    }
    /// Register the checked Drop target's argument policy before its fields are published.
    pub(crate) fn declare_drop_eyepatch(
        &mut self,
        item: ItemId,
        arguments: Box<[u32]>,
    ) -> Result<(), &'static str> {
        if arguments.is_empty() {
            return Ok(());
        }
        let policy = self.nominal_policies.entry(item).or_default();
        if policy.drop_eyepatches.is_some() {
            return Err("drop eyepatches are already registered");
        }
        policy.drop_eyepatches = Some(arguments);
        Ok(())
    }
    pub(super) fn drop_eyepatches(&self, item: ItemId) -> &[u32] {
        self.nominal_policies
            .get(&item)
            .and_then(|policy| policy.drop_eyepatches.as_deref())
            .unwrap_or_default()
    }
    /// Instantiate immediate fields from completed templates, keyed by the full
    /// canonical nominal type. This does not expand referents or prove layout.
    /// Parameter/default/bound validation belongs to declaration semantics.
    /// # Errors
    /// Rejects missing templates, invalid arguments and bounded substitution work.
    pub fn instantiate(&mut self, types: &mut Store, ty: TypeId) -> Result<(), &'static str> {
        self.instantiate_fields(types, ty, false)
    }

    /// A storage proof descends through nominal fields to find projections.
    /// Give it the instance's lifetime arguments even when its immediate
    /// fields can share a lifetime-erased shape for layout.
    pub(crate) fn instantiate_storage(
        &mut self,
        types: &mut Store,
        ty: TypeId,
    ) -> Result<(), &'static str> {
        self.instantiate_fields(types, ty, true)
    }

    fn instantiate_fields(
        &mut self,
        types: &mut Store,
        ty: TypeId,
        storage_proof: bool,
    ) -> Result<(), &'static str> {
        let Some(super::Kind::Adt(item, arguments)) = types.kind(ty) else {
            return Err("field instantiation requires a nominal type");
        };
        let definition = *self.get(item).ok_or("missing aggregate field template")?;
        let templates = &self.variants[definition.start as usize..definition.end as usize];
        let instances = self.instances.get_or_insert_with(Default::default);
        if types
            .region_args(arguments)
            .is_some_and(|regions| !storage_proof || regions.is_empty())
            && !instances.projected_template(types, item, templates)?
        {
            return Ok(());
        }
        instances.demand(types, ty, templates)
    }
    /// Read structural fields without allocating or repeating substitution.
    /// Concrete projected fields require their independently normalized storage.
    /// # Errors
    /// Rejects missing nominal identities or undemanded type/const field instances.
    pub fn shape(&self, types: &Store, ty: TypeId) -> Result<Shape<'_>, &'static str> {
        if let Some(fields) = self.storage.as_ref().and_then(|storage| storage.get(ty)) {
            let raw = self.raw_shape(types, ty)?;
            return Shape::new(raw.definition, self.variants(raw.definition), Some(fields));
        }
        let shape = self.raw_shape(types, ty)?;
        if types.contains_parameters(ty) == Some(false)
            && self
                .instances
                .as_ref()
                .is_some_and(|instances| instances.has_projections(ty))
        {
            return Err("concrete aggregate fields require associated type normalization");
        }
        Ok(shape)
    }
    /// Raw substituted fields remain available for caller-owned formation proofs.
    pub(crate) fn raw_shape(&self, types: &Store, ty: TypeId) -> Result<Shape<'_>, &'static str> {
        let Some(super::Kind::Adt(item, arguments)) = types.kind(ty) else {
            return Err("aggregate shape requires a nominal type");
        };
        let definition = self
            .get(item)
            .ok_or("missing completed aggregate definition")?;
        let fields = if types.region_args(arguments).is_some()
            && !self
                .instances
                .as_ref()
                .is_some_and(|instances| instances.contains(ty))
        {
            None
        } else {
            Some(
                self.instances
                    .as_ref()
                    .ok_or("generic aggregate requires instantiated fields")?
                    .get(ty)?,
            )
        };
        Shape::new(definition, self.variants(definition), fields)
    }
    #[must_use]
    pub fn instantiation_steps(&self) -> usize {
        self.instances
            .as_ref()
            .map_or(0, |instances| instances.steps)
    }
    /// Publish a completed shape once, retaining declaration/variant ordering.
    ///
    /// # Errors
    /// Rejects duplicate publication, invalid struct arity and compact ID overflow.
    pub fn insert(
        &mut self,
        item: ItemId,
        kind: Kind,
        repr: Repr,
        variants: &[Variant],
    ) -> Result<(), &'static str> {
        self.insert_with_mutation(item, kind, repr, variants, SharedMutation::Ordinary)
    }
    /// Publish the storage policy in the same transaction as its one-time shape.
    pub(crate) fn insert_with_mutation(
        &mut self,
        item: ItemId,
        kind: Kind,
        repr: Repr,
        variants: &[Variant],
        mutation: SharedMutation,
    ) -> Result<(), &'static str> {
        if self.index.contains_key(&item) {
            return Err("aggregate definition already complete");
        }
        if repr.arguments == ArgumentPassing::Indirect
            && (kind != Kind::Struct || repr.representation == Representation::Transparent)
        {
            return Err("indirect argument policy requires a nontransparent struct");
        }
        if matches!(kind, Kind::Struct | Kind::Union | Kind::PhantomData) && variants.len() != 1 {
            return Err("a struct or union has exactly one field group");
        }
        let id = u32::try_from(self.entries.len()).map_err(|_| "too many aggregate definitions")?;
        let start =
            u32::try_from(self.variants.len()).map_err(|_| "too many aggregate variants")?;
        let end = self
            .variants
            .len()
            .checked_add(variants.len())
            .and_then(|n| u32::try_from(n).ok())
            .ok_or("too many aggregate variants")?;
        self.variants.extend_from_slice(variants);
        self.packing_checked = false;
        self.entries.push(Definition {
            item,
            kind,
            repr,
            start,
            end,
        });
        self.index.insert(item, id);
        self.unions |= kind == Kind::Union;
        if repr.arguments == ArgumentPassing::Indirect {
            self.argument_policy = ArgumentPassing::Indirect;
        }
        if mutation == SharedMutation::Interior {
            self.interior_storage.insert(item);
        }
        Ok(())
    }
    #[must_use]
    pub fn get(&self, item: ItemId) -> Option<&Definition> {
        self.entries.get(*self.index.get(&item)? as usize)
    }
    #[must_use]
    pub fn variants(&self, definition: &Definition) -> &[Variant] {
        &self.variants[definition.start as usize..definition.end as usize]
    }
    /// Finish discriminants before a layout cache observes these definitions.
    ///
    /// # Errors
    /// Rejects an unknown owner or variant ordinal.
    pub fn set_discriminant(
        &mut self,
        item: ItemId,
        ordinal: u32,
        bits: u128,
    ) -> Result<(), &'static str> {
        let definition = self.get(item).ok_or("unknown discriminant owner")?;
        if ordinal >= definition.end - definition.start {
            return Err("invalid discriminant variant");
        }
        let index = definition.start + ordinal;
        self.variants[index as usize].discriminant = bits;
        if let Some(pending) = self.pending_discriminants.get_mut(&item) {
            self.discriminant_publications += usize::from(pending.remove(&ordinal));
            if pending.is_empty() {
                self.pending_discriminants.remove(&item);
            }
        }
        Ok(())
    }
    pub fn iter(&self) -> std::slice::Iter<'_, Definition> {
        self.entries.iter()
    }
}

impl<'a> IntoIterator for &'a Definitions {
    type Item = &'a Definition;
    type IntoIter = std::slice::Iter<'a, Definition>;
    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

#[cfg(test)]
#[path = "../../tests/invariants/enum_tag_readiness.rs"]
mod readiness_tests;
