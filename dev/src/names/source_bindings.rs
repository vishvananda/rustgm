mod allocator;
pub(crate) use allocator::AllocatorSelection;
mod intrinsic;
pub(super) use intrinsic::{
    FloatBits, FloatMath, IntArithmetic, IntBits, SimdArithmetic, SimdIntrinsic, SimdReduction,
    SourceIntrinsic, TypeAssertion,
};
mod atomic;
pub(super) use atomic::SourceAtomic;

use crate::literal::{self, Literal, StringKind};
use crate::syntax::configuration::NameAttribute;
use crate::syntax::items::{GenericKind, ItemKind};

use super::metadata::{CrateIdentity, ItemRef, Reader, WireResult, Writer};
use super::{
    DefId, Error, ExpansionError, FileId, Graph, HashMap, Kind, Missing, ModuleId, Namespace,
    NodeId, ROOT, Result, ScopeFlags, ScopeId, Site, Syntax, load,
};

#[derive(Clone, Default)]
pub(crate) enum Sysroot {
    #[default]
    Bootstrap,
    Provider,
    Client(CrateIdentity),
}

#[derive(Clone, Copy)]
pub(super) enum RangeForm {
    Bounded,
    Inclusive,
    From,
    To,
    ToInclusive,
    Full,
}

impl RangeForm {
    pub(super) const ALL: [Self; 6] = [
        Self::Bounded,
        Self::Inclusive,
        Self::From,
        Self::To,
        Self::ToInclusive,
        Self::Full,
    ];

    pub(super) fn written(inclusive: bool, start: bool, end: bool) -> Option<Self> {
        Some(match (inclusive, start, end) {
            (false, true, true) => Self::Bounded,
            (true, true, true) => Self::Inclusive,
            (false, true, false) => Self::From,
            (false, false, true) => Self::To,
            (true, false, true) => Self::ToInclusive,
            (false, false, false) => Self::Full,
            (true, _, false) => return None,
        })
    }

    pub(super) fn mask(self) -> u8 {
        1 << self as u8
    }

    pub(super) fn role(self) -> Role {
        match self {
            Self::Bounded => Role::Range,
            Self::Inclusive => Role::RangeInclusive,
            Self::From => Role::RangeFrom,
            Self::To => Role::RangeTo,
            Self::ToInclusive => Role::RangeToInclusive,
            Self::Full => Role::RangeFull,
        }
    }
}

#[derive(Clone, Default)]
pub(crate) struct SourceInspection {
    pub(crate) types: bool,
    pub(crate) headers: bool,
    /// Publish checked bodies without emitting a program for the backend.
    pub(crate) metadata_only: bool,
}

#[derive(Clone, Default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each flag represents an independent body-export capability of the producer profile"
)]
pub(crate) struct SourceBodies {
    pub(crate) portable: bool,
    pub(crate) generated: bool,
    /// Permit exporting generated and resumable bodies (async functions,
    /// async blocks/closures, generators, coroutines) independently of layout.
    pub(crate) resumable: bool,
    pub(crate) provided_methods: bool,
    pub(crate) inline_calls: InlineCalls,
}

/// How a client uses a concrete function published with an ordinary inline hint.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum InlineCalls {
    #[default]
    Specialize,
    PreferNative,
}

#[derive(Clone, Default)]
pub(crate) struct SourceLayout {
    pub(crate) pointer_abi: bool,
    pub(crate) compact: bool,
}

/// The installed command follows rustc's lint defaults and diagnostic
/// locations. Course listings keep their own stable text contract.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum LintProfile {
    #[default]
    Course,
    Rustc,
}

#[derive(Clone, Default)]
pub(crate) struct SourceOptions {
    pub(crate) lint_profile: LintProfile,
    pub(crate) sysroot: Sysroot,
    pub(crate) identity: Option<Box<CrateIdentity>>,
    pub(crate) inspection: SourceInspection,
    pub(crate) cap_lints: bool,
    // A cap above `allow` (rustc's `--cap-lints warn`): no lint is reported
    // at a higher level. `cap_lints` holds the `allow` cap.
    pub(crate) lint_cap: Option<crate::syntax::configuration::Level>,
    pub(crate) lint_levels: Box<[(Box<str>, crate::syntax::configuration::Level)]>,
    pub(crate) overflow_checks: bool,
    pub(crate) arithmetic: Arithmetic,
    pub(crate) unwind: bool,
    pub(crate) bodies: SourceBodies,
    pub(crate) layout: SourceLayout,
    pub(crate) contract_limits: SourceContractLimits,
    pub(crate) channel: ReleaseChannel,
}

/// What the crate's own integer arithmetic does on overflow: rustc's
/// `-C overflow-checks`. Course modes check unless told otherwise.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Arithmetic {
    /// `+`, `-`, `*`, shifts and negation panic on overflow.
    #[default]
    Checked,
    /// They wrap, and a shift masks its amount, except in functions with
    /// `#[rustc_inherit_overflow_checks]`, which follow the crate they are
    /// instantiated into.
    Wrapping,
}

/// The release channel a crate is compiled on.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum ReleaseChannel {
    /// The sysroot's own crates, which may request features.
    #[default]
    Bootstrap,
    /// A Cargo crate: any `#![feature]` is an error.
    Stable,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct SourceContractLimits {
    pub(crate) work: Option<u32>,
    pub(crate) attempted: Option<u32>,
    pub(crate) retained: Option<u32>,
}

