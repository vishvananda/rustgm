//! Source-provider admission consumes retained root attributes before any fallback.
use super::{Context, Source, SourceCore};
use crate::{
    resolve::{
        package::Error,
        stability::Library,
        unit::{FileId, Unit},
    },
    support::bindings::Mode,
    syntax::attribute::Input,
};

#[derive(Clone, Default)]
pub(in crate::resolve) struct Features([u64; 2]);
#[derive(Clone, Copy)]
pub(in crate::resolve) enum Feature {
    NoCore,
    LangItems,
    Intrinsics,
    RustcAttributes,
    NeverType,
    ExpressionAttributes,
    ConstTrait,
    UnboxedClosures,
    AutoTraits,
    NegativeImpls,
    FreezeImpls,
    Fundamental,
    DeclarativeMacros,
    InternalMacroAllowance,
    InternalUnsafeLint,
    CfgUbChecks,
    F16,
    F128,
    ImplRestriction,
    MinSpecialization,
    Specialization,
    TraitAlias,
    PatternTypeMacro,
    PatternTypes,
    ExternTypes = 24,
    FinalAssociatedFunctions = 25,
    MarkerTraitAttr = 26,
    TryBlocks = 27,
    ConstClosures = 28,
    MetavariableConcat = 29,
    CoverageAttribute = 30,
    MetavariableExpressions = 31,
    CfgTargetHasAtomic = 32,
    ReprSimd = 33,
    SimdFfi = 34,
    CpuApx = 35,
    CpuAvx10 = 36,
    CpuClflushopt = 37,
    CpuErmsb = 38,
    CpuFma4 = 39,
    CpuLahfsahf = 40,
    CpuMovrs = 41,
    CpuPrfchw = 42,
    CpuRtm = 43,
    CpuAmx = 44,
    CpuX87 = 45,
    CpuXop = 46,
    CfgSanitize = 47,
    BuiltinSyntax = 48,
    OffsetOfEnum = 49,
    DeprecatedSuggestion = 50,
    PreludeImport = 51,
    RustdocInternals = 52,
    MustNotSuspend = 53,
    OptimizeAttribute = 54,
    TransparentUnions = 55,
    AdtConstParams = 56,
    CfgFloatReliability = 57,
    AbiUnadjusted = 58,
    DocCfg = 59,
    DocNotableTrait = 60,
    DiagnosticConst = 61,
    DiagnosticUnmatched = 62,
    LinkCfg = 63,
    LinkLlvmIntrinsics = 64,
    UnsizedFnParams = 65,
    NegativeCoherence = 66,
    AsyncDrop = 67,
    CVariadic = 68,
    ConstCVariadic = 69,
    ArbitrarySelfTypes = 70,
    ArbitrarySelfTypesPointers = 71,
    ConstPreciseLiveDrops = 72,
    NewRange = 73,
    Reborrow = 74,
    InherentAssociatedTypes = 75,
    /// The internal language feature that admits `#![compiler_builtins]`.
    CompilerBuiltins = 76,
    /// The internal language feature that admits `#![needs_allocator]` and
    /// `#![default_lib_allocator]`.
    AllocatorInternals = 77,
    /// The language feature that admits `#[may_dangle]` on a parameter of a
    /// `Drop` impl.
    DropckEyepatch = 78,
    /// The diagnostic feature that enables `#[diagnostic::on_move]`
    /// directives on a type's declaration.
    DiagnosticMove = 79,
    ThreadLocal = 80,
    CfgTargetThreadLocal = 81,
    PanicRuntime = 82,
    NeedsPanicRuntime = 83,
    TypeAliasImplTrait = 84,
    UsedWithArg = 85,
    FfiConst = 86,
    FfiPure = 87,
    CfiEncoding = 88,
    Linkage = 89,
    CfgSanitizerCfi = 90,
    DocMasked = 91,
    AsmGotoWithOutputs = 92,
    AsmUnwind = 93,
    AbiCustom = 94,
    AsmExperimentalReg = 95,
    CoroutineTrait = 96,
    Coroutines = 97,
    GenBlocks = 98,
    SuperLet = 99,
    OffsetOfSlice = 100,
}

