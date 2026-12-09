//! Actual source compiler declarations remain distinct from bootstrap identities.
pub(in crate::sema) mod arbitrary_self;
mod binding_views;
pub(crate) mod boxes;
pub(crate) mod c_strings;
mod calls;
pub(crate) mod clone_shims;
pub(in crate::sema) mod dereferencing;
mod frozen_effects;
pub(in crate::sema) mod interval_values;
pub(in crate::sema) mod pinning;
pub(crate) mod pointers;
mod start_contract;
pub(in crate::sema) mod streams;
pub(in crate::sema) mod string_role;
pub(crate) mod vararg;
pub(in crate::sema) use start_contract::require_transport as require_startup_transport;
mod vocab_semantics;
pub(in crate::sema) use frozen_effects::Prepared as ImportedCallEffects;
pub(in crate::sema) mod formatting;
pub(in crate::sema) mod phantom;
pub(in crate::sema) mod wrappers;
pub(in crate::sema) use binding_views::Role;
pub(in crate::sema) use calls::Effect as CallEffect;
pub(in crate::sema) use operator_contract::exported as exported_operator_role;
pub(in crate::sema) mod async_cleanup;
mod async_glue;
mod async_registration;
pub(in crate::sema) use async_glue::synchronize as select_async_drop_sync;
pub(in crate::sema) use async_glue::{
    Cleanup as AsyncCleanupKind, classify as classify_async_cleanup,
};
pub(crate) use async_glue::{
    CleanupChoice as AsyncCleanupChoice, CleanupMethod as AsyncCleanupMethod,
    CleanupOperation as AsyncCleanupOperation, CleanupPlace as AsyncCleanupPlace,
    CleanupPlan as AsyncCleanupPlan, CleanupRecipe as AsyncCleanupRecipe,
    OpenedCleanupChild as OpenedAsyncCleanupChild, Recipe as AsyncDropRecipe,
    cleanup_plan as compiler_cleanup_plan, open_cleanup_child as open_async_cleanup_child,
    recipe as async_operation_recipe, require_runtime_body as require_async_glue_body,
    source_async_drop_glue,
};
pub(crate) use async_glue::{SyncFallback as AsyncDropSyncFallback, sync_cleanup_field};
mod cdrop;
pub(crate) mod const_payments;
mod copying;
pub(crate) use crate::sema::nominals::traits::Decision as CleanupDecision;
pub(crate) use cdrop::{decide_cleanup_requirements, prove_cleanup_requirements};
mod explicit_cleanup;
mod glue_calls;
pub(in crate::sema) mod headers;
pub(crate) use calls::check_instance as check_const_instance;
pub(super) use calls::record as record_call_effects;
pub(in crate::sema) use explicit_cleanup::explicit_drop_member;
pub(in crate::sema) use explicit_cleanup::source_drop_body;
pub(crate) use glue_calls::{
    DropGlueSelection, check_const_async_glue, check_const_drop_glue, const_pointee_metadata,
    source_drop_glue,
};
pub(in crate::sema) use headers::weak_imports::ROLES as WEAK_IMPORTS;
mod handler_contract;
pub(in crate::sema) use handler_contract::Bindings as HandlerBindings;
pub(crate) use handler_contract::complete as complete_panic_handler;
mod abort_declaration;
mod display_panics;
mod enum_roles;
pub(in crate::sema) use enum_roles::poll_variants;
mod personality;
pub(in crate::sema) use personality::require_transport as require_personality_transport;
pub(crate) use personality::{SYMBOL as PERSONALITY_SYMBOL, complete as complete_personality};
pub(crate) mod arithmetic_guards;
pub(in crate::sema) mod guard_panics;
pub(crate) use guard_panics::{FutureGuard, FutureGuards};
mod runtime_panics;
pub(in crate::sema) use display_panics::require_begin_panic_transport;
pub(crate) use display_panics::{Selection as ConstPanicSelection, select as source_const_panic};
pub(in crate::sema) use roles::{
    complete_comparison_roles, complete_enum_roles, complete_slice_len_role,
    complete_source_helpers, complete_try_protocol as complete_try_roles,
};
pub(in crate::sema) use runtime_panics::complete as complete_runtime_panic_roles;
pub(in crate::sema) use runtime_panics::runtime_body as runtime_panic_body;
pub(in crate::sema) use runtime_panics::runtime_panic_declaration;
pub(crate) use runtime_panics::{FormatRedirect, const_format_redirect, runtime_format_entry};
mod bodyless_intrinsics;
#[path = "compiler_items/location_intrinsic.rs"]
mod caller_location;
pub(crate) use caller_location::CallerLocationSelection;
pub(crate) mod assume_contract;
pub(crate) mod bit_counts;
pub(crate) mod boxed_write;
pub(crate) mod bytewise;
pub(crate) mod checked_atomic_access;
mod cold_fallback;
pub(crate) mod guaranteed_compare;
pub(crate) mod identity_words;
pub(crate) mod ieee_extrema;
pub(crate) mod knowledge;
pub(crate) mod printed_names;
mod simd_contract;
mod subtraction_contract;
pub(crate) mod swap_contract;
pub(crate) mod update_contract;
mod wrapping_contract;
pub(crate) mod zeroing_contract;
pub(crate) use simd_contract::{
    AddressLanes, AddressOperation, BitmaskCarrier, FloatLaneMath, LaneConversion, LaneMemory,
    LaneReduction, MemoryAlignment, MemoryOperation, SHUFFLE_BOUND, SHUFFLE_CONSTANT,
    SHUFFLE_INDEX, SIMD_VECTOR_REQUIRED, SimdOperation, SimdSelection, bitmask_carrier,
    checked_lane_index,
};
pub(crate) use subtraction_contract::SubtractionSelection;
pub(crate) use subtraction_contract::{
    exact_division, overflowing_operator, saturating_operator, scalar_arithmetic,
    unchecked_operator, unchecked_shift, wrapping_operator,
};
pub(crate) use wrapping_contract::WrappingOffsetSelection;
#[path = "compiler_items/reflection_fields.rs"]
pub(in crate::sema) mod field_protocol;
pub(crate) use field_protocol::authenticate as authenticate_field;
mod representing_offsets;
pub(crate) use representing_offsets::{FieldOffsetSelection, field_offset_intrinsic};
pub(in crate::sema) mod alloc_layout;
pub(in crate::sema) mod reflection;
pub(in crate::sema) use headers::reflection_members::complete as complete_field_headers;
pub(in crate::sema) mod transmutability;
mod transmute_contract;
mod transmute_sizes;
pub(crate) use abort_declaration::AbortSelection;
pub(crate) use transmute_contract::TransmuteSelection;
pub(in crate::sema) use transmute_sizes::require_equal as require_transmute_size;
mod compose_pointer;
mod displacement;
mod intrinsic_contracts;
pub(crate) use intrinsic_contracts::opened_item_signature;
mod prototype_matcher;
mod prototype_validation;
pub(crate) use displacement::OffsetSelection;
mod compare_intrinsic;
mod inhabited_names;
mod inhabited_properties;
mod layout;
mod nounwind;
pub(crate) use inhabited_properties::{Ready as RuntimeLayout, prepare as prepare_runtime_layout};
pub(in crate::sema) use roles::{drop_pin_pointer, require_source_drop_contract};
mod needs_drop;
pub(in crate::sema) mod pointee;
mod ptr_metadata;
pub(crate) use compare_intrinsic::ThreeWaySelection;
mod tag_intrinsic;
pub(crate) use tag_intrinsic::{DiscriminantSelection, prepare_discriminant};
#[path = "compiler_items/logical_tags.rs"]
pub(in crate::sema) mod discriminant;
pub(crate) use discriminant::authenticate as authenticate_discriminant;
mod runtime_checks;
pub(crate) use compose_pointer::RawPartsSelection;
pub(crate) use ptr_metadata::PtrMetadataSelection;
pub(crate) use runtime_checks::{RuntimeCheckSelection, is_operation as runtime_check_intrinsic};
mod select_calls;
mod select_contract;
pub(crate) use copying::{
    awaited_copy_selection, copy_decisions, copy_decisions_prepared, copy_decisions_waiting,
    copy_declaration, prove_body_requirements, prove_body_requirements_prepared,
    reserved_copy_declaration,
};
pub(crate) use select_calls::{Select, check_const_select, prepare_select, source_select};
mod catalog_state;
#[path = "compiler_items/boundary_contract.rs"]
mod range_contract;
mod roles;
pub(in crate::sema) use catalog_state::SelectionState;
pub(in crate::sema) use range_contract::{
    RangeHelper, SourceRangeMember, require_range_transport, source_range_headers,
    source_range_member,
};
pub(in crate::sema) mod site_records;
pub(in crate::sema) use roles::admitted_headers::selected_roles;
pub(crate) use roles::float_default;
pub(in crate::sema) use roles::source_clone_default;
pub(crate) use roles::{
    callable_member, callable_method_definition, callable_operator, callable_output_role,
    callable_role,
};
pub(crate) use roles::{destruct_predicate, destruct_role, drop_glue_member, freeze_predicate};
pub(crate) use roles::{unsizing_predicate, unsizing_role};
mod comparison_contract;
pub(crate) use comparison_contract::comparison_member;
pub(in crate::sema) use comparison_contract::source_comparison;
mod binary_contract;
pub(in crate::sema) mod for_roles;
mod operator_contract;
pub(in crate::sema) mod resumable;
pub(in crate::sema) mod role_values;
mod sizing;
pub(in crate::sema) mod try_protocol;
pub(in crate::sema) use binary_contract::pending_default as binary_pending_default;
pub(in crate::sema) use binary_contract::pending_member as binary_pending_member;
pub(in crate::sema) use binary_contract::{
    index_available, source_assignment, source_binary, source_index,
};
mod unary_contract;
use crate::{
    resolve::{
        bindings::Declaration, expansion::Report, model::DefId, package::Error, unit::FileId,
    },
    support::{bindings::LangItem, crates::CrateIdentity},
};
pub(super) use intrinsic_contracts::validate as validate_intrinsic;
pub(crate) use intrinsic_contracts::{black_box_type, strict_bodiless_intrinsic};
pub(crate) use layout::Selection;
pub(super) use layout::validate_member as validate_layout_member;
pub(crate) use needs_drop::NeedsDropSelection;
pub(super) use roles::validate as validate_traits;
pub(super) use sizing::validate as validate_sizing;
pub(in crate::sema) use unary_contract::{
    pending_member as unary_pending_member, source_neg, source_not,
};
#[cfg(test)]
#[path = "../../tests/invariants/panic_declarations.rs"]
mod panic_declarations;
#[cfg(test)]
#[path = "../../tests/invariants/postcondition_builders.rs"]
mod postcondition_tests;
#[cfg(test)]
#[path = "../../tests/invariants/slice_headers.rs"]
mod slice_headers;
#[cfg(test)]
#[path = "../../tests/invariants/provider_sizing.rs"]
mod tests;