impl Graph {
    /// Account for source contracts in the active name table. A plain
    /// declaration requiring no source policy consumes none of these caps.
    /// Attempted storage includes inactive owners, retained storage only
    /// the rows still visible after configuration.
    pub(crate) fn check_contract_limits(&self, limits: SourceContractLimits) -> Result {
        if limits == SourceContractLimits::default() {
            return Ok(());
        }
        let mut work = 0_u64;
        let mut attempted = 0_u64;
        let mut retained = 0_u64;
        for (index, file) in self.modules.files.iter().enumerate() {
            for &(node, attr) in &file.configuration.name_attributes {
                if !matches!(
                    attr,
                    NameAttribute::AllowUnstable { .. }
                        | NameAttribute::SourceLanguage { .. }
                        | NameAttribute::SourceBuiltin(..)
                ) {
                    continue;
                }
                let error =
                    |message| Error::new(FileId::new(index), file.span(node).start, message);
                work += 1;
                if limits.work.is_some_and(|limit| work > u64::from(limit)) {
                    return Err(error("source contract work budget exhausted"));
                }
                let bytes = size_of::<(NodeId, NameAttribute)>() as u64;
                attempted += bytes;
                if limits
                    .attempted
                    .is_some_and(|limit| attempted > u64::from(limit))
                {
                    return Err(error("source contract attempted storage budget exhausted"));
                }
                if file.configuration.active_node(&file.arena, node).is_some() {
                    retained += bytes;
                    if limits
                        .retained
                        .is_some_and(|limit| retained > u64::from(limit))
                    {
                        return Err(error("source contract retained storage budget exhausted"));
                    }
                }
            }
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
enum RoleTarget {
    Trait,
    Struct,
    Enum,
    Variant,
    Union,
    Function,
    FreeFunction,
    Method,
    Alias,
    AssociatedType,
    AssociatedConst,
}

impl RoleTarget {
    fn kind(self) -> Kind {
        match self {
            Self::Trait => Kind::Trait,
            Self::Struct | Self::Union => Kind::Struct,
            Self::Enum => Kind::Enum,
            Self::Variant => Kind::Variant,
            Self::Function | Self::FreeFunction | Self::Method => Kind::Function,
            Self::Alias | Self::AssociatedType => Kind::Alias,
            Self::AssociatedConst => Kind::Const,
        }
    }

    fn accepts(self, graph: &Graph, def: DefId) -> bool {
        let definition = graph.def(def);
        if definition.kind != self.kind() {
            return false;
        }
        let associated = graph
            .scope(definition.scope)
            .flags
            .has(ScopeFlags::ASSOCIATED);
        match self {
            Self::Method | Self::AssociatedType | Self::AssociatedConst => associated,
            Self::FreeFunction => !associated,
            _ => true,
        }
    }

    fn associated(self) -> bool {
        matches!(
            self,
            Self::Method | Self::AssociatedType | Self::AssociatedConst
        )
    }
}

macro_rules! roles {
    ($($role:ident = $spelling:literal : $target:ident $(($count:literal))?),+ $(,)?) => {
        #[derive(Clone, Copy, PartialEq, Eq)]
        pub(super) enum Role { $($role),+ }

        impl Role {
            const ALL: &'static [Self] = &[$(Self::$role),+];

            fn named(name: &str) -> Option<Self> {
                match name { $($spelling => Some(Self::$role),)+ _ => None }
            }

            fn spelling(self) -> &'static str {
                match self { $(Self::$role => $spelling),+ }
            }

            fn target(self) -> RoleTarget {
                match self { $(Self::$role => RoleTarget::$target),+ }
            }

            fn arity(self) -> Option<usize> {
                match self { $(Self::$role => None $(.or(Some($count)))?,)+ }
            }
        }
    };
}

roles! {
    PointeeSized = "pointee_sized": Trait, MetaSized = "meta_sized": Trait,
    Sized = "sized": Trait, ConstParamTy = "const_param_ty": Trait,
    LegacyReceiver = "legacy_receiver": Trait, Clone = "clone": Trait, CloneFn = "clone_fn": Function,
    Copy = "copy": Trait, Destruct = "destruct": Trait, Drop = "drop": Trait,
    DropGlue = "drop_glue": Function, Freeze = "freeze": Trait,
    Sync = "sync": Trait, Send = "send": Trait, Unpin = "unpin": Trait,
    UnwindSafe = "unwind_safe_trait": Trait, RefUnwindSafe = "ref_unwind_safe_trait": Trait,
    Debug = "Debug": Trait(0),
    Tuple = "tuple_trait": Trait, Fn = "fn": Trait, FnMut = "fn_mut": Trait, FnOnce = "fn_once": Trait,
    FnOnceOutput = "fn_once_output": Alias, FnPtr = "fn_ptr_trait": Trait,
    Pointee = "pointee_trait": Trait, Metadata = "metadata_type": Alias,
    Unsize = "unsize": Trait, CoerceUnsized = "coerce_unsized": Trait,
    DispatchFromDyn = "dispatch_from_dyn": Trait, TrivialClone = "trivial_clone": Trait,
    PhantomData = "phantom_data": Struct, ManuallyDrop = "manually_drop": Struct,
    MaybeDangling = "maybe_dangling": Struct, CStr = "CStr": Struct,
    PanicLocation = "panic_location": Struct, Range = "Range": Struct,
    RangeInclusive = "RangeInclusive": Struct, RangeInclusiveNew = "range_inclusive_new": Function,
    SliceLen = "slice_len_fn": Function, OffsetOf = "offset_of": Function,
    Add = "add": Trait, Sub = "sub": Trait, Mul = "mul": Trait, Div = "div": Trait,
    Rem = "rem": Trait, Neg = "neg": Trait, Not = "not": Trait,
    BitXor = "bitxor": Trait, BitAnd = "bitand": Trait, BitOr = "bitor": Trait,
    Shl = "shl": Trait, Shr = "shr": Trait, Index = "index": Trait, IndexMut = "index_mut": Trait,
    PartialEq = "eq": Trait, PartialOrd = "partial_ord": Trait, Ord = "ord": Trait,
    FormatArgument = "format_argument": Struct, FormatArguments = "format_arguments": Struct,
    PanicFmt = "panic_fmt": Function,
    Option = "Option": Enum,
    StructuralPartialEq = "structural_peq": Trait,

    // Declarations in the pinned core language-item table.
    AlignOf = "mem_align_const": AssociatedConst(0),
    SizeOf = "mem_size_const": AssociatedConst(0),
    UseCloned = "use_cloned": Trait,
    DiscriminantKind = "discriminant_kind": Trait,
    Discriminant = "discriminant_type": AssociatedType,
    DynMetadata = "dyn_metadata": Struct,
    UnsafeUnpin = "unsafe_unpin": Trait(0),
    FnPtrAddr = "fn_ptr_addr": Method,
    AsyncDrop = "async_drop": Trait,
    AsyncDropInPlace = "async_drop_in_place": FreeFunction(1),
    TransmuteOpts = "transmute_opts": Struct(0),
    TransmuteTrait = "transmute_trait": Trait(2),
    AddAssign = "add_assign": Trait(1),
    SubAssign = "sub_assign": Trait(1),
    MulAssign = "mul_assign": Trait(1),
    DivAssign = "div_assign": Trait(1),
    RemAssign = "rem_assign": Trait(1),
    BitXorAssign = "bitxor_assign": Trait(1),
    BitAndAssign = "bitand_assign": Trait(1),
    BitOrAssign = "bitor_assign": Trait(1),
    ShlAssign = "shl_assign": Trait(1),
    ShrAssign = "shr_assign": Trait(1),
    UnsafeCell = "unsafe_cell": Struct,
    UnsafePinned = "unsafe_pinned": Struct,
    VaArgSafe = "va_arg_safe": Trait,
    VaList = "va_list": Struct,
    Deref = "deref": Trait(0),
    DerefMut = "deref_mut": Trait(0),
    DerefPure = "deref_pure": Trait(0),
    DerefTarget = "deref_target": AssociatedType,
    Receiver = "receiver": Trait,
    ReceiverTarget = "receiver_target": AssociatedType,
    AsyncFn = "async_fn": Trait(1),
    AsyncFnMut = "async_fn_mut": Trait(1),
    AsyncFnOnce = "async_fn_once": Trait(1),
    AsyncFnOnceOutput = "async_fn_once_output": AssociatedType(1),
    CallOnceFuture = "call_once_future": AssociatedType(1),
    CallRefFuture = "call_ref_future": AssociatedType(2),
    AsyncFnKindHelper = "async_fn_kind_helper": Trait(1),
    AsyncFnKindUpvars = "async_fn_kind_upvars": AssociatedType(5),
    Iterator = "iterator": Trait(0),
    FusedIterator = "fused_iterator": Trait(0),
    Future = "future_trait": Trait(0),
    FutureOutput = "future_output": AssociatedType(0),
    AsyncIterator = "async_iterator": Trait(0),
    CoroutineState = "coroutine_state": Enum,
    Coroutine = "coroutine": Trait(1),
    CoroutineReturn = "coroutine_return": AssociatedType(1),
    CoroutineYield = "coroutine_yield": AssociatedType(1),
    CoroutineResume = "coroutine_resume": Method,
    Pin = "pin": Struct,
    OrderingEnum = "Ordering": Enum(0),
    CVoid = "c_void": Enum,
    Type = "type_info": Struct,
    TypeId = "type_id": Struct,
    Panic = "panic": FreeFunction(0),
    PanicNounwind = "panic_nounwind": FreeFunction(0),
    PanicDisplay = "panic_display": FreeFunction,
    BeginPanic = "begin_panic": FreeFunction(1),
    ConstPanicFmt = "const_panic_fmt": FreeFunction,
    PanicBoundsCheck = "panic_bounds_check": FreeFunction(0),
    PanicMisalignedPointerDereference = "panic_misaligned_pointer_dereference": FreeFunction(0),
    PanicInfo = "panic_info": Struct,
    PanicImpl = "panic_impl": FreeFunction,
    EhPersonality = "eh_personality": FreeFunction,
    PanicAddOverflow = "panic_const_add_overflow": FreeFunction,
    PanicSubOverflow = "panic_const_sub_overflow": FreeFunction,
    PanicMulOverflow = "panic_const_mul_overflow": FreeFunction,
    PanicDivOverflow = "panic_const_div_overflow": FreeFunction,
    PanicRemOverflow = "panic_const_rem_overflow": FreeFunction,
    PanicNegOverflow = "panic_const_neg_overflow": FreeFunction,
    PanicShrOverflow = "panic_const_shr_overflow": FreeFunction,
    PanicShlOverflow = "panic_const_shl_overflow": FreeFunction,
    PanicDivZero = "panic_const_div_by_zero": FreeFunction,
    PanicRemZero = "panic_const_rem_by_zero": FreeFunction,
    PanicCoroutineResumed = "panic_const_coroutine_resumed": FreeFunction,
    PanicAsyncFnResumed = "panic_const_async_fn_resumed": FreeFunction,
    PanicAsyncGenFnResumed = "panic_const_async_gen_fn_resumed": FreeFunction,
    PanicGenFnNone = "panic_const_gen_fn_none": FreeFunction,
    PanicCoroutineResumedPanic = "panic_const_coroutine_resumed_panic": FreeFunction,
    PanicAsyncFnResumedPanic = "panic_const_async_fn_resumed_panic": FreeFunction,
    PanicAsyncGenFnResumedPanic = "panic_const_async_gen_fn_resumed_panic": FreeFunction,
    PanicGenFnNonePanic = "panic_const_gen_fn_none_panic": FreeFunction,
    PanicCoroutineResumedDrop = "panic_const_coroutine_resumed_drop": FreeFunction,
    PanicAsyncFnResumedDrop = "panic_const_async_fn_resumed_drop": FreeFunction,
    PanicAsyncGenFnResumedDrop = "panic_const_async_gen_fn_resumed_drop": FreeFunction,
    PanicGenFnNoneDrop = "panic_const_gen_fn_none_drop": FreeFunction,
    PanicCannotUnwind = "panic_cannot_unwind": FreeFunction(0),
    PanicInCleanup = "panic_in_cleanup": FreeFunction(0),
    PanicNullPointerDereference = "panic_null_pointer_dereference": FreeFunction,
    PanicInvalidEnumConstruction = "panic_invalid_enum_construction": FreeFunction,
    AllocLayout = "alloc_layout": Struct,
    CompilerMove = "compiler_move": FreeFunction(2),
    CompilerCopy = "compiler_copy": FreeFunction(2),
    BikeshedGuaranteedNoDrop = "bikeshed_guaranteed_no_drop": Trait(0),
    MaybeUninit = "maybe_uninit": Union,
    Try = "Try": Trait,
    TryTraitFromResidual = "from_residual": Method,
    TryTraitFromOutput = "from_output": Method,
    TryTraitBranch = "branch": Method,
    TryTraitFromYeet = "from_yeet": FreeFunction,
    ResidualIntoTryType = "into_try_type": FreeFunction,
    CoercePointeeValidated = "coerce_pointee_validated": Trait(0),
    Poll = "Poll": Enum,
    PollReady = "Ready": Variant,
    PollPending = "Pending": Variant,
    AsyncGenReady = "AsyncGenReady": Method(1),
    AsyncGenPending = "AsyncGenPending": AssociatedConst(1),
    AsyncGenFinished = "AsyncGenFinished": AssociatedConst(1),
    ResumeTy = "ResumeTy": Struct,
    GetContext = "get_context": FreeFunction,
    Context = "Context": Struct,
    FuturePoll = "poll": Method,
    AsyncIteratorPollNext = "async_iterator_poll_next": Method(0),
    IntoAsyncIterIntoIter = "into_async_iter_into_iter": Method(0),
    OptionSome = "Some": Variant,
    OptionNone = "None": Variant,
    ResultOk = "Ok": Variant,
    ResultErr = "Err": Variant,
    ControlFlowContinue = "Continue": Variant,
    ControlFlowBreak = "Break": Variant,
    IntoFutureIntoFuture = "into_future": Method,
    IntoIterIntoIter = "into_iter": Method,
    IteratorNext = "next": Method,
    PinNewUnchecked = "new_unchecked": Method,
    RangeFrom = "RangeFrom": Struct,
    RangeFull = "RangeFull": Struct,
    RangeToInclusive = "RangeToInclusive": Struct,
    RangeTo = "RangeTo": Struct,
    RangeMax = "RangeMax": AssociatedConst(0),
    RangeMin = "RangeMin": AssociatedConst(0),
    RangeSub = "RangeSub": Method(0),
    RangeFromCopy = "RangeFromCopy": Struct,
    RangeCopy = "RangeCopy": Struct,
    RangeInclusiveCopy = "RangeInclusiveCopy": Struct,
    RangeToInclusiveCopy = "RangeToInclusiveCopy": Struct,
    ContractBuildCheckEnsures = "contract_build_check_ensures": FreeFunction,
    ContractCheckRequires = "contract_check_requires": FreeFunction,
    ContractCheckEnsures = "contract_check_ensures": FreeFunction,
    Reborrow = "reborrow": Trait(0),
    CoerceShared = "coerce_shared": Trait(1),
    FieldRepresentingType = "field_representing_type": Struct(3),
    Field = "field": Trait(0),
    FieldBase = "field_base": AssociatedType(0),
    FieldType = "field_type": AssociatedType(0),
    FieldOffset = "field_offset": AssociatedConst(0),
    From = "From": Trait(1),
    MemCpy = "memcpy_fn": FreeFunction,
    MemMove = "memmove_fn": FreeFunction,
    MemSet = "memset_fn": FreeFunction,
    MemCmp = "memcmp_fn": FreeFunction,
    Bcmp = "bcmp_fn": FreeFunction,
    StrLen = "strlen_fn": FreeFunction,
    StringType = "String": Struct(0),
    OwnedBox = "owned_box": Struct(2),
    GlobalAllocatorType = "global_alloc_ty": Struct(0),
    Start = "start": FreeFunction(1), Termination = "termination": Trait(0),
}

impl Role {
    pub(super) fn client_role(self, crate_name: &str) -> bool {
        matches!(
            self,
            Self::OwnedBox | Self::GlobalAllocatorType | Self::StringType
        ) || self.std_role() && crate_name == "std"
    }

    pub(super) fn std_role(self) -> bool {
        matches!(
            self,
            Self::BeginPanic | Self::Start | Self::Termination | Self::EhPersonality
        )
    }

    pub(super) fn requires_associated_owner(self) -> bool {
        self.target().associated()
    }

    pub(super) fn question_mark_item(self) -> bool {
        matches!(
            self,
            Self::TryTraitBranch
                | Self::TryTraitFromResidual
                | Self::TryTraitFromOutput
                | Self::ResidualIntoTryType
                | Self::ControlFlowContinue
                | Self::ControlFlowBreak
        )
    }

    fn kind(self) -> Kind {
        self.target().kind()
    }

    fn namespace(self) -> Namespace {
        match self.kind() {
            Kind::Function | Kind::Const => Namespace::Value,
            _ => Namespace::Type,
        }
    }

    fn weak_symbol(self) -> Option<&'static str> {
        match self {
            Self::PanicImpl => Some("rust_begin_unwind"),
            Self::EhPersonality => Some("rust_eh_personality"),
            _ => None,
        }
    }

    fn diagnostic(self) -> bool {
        self == Self::Debug || self.unwind_safety()
    }

    fn unwind_safety(self) -> bool {
        matches!(self, Self::UnwindSafe | Self::RefUnwindSafe)
    }

    fn parameters(self) -> Option<&'static [GenericKind]> {
        use GenericKind::{Lifetime, Type};

        match self {
            Self::PointeeSized
            | Self::MetaSized
            | Self::Sized
            | Self::LegacyReceiver
            | Self::Clone
            | Self::Copy
            | Self::Destruct
            | Self::Drop
            | Self::Freeze
            | Self::Sync
            | Self::Send
            | Self::Unpin
            | Self::UnwindSafe
            | Self::RefUnwindSafe
            | Self::CStr
            | Self::Neg
            | Self::Not
            | Self::Tuple
            | Self::StructuralPartialEq
            | Self::Pointee
            | Self::FnPtr
            | Self::RangeFull
            | Self::PanicFmt => Some(&[]),
            Self::Fn
            | Self::FnMut
            | Self::FnOnce
            | Self::Unsize
            | Self::CoerceUnsized
            | Self::DispatchFromDyn
            | Self::Range
            | Self::RangeInclusive
            | Self::RangeFrom
            | Self::RangeTo
            | Self::RangeToInclusive
            | Self::PhantomData
            | Self::ManuallyDrop
            | Self::MaybeDangling
            | Self::Add
            | Self::Sub
            | Self::Mul
            | Self::Div
            | Self::Rem
            | Self::BitXor
            | Self::BitAnd
            | Self::BitOr
            | Self::Shl
            | Self::Shr
            | Self::OffsetOf
            | Self::Option
            | Self::BeginPanic
            | Self::Start => Some(&[Type]),
            Self::PanicLocation | Self::FormatArgument | Self::FormatArguments => Some(&[Lifetime]),
            _ => None,
        }
    }