#[cfg(test)]
#[path = "../../../tests/invariants/documentation_options.rs"]
mod documentation;

#[cfg(test)]
#[path = "../../../tests/invariants/llvm_linkage.rs"]
mod llvm;

#[cfg(test)]
#[path = "../../../tests/invariants/architecture_requests.rs"]
mod targets;

impl Feature {
    pub(super) const fn cpu_gate(gate: crate::support::cpu_features::Gate) -> Self {
        use crate::support::cpu_features::Gate;
        match gate {
            Gate::Apx => Self::CpuApx,
            Gate::Avx10 => Self::CpuAvx10,
            Gate::Clflushopt => Self::CpuClflushopt,
            Gate::Ermsb => Self::CpuErmsb,
            Gate::Fma4 => Self::CpuFma4,
            Gate::Lahfsahf => Self::CpuLahfsahf,
            Gate::Movrs => Self::CpuMovrs,
            Gate::Prfchw => Self::CpuPrfchw,
            Gate::Rtm => Self::CpuRtm,
            Gate::Amx => Self::CpuAmx,
            Gate::X87 => Self::CpuX87,
            Gate::Xop => Self::CpuXop,
        }
    }
}
/// Recognizing a gate request is not evidence that its active constructs work.
enum Request {
    Capability(Feature),
    /// A requested library instability still requires its actual declaration inventory.
    Library(Feature),
    /// A known request grants no permission for an unsupported semantic consumer.
    NoCapability,
}
impl Request {
    #[expect(
        clippy::too_many_lines,
        reason = "the exact language and library request names form one registry"
    )]
    fn named(name: &str) -> Option<Self> {
        Some(match name {
            "prelude_import" => Self::Capability(Feature::PreludeImport),
            "used_with_arg" => Self::Capability(Feature::UsedWithArg),
            "ffi_const" => Self::Capability(Feature::FfiConst),
            "ffi_pure" => Self::Capability(Feature::FfiPure),
            "cfi_encoding" => Self::Capability(Feature::CfiEncoding),
            "linkage" => Self::Capability(Feature::Linkage),
            "new_range" => Self::Capability(Feature::NewRange),
            "reborrow" => Self::Capability(Feature::Reborrow),
            "inherent_associated_types" => Self::Capability(Feature::InherentAssociatedTypes),
            "must_not_suspend" => Self::Capability(Feature::MustNotSuspend),
            "no_core" => Self::Capability(Feature::NoCore),
            "compiler_builtins" => Self::Capability(Feature::CompilerBuiltins),
            "panic_runtime" => Self::Capability(Feature::PanicRuntime),
            "needs_panic_runtime" => Self::Capability(Feature::NeedsPanicRuntime),
            "type_alias_impl_trait" => Self::Library(Feature::TypeAliasImplTrait),
            "allocator_internals" => Self::Capability(Feature::AllocatorInternals),
            "dropck_eyepatch" => Self::Capability(Feature::DropckEyepatch),
            "abi_unadjusted" => Self::Capability(Feature::AbiUnadjusted),
            "abi_custom" => Self::Capability(Feature::AbiCustom),
            "lang_items" => Self::Capability(Feature::LangItems),
            "intrinsics" => Self::Capability(Feature::Intrinsics),
            "rustc_attrs" => Self::Capability(Feature::RustcAttributes),
            // This is a pinned language feature, not a library instability.
            // Documentation metadata grants no type, body or execution authority.
            "rustdoc_internals" => Self::Capability(Feature::RustdocInternals),
            "link_llvm_intrinsics" => Self::Capability(Feature::LinkLlvmIntrinsics),
            "coroutines" => Self::Capability(Feature::Coroutines),
            "gen_blocks" => Self::Capability(Feature::GenBlocks),
            "unsized_fn_params" => Self::Capability(Feature::UnsizedFnParams),
            "arbitrary_self_types" => Self::Library(Feature::ArbitrarySelfTypes),
            "arbitrary_self_types_pointers" => {
                Self::Capability(Feature::ArbitrarySelfTypesPointers)
            }
            "with_negative_coherence" => Self::Capability(Feature::NegativeCoherence),
            "link_cfg" => Self::Capability(Feature::LinkCfg),
            "doc_cfg" => Self::Capability(Feature::DocCfg),
            "doc_notable_trait" => Self::Capability(Feature::DocNotableTrait),
            "doc_masked" => Self::Capability(Feature::DocMasked),
            "diagnostic_on_const" => Self::Capability(Feature::DiagnosticConst),
            "diagnostic_on_unmatched_args" => Self::Capability(Feature::DiagnosticUnmatched),
            "diagnostic_on_move" => Self::Capability(Feature::DiagnosticMove),
            "thread_local" => Self::Capability(Feature::ThreadLocal),
            "never_type" => Self::Capability(Feature::NeverType),
            "stmt_expr_attributes" => Self::Capability(Feature::ExpressionAttributes),
            "const_trait_impl" => Self::Capability(Feature::ConstTrait),
            "c_variadic" => Self::Capability(Feature::CVariadic),
            "const_c_variadic" => Self::Library(Feature::ConstCVariadic),
            "const_precise_live_drops" => Self::Capability(Feature::ConstPreciseLiveDrops),
            "min_adt_const_params" | "adt_const_params" => Self::Library(Feature::AdtConstParams),
            "async_drop" => Self::Library(Feature::AsyncDrop),
            "coroutine_trait" => Self::Library(Feature::CoroutineTrait),
            "unboxed_closures" => Self::Capability(Feature::UnboxedClosures),
            "auto_traits" => Self::Capability(Feature::AutoTraits),
            "negative_impls" => Self::Capability(Feature::NegativeImpls),
            "freeze_impls" => Self::Capability(Feature::FreezeImpls),
            "fundamental" => Self::Capability(Feature::Fundamental),
            "decl_macro" => Self::Capability(Feature::DeclarativeMacros),
            "allow_internal_unstable" => Self::Capability(Feature::InternalMacroAllowance),
            "allow_internal_unsafe" => Self::Capability(Feature::InternalUnsafeLint),
            "cfg_ub_checks" => Self::Capability(Feature::CfgUbChecks),
            "cfg_target_has_atomic" => Self::Capability(Feature::CfgTargetHasAtomic),
            "cfg_target_thread_local" => Self::Capability(Feature::CfgTargetThreadLocal),
            "cfg_sanitize" => Self::Capability(Feature::CfgSanitize),
            "cfg_sanitizer_cfi" => Self::Capability(Feature::CfgSanitizerCfi),
            "cfg_target_has_reliable_f16_f128" => Self::Capability(Feature::CfgFloatReliability),
            "builtin_syntax" => Self::Capability(Feature::BuiltinSyntax),
            "offset_of_enum" => Self::Capability(Feature::OffsetOfEnum),
            "offset_of_slice" => Self::Capability(Feature::OffsetOfSlice),
            "asm_goto_with_outputs" => Self::Capability(Feature::AsmGotoWithOutputs),
            "asm_unwind" => Self::Capability(Feature::AsmUnwind),
            "asm_experimental_reg" => Self::Capability(Feature::AsmExperimentalReg),
            "deprecated_suggestion" => Self::Capability(Feature::DeprecatedSuggestion),
            "f16" => Self::Capability(Feature::F16),
            "f128" => Self::Capability(Feature::F128),
            "impl_restriction" => Self::Capability(Feature::ImplRestriction),
            "min_specialization" => Self::Capability(Feature::MinSpecialization),
            "specialization" => Self::Capability(Feature::Specialization),
            "trait_alias" => Self::Capability(Feature::TraitAlias),
            "extern_types" => Self::Capability(Feature::ExternTypes),
            "final_associated_functions" => Self::Capability(Feature::FinalAssociatedFunctions),
            "marker_trait_attr" => Self::Capability(Feature::MarkerTraitAttr),
            "try_blocks" => Self::Capability(Feature::TryBlocks),
            "super_let" => Self::Capability(Feature::SuperLet),
            "const_closures" => Self::Capability(Feature::ConstClosures),
            "macro_metavar_expr_concat" => Self::Capability(Feature::MetavariableConcat),
            "macro_metavar_expr" => Self::Capability(Feature::MetavariableExpressions),
            "repr_simd" => Self::Capability(Feature::ReprSimd),
            "simd_ffi" => Self::Capability(Feature::SimdFfi),
            "coverage_attribute" => Self::Capability(Feature::CoverageAttribute),
            "optimize_attribute" => Self::Capability(Feature::OptimizeAttribute),
            "transparent_unions" => Self::Capability(Feature::TransparentUnions),
            "pattern_type_macro" => Self::Library(Feature::PatternTypeMacro),
            "pattern_types" => Self::Capability(Feature::PatternTypes),
            // Requests alone grant no operation permission. Const-drop/assembly
            // execution and documentation/advisory producers need their own proof.
            // rustc checks `alloc_error_handler` only as the stability of
            // core's attribute macro; the expansion needs no capability.
            "alloc_error_handler"
            | "const_destruct"
            | "asm_experimental_arch"
            | "multiple_supertrait_upcastable"
            | "intra_doc_pointers"
            | "strict_provenance_lints" => Self::NoCapability,
            _ if crate::support::cpu_features::foreign_request(name) => Self::NoCapability,
            _ => Self::Capability(Feature::cpu_gate(
                crate::support::cpu_features::Gate::named(name)?,
            )),
        })
    }
}
impl Features {
    pub(in crate::resolve) fn has(&self, feature: Feature) -> bool {
        let index = feature as usize;
        self.0[index / 64] & (1_u64 << (index % 64)) != 0
    }
    fn needs_local_owner(&self) -> bool {
        self.has(Feature::AdtConstParams)
            || self.has(Feature::AsyncDrop)
            || self.has(Feature::CVariadic)
            || self.has(Feature::ConstCVariadic)
            || self.has(Feature::ConstPreciseLiveDrops)
            || self.has(Feature::Fundamental)
            || self.has(Feature::ConstTrait)
            || self.has(Feature::NegativeImpls)
            || self.has(Feature::PreludeImport)
            || self.has(Feature::OptimizeAttribute)
            || self.has(Feature::MustNotSuspend)
            || self.has(Feature::ExpressionAttributes)
            || self.has(Feature::Coroutines)
            || self.has(Feature::GenBlocks)
            || self.has(Feature::SuperLet)
            || self.has(Feature::InternalMacroAllowance)
            || crate::support::cpu_features::Gate::ALL
                .into_iter()
                .any(|gate| self.has(Feature::cpu_gate(gate)))
            || self.has(Feature::ReprSimd)
            || self.has(Feature::SimdFfi)
            || self.has(Feature::CfgTargetHasAtomic)
            || self.has(Feature::CfgTargetThreadLocal)
            || self.has(Feature::CfgSanitize)
            || self.has(Feature::CfgSanitizerCfi)
            || self.has(Feature::CfgFloatReliability)
            || self.has(Feature::AbiUnadjusted)
            || self.has(Feature::AbiCustom)
            || self.has(Feature::NegativeCoherence)
            || self.has(Feature::UnsizedFnParams)
            || self.has(Feature::LinkLlvmIntrinsics)
            || self.has(Feature::LinkCfg)
            || self.has(Feature::DocCfg)
            || self.has(Feature::DocNotableTrait)
            || self.has(Feature::DocMasked)
            || self.has(Feature::DiagnosticConst)
            || self.has(Feature::DiagnosticUnmatched)
            || self.has(Feature::DiagnosticMove)
            || self.has(Feature::BuiltinSyntax)
            || self.has(Feature::OffsetOfEnum)
            || self.has(Feature::OffsetOfSlice)
            || self.has(Feature::AsmGotoWithOutputs)
            || self.has(Feature::AsmUnwind)
            || self.has(Feature::AsmExperimentalReg)
            || self.has(Feature::DeprecatedSuggestion)
            || self.has(Feature::ImplRestriction)
            || self.has(Feature::MinSpecialization)
            || self.has(Feature::Specialization)
            || self.has(Feature::TraitAlias)
            || self.has(Feature::PatternTypeMacro)
            || self.has(Feature::PatternTypes)
            || self.has(Feature::ExternTypes)
            || self.has(Feature::FinalAssociatedFunctions)
            || self.has(Feature::MarkerTraitAttr)
            || self.has(Feature::TryBlocks)
            || self.has(Feature::ConstClosures)
            || self.has(Feature::MetavariableConcat)
            || self.has(Feature::MetavariableExpressions)
            || self.has(Feature::NewRange)
            || self.has(Feature::Reborrow)
            || self.has(Feature::InherentAssociatedTypes)
            || self.has(Feature::AutoTraits)
    }
    fn insert(&mut self, feature: Feature) {
        let index = feature as usize;
        self.0[index / 64] |= 1_u64 << (index % 64);
    }
    pub(super) fn macros(&self) -> MacroFeatures {
        MacroFeatures(
            u8::from(self.has(Feature::DeclarativeMacros))
                | (u8::from(self.has(Feature::RustcAttributes)) << 1)
                | (u8::from(self.has(Feature::UnboxedClosures)) << 2)
                | (u8::from(self.has(Feature::CfgUbChecks)) << 5)
                | (u8::from(self.has(Feature::F16)) << 6)
                | (u8::from(self.has(Feature::F128)) << 7),
        )
    }
}

