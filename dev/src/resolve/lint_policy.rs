//! Source-owned lexical lint rules are shared by expansion diagnostics and semantics.
mod attribute_changes;
mod deprecated_since;
mod expectations;
mod ineffective_headers;
mod suggestions;
pub(crate) use deprecated_since::transported_active;
pub(crate) use expectations::{
    DeprecationNotice, EarlyDeprecation, ExpectationId, PendingExpectation, Progress,
    SourceDeprecation,
};
pub(crate) use ineffective_headers::{DeclarationAnnotation, ImplAnnotation};
pub(crate) mod producer;
use crate::resolve::{package::Error, unit::NodeKey};
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Level {
    Allow,
    Expect,
    Warn,
    Deny,
    Forbid,
}
impl Level {
    pub(crate) fn denies(self) -> bool {
        matches!(self, Self::Deny | Self::Forbid)
    }
}
#[derive(Clone, Copy)]
pub(crate) struct Policy {
    pub(crate) operation: Level,
    pub(crate) reference: Level,
    pub(crate) dangerous_autorefs: Level,
    pub(crate) deprecated_safe_2024: Level,
    pub(crate) operation_explicit: bool,
    pub(crate) atomic_ordering: Level,
    pub(crate) invalid_null_arguments: Level,
    pub(crate) invalid_reference_casting: Level,
    pub(crate) unreachable_patterns: Level,
    pub(crate) must_use: Level,
    pub(crate) unused_attributes: Level,
    pub(crate) invalid_doc_attributes: Level,
    pub(crate) unused_visibilities: Level,
    pub(crate) duplicate_macro_attributes: Level,
    pub(crate) ambiguous_derive_helpers: Level,
    pub(crate) diagnostic_attributes: [Level; 3],
    pub(crate) deprecated: Level,
    pub(crate) unfulfilled: Level,
    pub(crate) hidden_glob_reexports: Level,
    pub(crate) ineffective_unstable_trait_impl: Level,
    pub(crate) overflowing_literals: Level,
    pub(crate) implicit_provenance_casts: Level,
    pub(crate) unreachable_pub: Level,
    pub(crate) ptr_to_integer_transmute_in_consts: Level,
    pub(crate) deprecated_in_future: Level,
    pub(crate) missing_debug_implementations: Level,
    pub(crate) ffi_unwind_calls: Level,
    pub(crate) multiple_supertrait_upcastable: Level,
    pub(crate) missing_docs: Level,
    pub(crate) rust_2021_incompatible_or_patterns: Level,
    pub(crate) anonymous_parameters: Level,
    pub(crate) bare_trait_objects: Level,
    pub(crate) ellipsis_inclusive_range_patterns: Level,
    pub(crate) array_into_iter: Level,
    expectations: [Option<ExpectationId>; 35],
    expectation_end: u8,
    pub(crate) deprecated_origin: Option<producer::Tail>,
    pub(crate) deprecation_explicit: bool,
}
impl Policy {
    pub(crate) const CAPPED: Self =
        Self::DEFAULT.capped(crate::support::diagnostics::LintCap::Allow);
    pub(crate) const fn capped(self, cap: crate::support::diagnostics::LintCap) -> Self {
        if !cap.suppresses_lints() {
            return self;
        }
        Self {
            operation: Level::Allow,
            reference: Level::Allow,
            dangerous_autorefs: Level::Allow,
            deprecated_safe_2024: Level::Allow,
            atomic_ordering: Level::Allow,
            invalid_null_arguments: Level::Allow,
            invalid_reference_casting: Level::Allow,
            unreachable_patterns: Level::Allow,
            must_use: Level::Allow,
            unused_attributes: Level::Allow,
            invalid_doc_attributes: Level::Allow,
            unused_visibilities: Level::Allow,
            duplicate_macro_attributes: Level::Allow,
            ambiguous_derive_helpers: Level::Allow,
            diagnostic_attributes: [Level::Allow; 3],
            deprecated: Level::Allow,
            deprecated_in_future: Level::Allow,
            missing_debug_implementations: Level::Allow,
            ffi_unwind_calls: Level::Allow,
            multiple_supertrait_upcastable: Level::Allow,
            missing_docs: Level::Allow,
            rust_2021_incompatible_or_patterns: Level::Allow,
            anonymous_parameters: Level::Allow,
            bare_trait_objects: Level::Allow,
            ellipsis_inclusive_range_patterns: Level::Allow,
            array_into_iter: Level::Allow,
            unfulfilled: Level::Allow,
            hidden_glob_reexports: Level::Allow,
            ineffective_unstable_trait_impl: Level::Allow,
            overflowing_literals: Level::Allow,
            implicit_provenance_casts: Level::Allow,
            unreachable_pub: Level::Allow,
            ptr_to_integer_transmute_in_consts: Level::Allow,
            ..self
        }
    }
    pub(crate) const DEFAULT: Self = Self {
        operation: Level::Warn,
        reference: Level::Deny,
        dangerous_autorefs: Level::Deny,
        deprecated_safe_2024: Level::Allow,
        operation_explicit: false,
        atomic_ordering: Level::Deny,
        invalid_null_arguments: Level::Deny,
        invalid_reference_casting: Level::Deny,
        unreachable_patterns: Level::Warn,
        must_use: Level::Warn,
        unused_attributes: Level::Warn,
        invalid_doc_attributes: Level::Warn,
        unused_visibilities: Level::Warn,
        duplicate_macro_attributes: Level::Warn,
        ambiguous_derive_helpers: Level::Warn,
        diagnostic_attributes: [Level::Warn; 3],
        deprecated: Level::Warn,
        unfulfilled: Level::Warn,
        hidden_glob_reexports: Level::Warn,
        ineffective_unstable_trait_impl: Level::Deny,
        overflowing_literals: Level::Deny,
        implicit_provenance_casts: Level::Allow,
        unreachable_pub: Level::Allow,
        ptr_to_integer_transmute_in_consts: Level::Warn,
        deprecated_in_future: Level::Allow,
        missing_debug_implementations: Level::Allow,
        ffi_unwind_calls: Level::Allow,
        multiple_supertrait_upcastable: Level::Allow,
        missing_docs: Level::Allow,
        rust_2021_incompatible_or_patterns: Level::Allow,
        anonymous_parameters: Level::Warn,
        bare_trait_objects: Level::Warn,
        ellipsis_inclusive_range_patterns: Level::Warn,
        array_into_iter: Level::Warn,
        expectations: [None; 35],
        expectation_end: 0,
        deprecated_origin: None,
        deprecation_explicit: false,
    };
}
impl Default for Policy {
    fn default() -> Self {
        Self::DEFAULT
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Lint {
    Operation,
    Reference,
    AtomicOrdering,
    InvalidNullArguments,
    InvalidReferenceCasting,
    UnreachablePatterns,
    MustUse,
    UnusedAttributes,
    UnusedVisibilities,
    DuplicateMacroAttributes,
    AmbiguousDeriveHelpers,
    DiagnosticAttributes(u8),
    Deprecated,
    DeprecatedInFuture,
    MissingDebugImplementations,
    FfiUnwindCalls,
    MultipleSupertraitUpcastable,
    MissingDocs,
    Rust2021IncompatibleOrPatterns,
    AnonymousParameters,
    BareTraitObjects,
    EllipsisInclusiveRangePatterns,
    ArrayIntoIter,
    UnfulfilledExpectations,
    HiddenGlobReexports,
    IneffectiveUnstableTraitImpl,
    DangerousImplicitAutorefs,
    DeprecatedSafe2024,
    InvalidDocAttributes,
    OverflowingLiterals,
    ImplicitProvenanceCasts,
    UnreachablePub,
    PtrToIntegerTransmuteInConsts,
}
pub(crate) struct Change {
    pub(crate) lint: Lint,
    pub(crate) level: Level,
    pub(crate) offset: u32,
    pub(crate) expectation: Option<ExpectationId>,
}

#[derive(Clone, Copy)]
pub(crate) struct Violation {
    pub key: NodeKey,
    pub offset: u32,
    pub message: &'static str,
}
impl From<Violation> for Error {
    fn from(error: Violation) -> Self {
        Self::at(error.key.file, error.offset, error.message)
    }
}
impl Policy {
    pub(crate) fn apply(
        &mut self,
        key: NodeKey,
        change: &Change,
        cap: crate::support::diagnostics::LintCap,
    ) -> Result<(), Violation> {
        if change.lint == Lint::Deprecated {
            self.deprecation_explicit = true;
        }
        if change.lint == Lint::Operation {
            self.operation_explicit = true;
        }
        let level = match change.lint {
            Lint::Deprecated => &mut self.deprecated,
            Lint::DeprecatedInFuture => &mut self.deprecated_in_future,
            Lint::HiddenGlobReexports => &mut self.hidden_glob_reexports,
            Lint::IneffectiveUnstableTraitImpl => &mut self.ineffective_unstable_trait_impl,
            Lint::UnfulfilledExpectations => &mut self.unfulfilled,
            Lint::Operation => &mut self.operation,
            Lint::Reference => &mut self.reference,
            Lint::DangerousImplicitAutorefs => &mut self.dangerous_autorefs,
            Lint::DeprecatedSafe2024 => &mut self.deprecated_safe_2024,
            Lint::AtomicOrdering => &mut self.atomic_ordering,
            Lint::InvalidNullArguments => &mut self.invalid_null_arguments,
            Lint::InvalidReferenceCasting => &mut self.invalid_reference_casting,
            Lint::UnreachablePatterns => &mut self.unreachable_patterns,
            Lint::MustUse => &mut self.must_use,
            Lint::UnusedAttributes => &mut self.unused_attributes,
            Lint::InvalidDocAttributes => &mut self.invalid_doc_attributes,
            Lint::OverflowingLiterals => &mut self.overflowing_literals,
            Lint::ImplicitProvenanceCasts => &mut self.implicit_provenance_casts,
            Lint::UnreachablePub => &mut self.unreachable_pub,
            Lint::PtrToIntegerTransmuteInConsts => &mut self.ptr_to_integer_transmute_in_consts,
            Lint::MissingDebugImplementations => &mut self.missing_debug_implementations,
            Lint::FfiUnwindCalls => &mut self.ffi_unwind_calls,
            Lint::MultipleSupertraitUpcastable => &mut self.multiple_supertrait_upcastable,
            Lint::MissingDocs => &mut self.missing_docs,
            Lint::Rust2021IncompatibleOrPatterns => &mut self.rust_2021_incompatible_or_patterns,
            Lint::AnonymousParameters => &mut self.anonymous_parameters,
            Lint::BareTraitObjects => &mut self.bare_trait_objects,
            Lint::EllipsisInclusiveRangePatterns => &mut self.ellipsis_inclusive_range_patterns,
            Lint::ArrayIntoIter => &mut self.array_into_iter,
            Lint::UnusedVisibilities => &mut self.unused_visibilities,
            Lint::DuplicateMacroAttributes => &mut self.duplicate_macro_attributes,
            Lint::AmbiguousDeriveHelpers => &mut self.ambiguous_derive_helpers,
            Lint::DiagnosticAttributes(index) => {
                &mut self.diagnostic_attributes[usize::from(index)]
            }
        };
        if *level == Level::Forbid {
            if matches!(change.level, Level::Allow | Level::Warn | Level::Expect)
                && !cap.suppresses_lints()
            {
                return Err(Violation {
                    key,
                    offset: change.offset,
                    message: change.lint.forbidden_message(),
                });
            }
            return Ok(());
        }
        if change.lint != Lint::UnfulfilledExpectations || change.level != Level::Expect {
            *level = change.level;
            self.set_expectation(change.lint, change.expectation);
        }
        Ok(())
    }

    fn set_expectation(&mut self, lint: Lint, expectation: Option<ExpectationId>) {
        let slot = lint.index();
        self.expectations[slot] = expectation;
        let mut end = usize::from(self.expectation_end);
        if expectation.is_some() {
            end = end.max(slot + 1);
        } else if slot + 1 == end {
            end = self.expectations[..slot]
                .iter()
                .rposition(Option::is_some)
                .map_or(0, |last| last + 1);
        }
        self.expectation_end = u8::try_from(end).unwrap_or(u8::MAX);
    }
}

impl Lint {
    fn forbidden_message(self) -> &'static str {
        match self {
            Self::Deprecated => "forbidden deprecated lint cannot be weakened",
            Self::DeprecatedInFuture => "forbidden deprecated_in_future lint cannot be weakened",
            Self::HiddenGlobReexports => "forbidden hidden_glob_reexports lint cannot be weakened",
            Self::IneffectiveUnstableTraitImpl => {
                "forbidden ineffective_unstable_trait_impl lint cannot be weakened"
            }
            Self::UnfulfilledExpectations => {
                "forbidden unfulfilled_lint_expectations lint cannot be weakened"
            }
            Self::DangerousImplicitAutorefs => {
                "forbidden dangerous_implicit_autorefs lint cannot be weakened"
            }
            Self::AtomicOrdering => "forbidden atomic ordering lint cannot be weakened",
            Self::UnreachablePatterns => "forbidden unreachable pattern lint cannot be weakened",
            Self::MustUse => "forbidden unused_must_use lint cannot be weakened",
            Self::UnusedAttributes => "forbidden unused_attributes lint cannot be weakened",
            Self::InvalidDocAttributes => {
                "forbidden invalid_doc_attributes lint cannot be weakened"
            }
            Self::OverflowingLiterals => "forbidden overflowing_literals lint cannot be weakened",
            Self::ImplicitProvenanceCasts => {
                "forbidden implicit_provenance_casts lint cannot be weakened"
            }
            Self::UnreachablePub => "forbidden unreachable_pub lint cannot be weakened",
            Self::InvalidNullArguments => {
                "forbidden invalid_null_arguments lint cannot be weakened"
            }
            Self::InvalidReferenceCasting => {
                "forbidden invalid_reference_casting lint cannot be weakened"
            }
            Self::PtrToIntegerTransmuteInConsts => {
                "forbidden ptr_to_integer_transmute_in_consts lint cannot be weakened"
            }
            Self::MissingDebugImplementations => {
                "forbidden missing_debug_implementations lint cannot be weakened"
            }
            Self::FfiUnwindCalls => "forbidden ffi_unwind_calls lint cannot be weakened",
            Self::MultipleSupertraitUpcastable => {
                "forbidden multiple_supertrait_upcastable lint cannot be weakened"
            }
            Self::MissingDocs => "forbidden missing_docs lint cannot be weakened",
            Self::Rust2021IncompatibleOrPatterns => {
                "forbidden rust_2021_incompatible_or_patterns lint cannot be weakened"
            }
            Self::AnonymousParameters => "forbidden anonymous_parameters lint cannot be weakened",
            Self::BareTraitObjects => "forbidden bare_trait_objects lint cannot be weakened",
            Self::EllipsisInclusiveRangePatterns => {
                "forbidden ellipsis_inclusive_range_patterns lint cannot be weakened"
            }
            Self::ArrayIntoIter => "forbidden array_into_iter lint cannot be weakened",
            Self::UnusedVisibilities => "forbidden unused_visibilities lint cannot be weakened",
            Self::DuplicateMacroAttributes => {
                "forbidden duplicate_macro_attributes lint cannot be weakened"
            }
            Self::AmbiguousDeriveHelpers => {
                "forbidden ambiguous_derive_helpers lint cannot be weakened"
            }
            Self::DiagnosticAttributes(_) => {
                "forbidden diagnostic attribute lint cannot be weakened"
            }
            _ => "forbidden unsafe lint cannot be weakened",
        }
    }

    pub(crate) const fn index(self) -> usize {
        match self {
            Self::Operation => 0,
            Self::Reference => 1,
            Self::AtomicOrdering => 2,
            Self::UnreachablePatterns => 3,
            Self::MustUse => 4,
            Self::UnusedAttributes => 5,
            Self::UnusedVisibilities => 6,
            Self::DuplicateMacroAttributes => 7,
            Self::AmbiguousDeriveHelpers => 8,
            Self::DiagnosticAttributes(index) => 9 + index as usize,
            Self::Deprecated => 12,
            Self::UnfulfilledExpectations => 13,
            Self::HiddenGlobReexports => 14,
            Self::IneffectiveUnstableTraitImpl => 15,
            Self::DangerousImplicitAutorefs => 16,
            Self::DeprecatedSafe2024 => 17,
            Self::InvalidDocAttributes => 18,
            Self::OverflowingLiterals => 19,
            Self::ImplicitProvenanceCasts => 20,
            Self::UnreachablePub => 21,
            Self::PtrToIntegerTransmuteInConsts => 22,
            Self::DeprecatedInFuture => 23,
            Self::MissingDebugImplementations => 24,
            Self::FfiUnwindCalls => 25,
            Self::MultipleSupertraitUpcastable => 26,
            Self::MissingDocs => 27,
            Self::Rust2021IncompatibleOrPatterns => 28,
            Self::AnonymousParameters => 29,
            Self::BareTraitObjects => 30,
            Self::EllipsisInclusiveRangePatterns => 31,
            Self::ArrayIntoIter => 32,
            Self::InvalidNullArguments => 33,
            Self::InvalidReferenceCasting => 34,
        }
    }
}
impl Policy {
    pub(crate) fn expectation_ids(&self) -> &[Option<ExpectationId>] {
        &self.expectations[..usize::from(self.expectation_end)]
    }
    pub(crate) fn expectation(&self, lint: Lint) -> Option<ExpectationId> {
        self.expectations[lint.index()]
    }
}

impl Lint {
    pub(crate) const fn warning(code: crate::support::diagnostics::WarningCode) -> Option<Self> {
        use crate::support::diagnostics::WarningCode as W;
        Some(match code {
            W::Deprecated => Self::Deprecated,
            W::DeprecatedInFuture => Self::DeprecatedInFuture,
            W::HiddenGlobReexports => Self::HiddenGlobReexports,
            W::IneffectiveUnstableTraitImpl => Self::IneffectiveUnstableTraitImpl,
            W::UnfulfilledLintExpectations => Self::UnfulfilledExpectations,
            W::InvalidAtomicOrdering => Self::AtomicOrdering,
            W::InvalidNullArguments => Self::InvalidNullArguments,
            W::InvalidReferenceCasting => Self::InvalidReferenceCasting,
            W::UnreachablePatterns => Self::UnreachablePatterns,
            W::UnusedMustUse => Self::MustUse,
            W::UnusedAttributes => Self::UnusedAttributes,
            W::UnusedVisibilities => Self::UnusedVisibilities,
            W::DuplicateMacroAttributes => Self::DuplicateMacroAttributes,
            W::AmbiguousDeriveHelpers => Self::AmbiguousDeriveHelpers,
            W::MalformedDiagnosticAttributes => Self::DiagnosticAttributes(0),
            W::MalformedDiagnosticFormatLiterals => Self::DiagnosticAttributes(1),
            W::MisplacedDiagnosticAttributes => Self::DiagnosticAttributes(2),
            W::UnsafeOpInUnsafeFn => Self::Operation,
            W::StaticMutRefs => Self::Reference,
            W::DangerousImplicitAutorefs => Self::DangerousImplicitAutorefs,
            W::DeprecatedSafe2024 => Self::DeprecatedSafe2024,
            W::InvalidDocAttributes => Self::InvalidDocAttributes,
            W::OverflowingLiterals => Self::OverflowingLiterals,
            W::ImplicitProvenanceCasts => Self::ImplicitProvenanceCasts,
            W::FfiUnwindCalls => Self::FfiUnwindCalls,
            W::UnreachablePub => Self::UnreachablePub,
            W::PtrToIntegerTransmuteInConsts => Self::PtrToIntegerTransmuteInConsts,
            W::MissingDebugImplementations => Self::MissingDebugImplementations,
            W::MultipleSupertraitUpcastable => Self::MultipleSupertraitUpcastable,
            W::MissingDocs => Self::MissingDocs,
            W::Rust2021IncompatibleOrPatterns => Self::Rust2021IncompatibleOrPatterns,
            W::AnonymousParameters => Self::AnonymousParameters,
            W::BareTraitObjects => Self::BareTraitObjects,
            W::EllipsisInclusiveRangePatterns => Self::EllipsisInclusiveRangePatterns,
            W::ArrayIntoIter => Self::ArrayIntoIter,
            W::UnstableSyntaxPreExpansion => return None,
        })
    }
}

impl Lint {
    pub(super) fn mask(self) -> Option<u64> {
        1_u64.checked_shl(u32::try_from(self.index()).ok()?)
    }
}

#[cfg(test)]
const _: () = assert!(size_of::<Policy>() <= 268);