    fn owner_error(self) -> &'static str {
        if self == Self::Debug {
            "Debug diagnostic identity requires its actual module trait"
        } else if self == Self::Send {
            "Send requires its actual unsafe module auto trait"
        } else if self.unwind_safety() {
            "unwind safety diagnostic identity requires its actual safe module auto trait"
        } else if matches!(
            self,
            Self::Add
                | Self::Sub
                | Self::Mul
                | Self::Div
                | Self::Rem
                | Self::Neg
                | Self::Not
                | Self::BitXor
                | Self::BitAnd
                | Self::BitOr
                | Self::Shl
                | Self::Shr
                | Self::Clone
                | Self::TrivialClone
                | Self::Copy
        ) {
            "source language operator or cloning marker requires an actual trait"
        } else {
            "invalid owner of source language item"
        }
    }
}

pub(super) struct Roles {
    definitions: [Option<DefId>; Role::ALL.len()],
    weak_symbols: Option<Box<HashMap<DefId, &'static str>>>,
}

enum SourceMark {
    Language {
        offset: crate::source::Offset,
        role: Option<Role>,
    },
    Diagnostic(Role),
}

impl SourceMark {
    fn role(&self) -> Option<Role> {
        match *self {
            Self::Language { role, .. } => role,
            Self::Diagnostic(role) => Some(role),
        }
    }
}