/// Language requests survive ordinary loading without creating a source provider.
/// Internal attributes and trait-parenthesis requests retain distinct checked bits.
#[derive(Clone, Copy, Default)]
pub(in crate::resolve) struct MacroFeatures(u8);
impl MacroFeatures {
    pub(in crate::resolve) fn wide_float(self, half: bool) -> bool {
        self.0 & (1 << if half { 6 } else { 7 }) != 0
    }
    fn with_options(self, options: super::root_options::Options) -> Self {
        Self(self.0 | options.bits())
    }
    pub(in crate::resolve) fn coherence(self) -> bool {
        self.0 & (1 << 3) != 0
    }
    pub(in crate::resolve) fn preserve_ub(self) -> bool {
        self.0 & (1 << 4) != 0
    }
    pub(in crate::resolve) fn cfg_ub(self) -> bool {
        self.0 & (1 << 5) != 0
    }
    pub(in crate::resolve) fn internal(self) -> bool {
        self.0 & 2 != 0
    }
    pub(in crate::resolve) fn unboxed(self) -> bool {
        self.0 & 4 != 0
    }
    pub(in crate::resolve) fn require_scoped(self, file: FileId, offset: u32) -> Result<(), Error> {
        if self.0 & 1 == 0 {
            return Err(Error::at(file, offset, "scoped macros require decl_macro"));
        }
        Ok(())
    }
    pub(in crate::resolve) fn require_internal(
        self,
        file: FileId,
        offset: u32,
    ) -> Result<(), Error> {
        if self.0 & 2 == 0 {
            return Err(Error::at(
                file,
                offset,
                "macro transparency requires rustc_attrs",
            ));
        }
        Ok(())
    }
}