pub(crate) struct Catalog {
    provider: CrateIdentity,
    bindings: binding_views::Bindings,
    sizing: Option<[DefId; 3]>,
    destruction_registration: Option<DefId>,
    async_destruction_registration: Option<Box<async_registration::Registration>>,
    traits: Option<Box<roles::Validated>>,
    call_effects: Option<Box<crate::support::hash::HashMap<DefId, calls::Effect>>>,
    pub(in crate::sema) call_contexts: Option<Box<super::bodies::CallContexts>>,
    pub(crate) value_reborrows: Option<Box<super::reborrow_adjustments::Adjustments>>,
    intrinsics: crate::support::hash::HashMap<DefId, intrinsic_contracts::Intrinsic>,
    attributes: [crate::resolve::bindings::HeaderAttributes; LangItem::ALL.len()],
    runtime_checks: runtime_checks::RuntimeCheckSession,
    native_layouts: Option<Box<inhabited_properties::Plans>>,
}
impl Catalog {
    /// A provider catalog cannot authenticate a different source report or mode.
    pub(crate) fn require_provider_report(&self, report: &Report) -> Result<(), &'static str> {
        self.runtime_checks.require_report(&report.package)?;
        if let binding_views::Bindings::Imported(imported) = &self.bindings {
            return imported.require_report(report, &self.provider);
        }
        let source = report.package.source_core()
            .ok_or("source catalog requires its actual provider report; SourceClient mode is not implemented")?;
        let reserved = report
            .resolution
            .source_bindings
            .as_deref()
            .ok_or("source provider report has no reserved declaration identities")?;
        if source.provider != self.provider
            || source.current != self.provider
            || reserved.provider != self.provider
        {
            return Err("source catalog belongs to another provider report");
        }
        Ok(())
    }
    pub(crate) fn reserve(report: &Report) -> Result<Option<Box<Self>>, Error> {
        if report.package.staged_consumer().is_some() {
            return Err(Error::unlocated(
                "private consumer facts require their owned staged constructor",
            ));
        }
        if report.package.source_client().is_some() {
            return binding_views::client_catalog(report)
                .map(Some)
                .map_err(Error::unlocated);
        }
        let Some(reserved) = report.resolution.source_bindings.as_deref() else {
            if report.package.source_core().is_some() {
                return Err(Error::at(
                    FileId(0),
                    0,
                    "source provider has no reserved declarations",
                ));
            }
            return Ok(None);
        };
        let source = report.package.source_core().ok_or_else(|| {
            Error::at(
                FileId(0),
                0,
                "source declarations have no provider configuration",
            )
        })?;
        if source.provider != reserved.provider || source.current != reserved.provider {
            return Err(Error::at(
                FileId(0),
                0,
                "source declaration provider identity changed",
            ));
        }
        vocab_semantics::require_supported(report, reserved)?;
        for kind in [LangItem::FormatArguments, LangItem::FormatArgument] {
            if let Some(declaration) = reserved.language(kind) {
                formatting::require_shape(report, declaration).map_err(|message| {
                    crate::sema::model::Declarations::error(report, declaration.origin, message)
                })?;
            }
        }
        for kind in [LangItem::MemSizeConst, LangItem::MemAlignConst] {
            if let Some(declaration) = reserved.language(kind)
                && (declaration.parent.is_none()
                    || report
                        .resolution
                        .definitions
                        .get(declaration.definition.0 as usize)
                        .is_none_or(|d| d.kind != crate::resolve::model::DefKind::Const))
            {
                return Err(crate::sema::model::Declarations::error(
                    report,
                    declaration.origin,
                    "source layout language item requires an actual associated constant",
                ));
            }
        }
        Ok(Some(Box::new(Self {
            provider: reserved.provider.clone(),
            bindings: binding_views::Bindings::Provider(
                binding_views::Provider::new(reserved).map_err(Error::unlocated)?,
            ),
            sizing: None,
            destruction_registration: None,
            async_destruction_registration: None,
            traits: None,
            call_effects: None,
            call_contexts: None,
            value_reborrows: None,
            intrinsics: reserved
                .intrinsics()
                .map(|entry| {
                    (
                        entry.declaration.definition,
                        intrinsic_contracts::Intrinsic::reserved(entry),
                    )
                })
                .collect(),
            attributes: LangItem::ALL.map(|role| reserved.role_attributes(role)),
            runtime_checks: runtime_checks::RuntimeCheckSession::new(&report.package),
            native_layouts: None,
        })))
    }
    pub(in crate::sema) fn reserve_staged(
        report: &Report,
        work: &mut crate::resolve::crates::ReservationWork,
    ) -> Result<Box<Self>, Error> {
        binding_views::staged_catalog(report, work)
    }
    /// Closure formation requires the actual completed source role family.
    /// This declaration gate confers neither an implementation nor call permission.
    pub(crate) fn require_closure_bindings(&self) -> Result<(), &'static str> {
        if self.sizing.is_none() {
            return Err("source closure typing requires validated source sizing bindings");
        }
        for role in [
            LangItem::Copy,
            LangItem::Clone,
            LangItem::CloneFn,
            LangItem::Tuple,
            LangItem::FnOnce,
            LangItem::FnMut,
            LangItem::Fn,
            LangItem::FnOnceOutput,
        ] {
            // The neutral identity also admits a consumer's imported family.
            if self.validated_role(role)?.is_none() {
                return Err(
                    "source closure typing requires actual source Copy and callable declarations",
                );
            }
        }
        if self
            .traits
            .as_ref()
            .is_none_or(|r| r.methods.iter().any(Option::is_none))
        {
            return Err("source closure typing requires completed callable member signatures");
        }
        Ok(())
    }
    pub(crate) fn language(&self, kind: LangItem) -> Option<Declaration> {
        match &self.bindings {
            binding_views::Bindings::Provider(languages) => languages.get(kind),
            binding_views::Bindings::Imported(_) => None,
        }
    }
    pub(crate) fn forces_dyn_incompatible(&self, definition: DefId) -> Result<bool, &'static str> {
        for role in [
            LangItem::Sized,
            LangItem::Destruct,
            LangItem::Unsize,
            LangItem::PointeeTrait,
        ] {
            if self
                .role(role)?
                .is_some_and(|declaration| declaration.definition == definition)
                && self.attributes[role.index()]
                    .contains(crate::resolve::bindings::HeaderAttribute::DynIncompatible)
            {
                if role == LangItem::Sized {
                    if self.sizing.is_none() {
                        return Err("source dyn restriction requires completed sizing headers");
                    }
                } else {
                    self.validated_role(role)?;
                }
                return Ok(true);
            }
        }
        Ok(false)
    }
    /// Reached source intrinsics require target-specific runtime selection even
    /// when bodyless declarations contributed no ordinary checked templates.
    pub(crate) fn has_intrinsics(&self) -> bool {
        !self.intrinsics.is_empty()
    }
    /// Reservation is enough to identify an obligation, never to answer it.
    pub(crate) fn sizing_kind(&self, definition: DefId) -> Result<Option<LangItem>, &'static str> {
        let mut found = None;
        for kind in [LangItem::Sized, LangItem::MetaSized, LangItem::PointeeSized] {
            if self.role(kind)?.is_some_and(|d| d.definition == definition) {
                found = Some(kind);
                break;
            }
        }
        if found.is_some() && self.sizing.is_none() {
            return Err("source sizing declarations require completed validation");
        }
        if let Some(kind) = found {
            self.validated_role(kind)?;
        }
        Ok(found)
    }
}