impl Default for Roles {
    fn default() -> Self {
        Self {
            definitions: [None; Role::ALL.len()],
            weak_symbols: None,
        }
    }
}

impl Roles {
    pub(super) fn iter(&self) -> impl Iterator<Item = (Role, DefId)> + '_ {
        Role::ALL
            .iter()
            .copied()
            .filter_map(|role| self.definitions[role as usize].map(|def| (role, def)))
    }

    fn insert(&mut self, role: Role, def: DefId) -> WireResult<()> {
        let slot = &mut self.definitions[role as usize];
        if slot.is_some() {
            return Err(if role.diagnostic() {
                "duplicate source diagnostic item"
            } else {
                "duplicate source language item"
            });
        }
        *slot = Some(def);
        Ok(())
    }

    pub(super) fn write(
        &self,
        ordinal: impl Fn(DefId) -> Option<u32>,
        out: &mut Writer,
    ) -> WireResult<()> {
        let entries = || {
            self.iter()
                .filter_map(|(role, def)| Some((role, ordinal(def)?)))
        };
        out.count(entries().count())?;
        for (role, ordinal) in entries() {
            out.byte(if role.diagnostic() { 254 } else { 253 });
            out.string(role.spelling())?;
            ItemRef { krate: 0, ordinal }.write(out);
        }
        Ok(())
    }

    pub(super) fn read(input: &mut Reader<'_>, definitions: usize) -> WireResult<Vec<(Role, u32)>> {
        let mut roles = Self::default();
        let mut bindings = Vec::new();
        for _ in 0..input.count(13)? {
            let tag = input.byte()?;
            let name = input.string()?;
            let role = Role::named(name)
                .filter(|role| tag == if role.diagnostic() { 254 } else { 253 })
                .ok_or("invalid source role metadata")?;
            let item = ItemRef::read(input)?;
            if item.krate != 0 {
                return Err(if role.diagnostic() {
                    "source diagnostic identity belongs to a foreign provider"
                } else {
                    "source language identity belongs to a foreign provider"
                });
            }
            if item.ordinal == 0 || item.ordinal as usize >= definitions {
                return Err("invalid source role declaration index");
            }
            roles.insert(role, DefId::new(item.ordinal as usize))?;
            bindings.push((role, item.ordinal));
        }
        Ok(bindings)
    }

    pub(super) fn import(&mut self, graph: &Graph, role: Role, def: DefId) -> WireResult<()> {
        if graph.def(def).namespace != role.namespace() || !role.target().accepts(graph, def) {
            return Err(role.owner_error());
        }
        self.insert(role, def)
    }

    pub(super) fn validate_member_owners(
        &self,
        graph: &Graph,
    ) -> std::result::Result<(), (DefId, &'static str)> {
        for (member, owner) in [
            (Role::Metadata, Role::Pointee),
            (Role::FnOnceOutput, Role::FnOnce),
            (Role::CloneFn, Role::Clone),
            (Role::Discriminant, Role::DiscriminantKind),
            (Role::DerefTarget, Role::Deref),
            (Role::IteratorNext, Role::Iterator),
            (Role::FutureOutput, Role::Future),
            (Role::FuturePoll, Role::Future),
            (Role::AsyncIteratorPollNext, Role::AsyncIterator),
            (Role::CoroutineYield, Role::Coroutine),
            (Role::CoroutineReturn, Role::Coroutine),
            (Role::CoroutineResume, Role::Coroutine),
            (Role::TryTraitBranch, Role::Try),
            (Role::TryTraitFromOutput, Role::Try),
            (Role::AsyncFnOnceOutput, Role::AsyncFnOnce),
            (Role::CallOnceFuture, Role::AsyncFnOnce),
            (Role::CallRefFuture, Role::AsyncFnMut),
            (Role::AsyncFnKindUpvars, Role::AsyncFnKindHelper),
            (Role::ReceiverTarget, Role::Receiver),
            (Role::FieldBase, Role::Field),
            (Role::FieldType, Role::Field),
            (Role::FieldOffset, Role::Field),
        ] {
            let Some(def) = self.definitions[member as usize] else {
                continue;
            };
            let scope = self.definitions[owner as usize].and_then(|owner| graph.def(owner).members);
            if scope != Some(graph.def(def).scope) {
                let message = if member == Role::Metadata {
                    "source Pointee role has the wrong declaration kind or owner"
                } else {
                    "source language member has no validated actual trait owner"
                };
                return Err((def, message));
            }
        }
        Ok(())
    }
}