pub(in crate::resolve) struct Prepared {
    pub source: Option<Box<Source>>,
    pub library: Option<Box<Library>>,
    pub macros: MacroFeatures,
}

#[cfg(test)]
pub(in crate::resolve) fn prepare(unit: &Unit, context: &Context) -> Result<Prepared, Error> {
    prepare_with_admission(
        unit,
        context,
        None,
        crate::expand::config::SourceContractLimits::default(),
    )
}

/// Imported macro rows that carry `allow_internal_unstable` lists or the
/// `allow_internal_unsafe` flag, declarative, semiopaque or builtin, charge
/// their frames to the consumer's own allowance ledger, as local definitions
/// do. Ordinary crates, source clients and staged consumers each own one.
pub(super) fn imports_allowances(context: &Context) -> bool {
    use crate::support::crates::exported_macros::Macro;
    let listed = |row: &Macro| !row.internal_unstable().is_empty() || row.internal_unsafe();
    context.dependencies.as_deref().is_some_and(|dependencies| {
        dependencies.artifacts().iter().any(|artifact| {
            artifact.macros().is_some_and(|macros| {
                macros.rows().iter().any(listed)
                    || macros.scoped().iter().any(|row| listed(row.definition()))
                    || macros
                        .builtins()
                        .iter()
                        .any(|row| !row.internal_unstable().is_empty() || row.internal_unsafe())
            })
        })
    })
}

