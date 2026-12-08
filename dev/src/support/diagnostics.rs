//! Phase-neutral warning identities have no printing or semantic permission.
/// One explicit compilation input; this never grants language or API permission.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LintCap {
    #[default]
    Uncapped,
    Allow,
}
impl LintCap {
    #[must_use]
    pub const fn suppresses_lints(self) -> bool {
        matches!(self, Self::Allow)
    }
    /// # Errors
    /// Other standard levels remain outside this finite driver profile.
    pub fn parse(value: &str) -> Result<Self, &'static str> {
        match value {
            "allow" => Ok(Self::Allow),
            _ => Err("unsupported lint cap; this profile implements only allow"),
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum WarningCode {
    Deprecated,
    DeprecatedInFuture,
    MissingDebugImplementations,
    MultipleSupertraitUpcastable,
    MissingDocs,
    Rust2021IncompatibleOrPatterns,
    AnonymousParameters,
    BareTraitObjects,
    EllipsisInclusiveRangePatterns,
    ArrayIntoIter,
    HiddenGlobReexports,
    IneffectiveUnstableTraitImpl,
    UnfulfilledLintExpectations,
    InvalidAtomicOrdering,
    InvalidNullArguments,
    InvalidReferenceCasting,
    UnreachablePatterns,
    UnusedMustUse,
    UnusedAttributes,
    UnusedVisibilities,
    UnstableSyntaxPreExpansion,
    DuplicateMacroAttributes,
    AmbiguousDeriveHelpers,
    MalformedDiagnosticAttributes,
    MalformedDiagnosticFormatLiterals,
    MisplacedDiagnosticAttributes,
    UnsafeOpInUnsafeFn,
    StaticMutRefs,
    DangerousImplicitAutorefs,
    DeprecatedSafe2024,
    InvalidDocAttributes,
    OverflowingLiterals,
    ImplicitProvenanceCasts,
    FfiUnwindCalls,
    UnreachablePub,
    PtrToIntegerTransmuteInConsts,
}
impl WarningCode {
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Deprecated => "deprecated",
            Self::DeprecatedInFuture => "deprecated_in_future",
            Self::MissingDebugImplementations => "missing_debug_implementations",
            Self::MultipleSupertraitUpcastable => "multiple_supertrait_upcastable",
            Self::MissingDocs => "missing_docs",
            Self::Rust2021IncompatibleOrPatterns => "rust_2021_incompatible_or_patterns",
            Self::AnonymousParameters => "anonymous_parameters",
            Self::BareTraitObjects => "bare_trait_objects",
            Self::EllipsisInclusiveRangePatterns => "ellipsis_inclusive_range_patterns",
            Self::ArrayIntoIter => "array_into_iter",
            Self::HiddenGlobReexports => "hidden_glob_reexports",
            Self::IneffectiveUnstableTraitImpl => "ineffective_unstable_trait_impl",
            Self::UnfulfilledLintExpectations => "unfulfilled_lint_expectations",
            Self::InvalidAtomicOrdering => "invalid_atomic_ordering",
            Self::InvalidNullArguments => "invalid_null_arguments",
            Self::InvalidReferenceCasting => "invalid_reference_casting",
            Self::UnreachablePatterns => "unreachable_patterns",
            Self::UnusedMustUse => "unused_must_use",
            Self::UnusedAttributes => "unused_attributes",
            Self::UnusedVisibilities => "unused_visibilities",
            Self::UnstableSyntaxPreExpansion => "unstable_syntax_pre_expansion",
            Self::DuplicateMacroAttributes => "duplicate_macro_attributes",
            Self::AmbiguousDeriveHelpers => "ambiguous_derive_helpers",
            Self::MalformedDiagnosticAttributes => "malformed_diagnostic_attributes",
            Self::MalformedDiagnosticFormatLiterals => "malformed_diagnostic_format_literals",
            Self::MisplacedDiagnosticAttributes => "misplaced_diagnostic_attributes",
            Self::UnsafeOpInUnsafeFn => "unsafe_op_in_unsafe_fn",
            Self::StaticMutRefs => "static_mut_refs",
            Self::DangerousImplicitAutorefs => "dangerous_implicit_autorefs",
            Self::DeprecatedSafe2024 => "deprecated_safe_2024",
            Self::InvalidDocAttributes => "invalid_doc_attributes",
            Self::OverflowingLiterals => "overflowing_literals",
            Self::ImplicitProvenanceCasts => "implicit_provenance_casts",
            Self::FfiUnwindCalls => "ffi_unwind_calls",
            Self::UnreachablePub => "unreachable_pub",
            Self::PtrToIntegerTransmuteInConsts => "ptr_to_integer_transmute_in_consts",
        }
    }
}