impl Graph {
    pub(super) fn unwind_runtime_roots(&self) -> impl Iterator<Item = DefId> + '_ {
        const ROLES: [Role; 13] = [
            Role::PanicBoundsCheck,
            Role::PanicAddOverflow,
            Role::PanicSubOverflow,
            Role::PanicMulOverflow,
            Role::PanicDivOverflow,
            Role::PanicRemOverflow,
            Role::PanicNegOverflow,
            Role::PanicShlOverflow,
            Role::PanicShrOverflow,
            Role::PanicDivZero,
            Role::PanicRemZero,
            Role::PanicCannotUnwind,
            Role::PanicInCleanup,
        ];
        ROLES.into_iter().filter_map(|role| {
            self.source_options
                .unwind
                .then(|| self.role(role))
                .flatten()
        })
    }

    pub(super) fn implicit_source_provider(&self) -> Option<&CrateIdentity> {
        let Sysroot::Client(identity) = &self.source_options.sysroot else {
            return None;
        };
        let file = self.modules.file(self.modules.get(ROOT).file);
        let root = file.expansion.as_ref()?.root;
        (!file
            .configuration
            .name_attributes
            .iter()
            .any(|&(owner, attribute)| owner == root && matches!(attribute, NameAttribute::NoCore)))
        .then_some(identity)
    }

    pub(super) fn implicit_standard_library(&self) -> bool {
        let file = self.modules.file(self.modules.get(ROOT).file);
        let Some(root) = file.expansion.as_ref().map(|expansion| expansion.root) else {
            return false;
        };
        !file
            .configuration
            .name_attributes
            .iter()
            .any(|&(owner, attribute)| {
                owner == root && matches!(attribute, NameAttribute::NoStd | NameAttribute::NoCore)
            })
    }

    pub(super) fn role(&self, role: Role) -> Option<DefId> {
        self.source_roles.as_ref()?.definitions[role as usize]
    }

    pub(super) fn source_language_traits(&self) -> impl Iterator<Item = DefId> + '_ {
        self.source_roles
            .iter()
            .flat_map(|roles| roles.iter())
            .filter(|&(role, def)| !role.diagnostic() && self.def(def).kind == Kind::Trait)
            .map(|(_, def)| def)
    }

    fn root_attributes(&self) -> impl Iterator<Item = NameAttribute> + '_ {
        self.module_file_attributes(ROOT)
    }

    pub(super) fn module_file_attributes(
        &self,
        module: ModuleId,
    ) -> impl Iterator<Item = NameAttribute> + '_ {
        let file = self.modules.file(self.modules.get(module).file);
        let root = file.expansion.as_ref().map(|expansion| expansion.root);
        file.configuration
            .name_attributes
            .iter()
            .filter_map(move |&(owner, attr)| {
                (Some(owner) == root && file.configuration.is_active(owner)).then_some(attr)
            })
    }

    /// The provider and each guest have independent crate roots and features.
    pub(super) fn check_runtime_attributes(&self) -> Result {
        let mut markers = [false; 2];
        for (index, file) in self.modules.files.iter().enumerate() {
            for &(owner, attr) in &file.configuration.name_attributes {
                if !file.configuration.is_active(owner) {
                    continue;
                }
                let id = FileId::new(index);
                match attr {
                    NameAttribute::PanicRuntime {
                        offset,
                        required,
                        word,
                    } => {
                        let name = if required {
                            "needs_panic_runtime"
                        } else {
                            "panic_runtime"
                        };
                        let reason = if !word {
                            format!("malformed `{name}` attribute input")
                        } else if index != 0
                            || file
                                .expansion
                                .as_ref()
                                .is_none_or(|contents| contents.root != owner)
                        {
                            format!("the `#![{name}]` attribute can only be used at the crate root")
                        } else if !self.has_source_sysroot() {
                            format!("{name} requires the actual source-core profile")
                        } else if !self.requests_feature(name) {
                            format!("`#![{name}]` requires `#![feature({name})]`")
                        } else if std::mem::replace(&mut markers[usize::from(required)], true) {
                            format!("multiple `{name}` attributes")
                        } else {
                            continue;
                        };
                        return Err(Error::new(id, offset, reason));
                    }
                    NameAttribute::AllocatorFunction { offset, valid } => {
                        let target = file
                            .unwrap(owner)
                            .and_then(|node| self.item_kind_at(Site { file: id, node }));
                        if !valid
                            || !matches!(target, Some(ItemKind::Function { .. }))
                            || !self.requests_feature("rustc_attrs")
                        {
                            return Err(Error::new(
                                id,
                                offset,
                                "allocator attribute requires a function, its declared form and rustc_attrs",
                            ));
                        }
                    }
                    _ => {}
                }
            }
        }
        Ok(())
    }

    pub(crate) fn declares_panic_runtime(&self) -> bool {
        self.root_attributes().any(|attr| {
            matches!(
                attr,
                NameAttribute::PanicRuntime {
                    required: false,
                    ..
                }
            )
        })
    }

    pub(super) fn source_trait_has_builtin_impls(&self, definition: DefId) -> bool {
        use Role::{
            BikeshedGuaranteedNoDrop, Clone, CoercePointeeValidated, ConstParamTy, Copy, Destruct,
            DiscriminantKind, Field, FnPtr, LegacyReceiver, MetaSized, Pointee, PointeeSized,
            Sized, StructuralPartialEq, TransmuteTrait, Tuple, Unsize, VaArgSafe,
        };
        const BUILTIN: &[Role] = &[
            PointeeSized,
            MetaSized,
            Sized,
            ConstParamTy,
            LegacyReceiver,
            Copy,
            Clone,
            Destruct,
            Tuple,
            FnPtr,
            Pointee,
            Unsize,
            DiscriminantKind,
            StructuralPartialEq,
            Field,
            TransmuteTrait,
            VaArgSafe,
            BikeshedGuaranteedNoDrop,
            CoercePointeeValidated,
        ];
        self.source_roles.is_some()
            && BUILTIN
                .iter()
                .any(|&role| self.role(role) == Some(definition))
    }

    pub(super) fn source_call_trait(&self, definition: DefId) -> bool {
        self.source_call_kind(definition).is_some()
    }

    pub(super) fn callable_output_member(&self) -> Option<DefId> {
        self.role(Role::FnOnceOutput)
            .or_else(|| self.call_traits.as_ref().map(|traits| traits.output))
    }

    pub(super) fn source_call_kind(&self, definition: DefId) -> Option<super::external::CallTrait> {
        use super::external::CallTrait;
        CallTrait::ALL
            .into_iter()
            .find(|kind| self.role(kind.source_method().0) == Some(definition))
    }

    pub(super) fn source_async_call_kind(
        &self,
        definition: DefId,
    ) -> Option<super::external::CallTrait> {
        use super::external::CallTrait;
        CallTrait::ALL
            .into_iter()
            .find(|&kind| self.role(kind.async_method().0) == Some(definition))
    }

    pub(super) fn weak_source_symbol(&self, def: DefId) -> Option<&'static str> {
        self.source_roles
            .as_ref()?
            .weak_symbols
            .as_ref()?
            .get(&def)
            .copied()
    }

    pub(super) fn has_weak_source_symbols(&self) -> bool {
        self.source_roles
            .as_ref()
            .is_some_and(|roles| roles.weak_symbols.is_some())
    }

    pub(super) fn has_source_sysroot(&self) -> bool {
        !matches!(self.source_options.sysroot, Sysroot::Bootstrap)
    }

    pub(super) fn compact_layout(&self) -> bool {
        self.source_options.layout.compact
    }

    pub(super) fn bootstrap_library(&self) -> bool {
        !self.has_source_sysroot()
    }

    pub(super) fn source_provider(&self) -> bool {
        matches!(self.source_options.sysroot, Sysroot::Provider)
    }

    pub(super) fn source_client(&self) -> bool {
        matches!(self.source_options.sysroot, Sysroot::Client(_))
    }

    pub(super) fn bind_source_roles(
        &mut self,
        regions: &HashMap<(ModuleId, NodeId), ScopeId>,
    ) -> Result {
        let provider = self.source_provider();
        let lang_items = self.requests_feature("lang_items");
        if !(provider || self.source_client() && lang_items) {
            return Ok(());
        }
        let root = &self.modules.files[0];
        let root_node = root
            .expansion
            .as_ref()
            .ok_or(Missing("expanded source root"))?
            .root;
        if provider
            && !root
                .configuration
                .name_attributes
                .iter()
                .any(|&(owner, attr)| owner == root_node && matches!(attr, NameAttribute::NoCore))
        {
            return Err(Error::new(
                FileId::new(0),
                0,
                "source-core provider requires no_core",
            ));
        }

        let marks = self.collect_source_marks(provider);
        let rustc_attrs = self.requests_feature("rustc_attrs");
        let sites: crate::fasthash::HashSet<_> = marks.iter().map(|(site, _)| *site).collect();
        let declarations: HashMap<_, _> = self
            .definitions
            .iter()
            .enumerate()
            .filter_map(|(index, definition)| {
                let site = definition.site.filter(|site| sites.contains(site))?;
                Some((
                    (site, definition.kind, definition.namespace),
                    DefId::new(index),
                ))
            })
            .collect();
        let mut parent_generics: HashMap<_, _> = marks
            .iter()
            .filter_map(|(site, mark)| {
                let role = mark.role()?;
                if !role.target().associated() || role.arity().is_none() {
                    return None;
                }
                let &def = declarations.get(&(*site, role.kind(), role.namespace()))?;
                Some((self.def(def).scope, 0))
            })
            .collect();
        if !parent_generics.is_empty() {
            for (&(module, node), scope) in regions {
                if let Some(count) = parent_generics.get_mut(scope) {
                    let site = Site {
                        file: self.modules.get(module).file,
                        node,
                    };
                    if matches!(
                        self.item_kind_at(site),
                        Some(ItemKind::Impl { .. } | ItemKind::Trait { .. })
                    ) {
                        *count = self.source_role_generics(site).count();
                    }
                }
            }
        }
        let mut roles = self
            .source_roles
            .take()
            .map(|roles| *roles)
            .unwrap_or_default();
        for (site, mark) in marks {
            let id = site.file;
            let (role, diagnostic) = match mark {
                SourceMark::Language { offset, role } => {
                    if !lang_items {
                        return Err(Error::new(
                            id,
                            offset,
                            "source language items require the lang_items feature",
                        ));
                    }
                    let role = role.ok_or_else(|| {
                        Error::new(id, offset, "unsupported source language item")
                    })?;
                    (role, false)
                }
                SourceMark::Diagnostic(role) => (role, true),
            };
            let namespace = role.namespace();
            let def = declarations.get(&(site, role.kind(), namespace)).copied();
            if diagnostic
                && (!rustc_attrs
                    || !matches!(
                        self.item_kind_at(site),
                        Some(ItemKind::Trait { unsafe_, auto, .. })
                            if *unsafe_ == (role == Role::Send)
                                && *auto == (role != Role::Debug)
                    )
                    || def.is_some_and(|def| {
                        self.scope(self.def(def).scope)
                            .flags
                            .has(ScopeFlags::ASSOCIATED)
                    }))
            {
                return Err(self.error(site, role.owner_error()));
            }
            let def = def.ok_or_else(|| self.error(site, role.owner_error()))?;
            let union = matches!(self.item_kind_at(site), Some(ItemKind::Union(..)));
            if !role.target().accepts(self, def)
                || (matches!(role.kind(), Kind::Struct)
                    && union != matches!(role.target(), RoleTarget::Union))
            {
                return Err(self.error(site, role.owner_error()));
            }
            if role == Role::PhantomData
                && !matches!(
                    self.item_kind_at(site),
                    Some(ItemKind::Struct(crate::syntax::items::Shape::Unit, _))
                )
            {
                return Err(self.error(site, "phantom_data language item requires a unit struct"));
            }
            if role == Role::BeginPanic
                && !matches!(self.item_kind_at(site),
                Some(ItemKind::Function { qualifiers, body: Some(_), .. }) if qualifiers.constant)
            {
                return Err(self.error(
                    site,
                    "begin_panic language item requires a const function body",
                ));
            }
            if let Some(expected) = role.parameters()
                && !self
                    .source_role_generics(site)
                    .map(|kind| std::mem::discriminant(&kind))
                    .eq(expected.iter().map(std::mem::discriminant))
            {
                return Err(self.error(
                    site,
                    "source language item has incorrect generic parameters",
                ));
            }
            if role.arity().is_some_and(|count| {
                let inherited = parent_generics
                    .get(&self.def(def).scope)
                    .copied()
                    .unwrap_or(0);
                let inherited = if role.target().associated() {
                    inherited
                } else {
                    0
                };
                // A standalone declaration can describe Box<T> before
                // the allocator parameter of the real alloc graph exists.
                let arity = inherited + self.source_role_generics(site).count();
                count != arity
                    && !(role == Role::OwnedBox
                        && (self.source_options.inspection.headers
                            || self.source_options.inspection.types)
                        && arity == 1)
            }) {
                return Err(self.error(
                    site,
                    "source language item has incorrect generic parameters",
                ));
            }
            if let Some(symbol) = role.weak_symbol() {
                roles
                    .weak_symbols
                    .get_or_insert_with(Box::default)
                    .insert(def, symbol);
                if self
                    .scope(self.def(def).scope)
                    .flags
                    .has(ScopeFlags::EXTERN)
                {
                    continue;
                }
            }
            roles
                .insert(role, def)
                .map_err(|message| self.error(site, message))?;
        }
        if let Err((def, message)) = roles.validate_member_owners(self) {
            let site = self.def(def).site.ok_or(Missing("source member site"))?;
            return Err(self.error(site, message));
        }
        self.source_roles = Some(Box::new(roles));
        self.install_source_hooks();
        Ok(())
    }

    pub(super) fn validate_no_core(&self) -> Result {
        let file = &self.modules.files[0];
        let Some(root) = file.expansion.as_ref().map(|expansion| expansion.root) else {
            return Ok(());
        };
        if !self.requests_feature("no_core")
            && file
                .configuration
                .name_attributes
                .iter()
                .any(|&(owner, attr)| owner == root && matches!(attr, NameAttribute::NoCore))
        {
            return Err(Error::new(
                FileId::new(0),
                0,
                "no_core requires its explicit source feature",
            ));
        }
        Ok(())
    }

    fn collect_source_marks(&self, provider: bool) -> Vec<(Site, SourceMark)> {
        let mut marks = Vec::new();
        let staged = self.requests_feature("staged_api");
        for (index, file) in self.modules.files.iter().enumerate() {
            for &(owner, attr) in &file.configuration.name_attributes {
                if matches!(
                    attr,
                    NameAttribute::SourceLanguage { .. } | NameAttribute::DiagnosticValue { .. }
                ) && file.configuration.is_active(owner)
                    && let Some(node) = file.unwrap(owner)
                {
                    let mark = match attr {
                        NameAttribute::SourceLanguage { offset, start, end } => {
                            let site = Site {
                                file: FileId::new(index),
                                node,
                            };
                            let expression = self
                                .expansion
                                .as_ref()
                                .and_then(|expanded| expanded.language_values.get(&(site, start)));
                            let role = expression
                                .and_then(|&root| expanded_role(file, root))
                                .or_else(|| {
                                    (end == start + 1).then(|| role_word(file, start)).flatten()
                                });
                            let role = role.filter(|role| !role.diagnostic());
                            let crate_name = self.source_crate_name.as_deref().unwrap_or_default();
                            if role.is_some_and(Role::std_role) && (provider || crate_name != "std")
                                || role == Some(Role::EhPersonality) && !self.source_options.unwind
                                || !provider
                                    && !role.is_some_and(|role| {
                                        // A client cannot replace a role that core already
                                        // supplied, even if it cannot export the role itself.
                                        self.role(role).is_some()
                                            || staged && role.client_role(crate_name)
                                    })
                            {
                                continue;
                            }
                            SourceMark::Language { offset, role }
                        }
                        NameAttribute::DiagnosticValue { start, end }
                            if provider && end == start + 1 =>
                        {
                            // Core declares Send as a diagnostic item. Older
                            // source providers use the same role via lang = "send".
                            let Some(name) = string_bytes(file, start) else {
                                continue;
                            };
                            let role = match name.as_ref() {
                                b"Send" => Some(Role::Send),
                                _ => std::str::from_utf8(&name)
                                    .ok()
                                    .and_then(Role::named)
                                    .filter(|role| role.diagnostic()),
                            };
                            let Some(role) = role else {
                                continue;
                            };
                            SourceMark::Diagnostic(role)
                        }
                        _ => continue,
                    };
                    marks.push((
                        Site {
                            file: FileId::new(index),
                            node,
                        },
                        mark,
                    ));
                }
            }
        }
        marks
    }

    fn source_role_generics(&self, site: Site) -> impl Iterator<Item = GenericKind> + '_ {
        let file = self.modules.file(site.file);
        let written = match self.syntax(site) {
            Syntax::Item(item, _) => file.arena.items.records[item.0 as usize].generics,
            _ => crate::syntax::Children::default(),
        };
        file.arena.children(written).filter_map(|node| {
            if !file.configuration.is_active(node) {
                return None;
            }
            let Syntax::Generic(generic) = file.arena.node(file.unwrap(node)?).kind else {
                return None;
            };
            Some(file.arena.items.generics[generic as usize].kind)
        })
    }

    pub(super) fn install_source_hooks(&mut self) {
        use super::external::AutoMarker;
        self.language_drop = self.role(Role::Drop);
        for (role, marker) in [
            (Role::Send, AutoMarker::Send),
            (Role::Sync, AutoMarker::Sync),
            (Role::Unpin, AutoMarker::Unpin),
            (Role::UnwindSafe, AutoMarker::UnwindSafe),
            (Role::RefUnwindSafe, AutoMarker::RefUnwindSafe),
        ] {
            if let Some(def) = self.role(role) {
                self.auto_markers.get_or_insert_with(Box::default)[marker as usize] = Some(def);
            }
        }
    }

    pub(super) fn requests_feature(&self, name: &str) -> bool {
        let source = &self.modules.files[0].source;
        self.requested_feature_spans()
            .binary_search_by(|&span| source.spelling(span).cmp(name))
            .is_ok()
    }

    pub(super) fn requested_features(&self) -> impl Iterator<Item = &str> {
        let source = &self.modules.files[0].source;
        self.requested_feature_spans()
            .iter()
            .map(|&span| source.spelling(span))
    }

    pub(super) fn requested_feature_spans(&self) -> &[crate::source::Span] {
        let root = &self.modules.files[0];
        self.requested_feature_spans.get_or_init(|| {
            let mut spans: Vec<_> = root
                .configuration
                .name_attributes
                .iter()
                .filter_map(|&(owner, attr)| {
                    if let NameAttribute::FeatureNames(group) = attr
                        && root.configuration.is_active(owner)
                        && root.expansion.as_ref().map_or_else(
                            || {
                                root.unwrap(owner).is_some_and(|node| {
                                    matches!(root.arena.node(node).kind, Syntax::Crate(..))
                                })
                            },
                            |expansion| owner == expansion.root,
                        )
                    {
                        Some(root.arena.forest.group_contents(group))
                    } else {
                        None
                    }
                })
                .flatten()
                .filter_map(|(_, token)| {
                    token
                        .lexed()
                        .filter(|lexed| lexed.token.kind == crate::lexer::Kind::Identifier)
                        .map(|_| token.span)
                })
                .collect();
            spans.sort_unstable_by_key(|&span| root.source.spelling(span));
            spans.dedup_by_key(|span| root.source.spelling(*span));
            spans.into_boxed_slice()
        })
    }

    pub(super) fn item_kind_at(&self, site: Site) -> Option<&ItemKind> {
        let Syntax::Item(item, _) = self.syntax(site) else {
            return None;
        };
        Some(&self.modules.file(site.file).arena.items.records[item.0 as usize].kind)
    }
}