pub(in crate::resolve) fn prepare_with_admission(
    unit: &Unit,
    context: &Context,
    admission: Option<super::consumer_policy::Request<'_>>,
    limits: crate::expand::config::SourceContractLimits,
) -> Result<Prepared, Error> {
    let root = unit.configured.ast.root;
    let no_core = unit
        .word_attribute(Some(root), "no_core")
        .map_err(|e| Error::at(FileId(0), e.offset, e.message))?;
    let (features, library) = features(unit, FileId(0))?;
    let options = super::root_options::prepare(unit, features.has(Feature::RustcAttributes))?;
    super::root_options::validate_loader_words(
        unit,
        FileId(0),
        &features,
        matches!(&context.mode, Mode::Source { .. }) && admission.is_none(),
    )?;
    if let Some(request) = admission {
        let mut prepared = super::consumer_policy::prepare(
            unit, context, no_core, features, library, request, limits,
        )?;
        prepared.macros = prepared.macros.with_options(options);
        return Ok(prepared);
    }
    if let Mode::SourceClient { provider } = &context.mode {
        let mut prepared =
            super::client::prepare(unit, context, provider, no_core, features, library, limits)?;
        prepared.macros = prepared.macros.with_options(options);
        return Ok(prepared);
    }
    let macros = features.macros().with_options(options);
    let Mode::Source { provider } = &context.mode else {
        if no_core {
            return Err(Error::at(
                FileId(0),
                0,
                "no_core requires explicit source-core configuration",
            ));
        }
        return Ok(Prepared {
            source: if features.needs_local_owner() || imports_allowances(context) {
                let imported_only = !features.needs_local_owner();
                Some(Box::new(Source::LocalMacros(super::LocalMacros::new(
                    unit,
                    features,
                    limits,
                    imported_only,
                )?)))
            } else {
                None
            },
            library,
            macros,
        });
    };
    let current = context.current.as_ref().ok_or_else(|| {
        Error::at(
            FileId(0),
            0,
            "source-core configuration requires complete current crate identity",
        )
    })?;
    if current != provider || context.crate_name.as_deref() != Some(current.name()) {
        return Err(Error::at(
            FileId(0),
            0,
            "source-core provider differs from current crate identity",
        ));
    }
    if !no_core {
        return Err(Error::at(
            FileId(0),
            0,
            "source-core provider requires no_core",
        ));
    }
    if !features.has(Feature::NoCore) {
        return Err(Error::at(
            FileId(0),
            0,
            "no_core requires its explicit source feature",
        ));
    }
    Ok(Prepared {
        source: Some(Box::new(Source::Core(SourceCore {
            current: current.clone(),
            provider: provider.clone(),
            features,
            macros: super::panic_contracts::Contracts::admitted(limits, &unit.source),
            guests: None,
        }))),
        library,
        macros,
    })
}