/// The caller already owns selected Builtin evidence for this exact predicate.
/// This validates its declaration family, not a new proof or a method target.
pub(in crate::sema) fn sizing_predicate(
    facts: &crate::sema::model::Declarations,
    predicate: crate::types::parameters::predicates::Predicate,
) -> Result<bool, &'static str> {
    let Some(catalog) = facts.source_bindings.as_deref() else {
        return Ok(false);
    };
    let crate::types::parameters::predicates::Bound::Trait(id) = predicate.bound else {
        return Ok(false);
    };
    let application = facts
        .types
        .trait_application(id)
        .ok_or("invalid source sizing application")?;
    if catalog.sizing_kind(DefId(application.item.0))?.is_none() {
        return Ok(false);
    }
    if facts
        .types
        .arguments(application.arguments)
        .is_none_or(|a| a.len() != 0)
    {
        return Err("source sizing application has unexpected arguments");
    }
    Ok(true)
}

/// This intrinsic trait classifies actual tuple types after its real header is sealed.
pub(crate) fn tuple_predicate(
    facts: &crate::sema::model::Declarations,
    predicate: crate::types::parameters::predicates::Predicate,
) -> Result<bool, &'static str> {
    let Some(catalog) = facts.source_bindings.as_deref() else {
        return Ok(false);
    };
    let Some((application, crate::support::constness::Constness::Ordinary)) =
        predicate.bound.trait_parts()
    else {
        return Ok(false);
    };
    let application = facts
        .types
        .trait_application(application)
        .ok_or("invalid Tuple trait application")?;
    let Some(declaration) = catalog.validated_role(crate::support::bindings::LangItem::Tuple)?
    else {
        return Ok(false);
    };
    Ok(application.item.0 == declaration.definition.0
        && facts
            .types
            .arguments(application.arguments)
            .is_some_and(|args| args.len() == 0)
        && matches!(
            facts.types.kind(predicate.ty),
            Some(crate::types::Kind::Tuple(_))
        ))
}

#[cfg(test)]
pub(crate) const fn validated_layout_bytes() -> usize {
    roles::layout_bytes()
}