pub(super) fn string_value(
    file: &load::File,
    token: crate::token_tree::TreeId,
) -> Option<Box<str>> {
    let bytes = string_bytes(file, token)?;
    String::from_utf8(bytes.into_owned())
        .ok()
        .map(String::into_boxed_str)
}

fn role_word(file: &load::File, token: crate::token_tree::TreeId) -> Option<Role> {
    let bytes = string_bytes(file, token)?;
    Role::named(std::str::from_utf8(&bytes).ok()?)
}

pub(super) fn expanded_role(file: &load::File, node: NodeId) -> Option<Role> {
    let Syntax::Literal(literal) = file.arena.node(node).kind else {
        return None;
    };
    file.arena.literals.with(&file.source, literal, |value| {
        let Literal::String(StringKind::Utf8, bytes) = value else {
            return None;
        };
        Role::named(std::str::from_utf8(bytes).ok()?)
    })
}

fn string_bytes(
    file: &load::File,
    token: crate::token_tree::TreeId,
) -> Option<std::borrow::Cow<'_, [u8]>> {
    let tree = file.arena.forest.nodes.get(token as usize)?;
    let lexed = tree.lexed()?;
    let Literal::String(StringKind::Utf8, bytes) = literal::decode(&file.source, lexed).ok()??
    else {
        return None;
    };
    Some(bytes)
}