/// A bring-up guest's root requests join the session's. The session keeps one
/// feature set, so a gate that any of its crates requests is open in all.
/// Answers whether the guest itself requests `staged_api`.
pub(in crate::resolve) fn admit_guest(
    package: &mut crate::resolve::package::Package,
    file: FileId,
) -> Result<bool, Error> {
    let unit = package.unit(file);
    let (features, library) = features(unit, file)?;
    super::root_options::validate_loader_words(unit, file, &features, true)?;
    let Some(Source::Core(source)) = package.source.as_deref_mut() else {
        return Err(Error::at(file, 0, "guest crates require a source core"));
    };
    for (session, guest) in source.features.0.iter_mut().zip(features.0) {
        *session |= guest;
    }
    package.macro_features.0 |= features.macros().0;
    let Some(requests) = library else {
        return Ok(false);
    };
    let staged = requests.is_staged();
    package
        .library
        .get_or_insert_default()
        .absorb(*requests)
        .map_err(|message| Error::at(file, 0, message))?;
    Ok(staged)
}

fn features(unit: &Unit, file: FileId) -> Result<(Features, Option<Box<Library>>), Error> {
    let mut result = Features::default();
    let mut library: Option<Box<Library>> = None;
    feature_names(unit, file, |name, offset| {
        match Request::named(name) {
            Some(Request::Capability(feature)) => result.insert(feature),
            Some(Request::Library(feature)) => {
                result.insert(feature);
                library
                    .get_or_insert_with(|| Box::new(Library::default()))
                    .request(name)
                    .map_err(|message| Error::at(file, offset, message))?;
            }
            Some(Request::NoCapability) => {}
            None => {
                library
                    .get_or_insert_with(|| Box::new(Library::default()))
                    .request(name)
                    .map_err(|message| Error::at(file, offset, message))?;
            }
        }
        Ok(())
    })?;
    Ok((result, library))
}

/// Read one root's actual request without the guest session's feature union.
/// The caller prepays the retained root attributes before visiting them.
pub(in crate::resolve) fn root_feature(
    unit: &Unit,
    file: FileId,
    feature: Feature,
) -> Result<bool, Error> {
    let mut found = false;
    feature_names(unit, file, |name, _| {
        if let Some(Request::Capability(requested) | Request::Library(requested)) =
            Request::named(name)
        {
            found |= requested as usize == feature as usize;
        }
        Ok(())
    })?;
    Ok(found)
}

fn feature_names(
    unit: &Unit,
    file: FileId,
    mut visit: impl FnMut(&str, u32) -> Result<(), Error>,
) -> Result<(), Error> {
    let Some(index) = unit.owner_indices[unit.configured.ast.root.get() as usize] else {
        return Ok(());
    };
    let owner = &unit.configured.owners[index.get() as usize - 1];
    for (attribute, forest) in unit.retained_attributes(owner.attributes.clone()) {
        if attribute.name(forest, unit.source.text()) != Some("feature") {
            continue;
        }
        let failure = || Error::at(file, attribute.span.start, "invalid source feature request");
        let Input::Delimited(group) = attribute.input else {
            return Err(failure());
        };
        let range = forest.children(group).ok_or_else(failure)?;
        let mut cursor = range.start;
        while cursor < range.end {
            let name = forest
                .name(unit.source.text(), cursor)
                .ok_or_else(failure)?;
            visit(name, attribute.span.start)?;
            cursor += 1;
            if cursor < range.end {
                if !forest.punctuation(cursor, crate::lex::token::Punctuation::Comma) {
                    return Err(failure());
                }
                cursor += 1;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "../../../tests/invariants/root_gates.rs"]
mod tests;

#[cfg(test)]
#[path = "../../../tests/invariants/unadjusted_abi.rs"]
mod abi_tests;

#[cfg(test)]
#[path = "../../../tests/invariants/advisory_requests.rs"]
mod advisory;
