//! Function-owned flat control-flow storage. Values snapshot reads before later effects.
pub use crate::resolve::body_origin::{BodyOrigin, BodySite, ImportedBodyId, ProofSite};
pub use crate::resolve::{model::DefId, unit::NodeKey};
pub use crate::sema::members::{Selection, VariantId};
pub use crate::sema::model::StaticPermissions;
use crate::{
    lex::token::Punctuation,
    sema::model::{Cast, InitializerKind, RegionEquality, Scalar},
    syntax::ast::Unary,
    types::TypeId,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct LocalId(pub u32);
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ValueId(pub u32);
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ScalarId(pub u32);
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct BlockId(pub u32);
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ProjectionId(pub u32);
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct GuardId(pub u32);
/// A guard protects tested places shallowly and its selected binding views deeply.
#[derive(Clone, Copy)]
pub struct Guard {
    pub tested_start: u32,
    pub tested_end: u32,
    pub views_start: u32,
    pub views_end: u32,
}
#[derive(Clone, Copy, Debug)]
pub struct ValueList {
    pub start: u32,
    pub end: u32,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Place {
    Local(LocalId),
    Static(DefId),
    Temporary(ValueId),
    Projection(ProjectionId),
}
#[derive(Clone, Copy, Debug)]
pub enum ProjectionKind {
    /// Preserve source binding authority after dereferencing a stored capture.
    /// This boundary has no physical field, address offset or owned move path.
    CaptureBoundary {
        mutable: bool,
    },
    /// Referent access preserves the pointer's region and access capability.
    Dereference {
        region: crate::types::RegionId,
        mutable: bool,
    },
    /// Raw access has no reference region, loan ancestry or owned move path.
    RawDereference {
        mutable: bool,
    },
    /// A box's content: an owned place behind the pointer its leading fields
    /// hold, which keeps the box's own move path, mutability and loans.
    BoxDereference,
    Field(crate::sema::members::Selection),
    /// Different union fields overlap before any descendant disjointness test.
    UnionField(crate::sema::members::Selection),
    Index {
        index: ValueId,
        length: u64,
    },
    IndexParameter {
        index: ValueId,
        length: crate::types::arguments::ConstId,
    },
    /// Bounds come from the slice place's retained pointer metadata.
    SliceIndex {
        index: ValueId,
    },
    /// Pattern selection with a statically checked bound; permits owned element moves.
    ConstantIndex(u64),
    /// One-based suffix selection, justified by the enclosing pattern's length test.
    FromEnd {
        offset: u64,
        minimum: u64,
    },
    /// Dynamic rest selection excludes a fixed prefix and suffix.
    Subslice {
        prefix: u64,
        suffix: u64,
    },
    /// A fixed-array pattern's half-open range, with independently tracked overlap.
    Subarray {
        start: u64,
        end: u64,
    },
    /// Physical capture/state coordinate of the actual generated future family.
    /// This grants no move through a reference; owned transfers use `FutureTake`.
    FutureField(u32),
}
impl ProjectionKind {
    /// Both forms evaluate pointer storage before selecting a referent place.
    #[must_use]
    pub const fn is_dereference(self) -> bool {
        matches!(self, Self::Dereference { .. } | Self::RawDereference { .. })
    }
    /// Native indexing tests its run-time index before projecting the place.
    #[must_use]
    pub const fn checks_bounds(self) -> bool {
        matches!(
            self,
            Self::Index { .. } | Self::IndexParameter { .. } | Self::SliceIndex { .. }
        )
    }
    /// Code generation reaches every one of these referents through a
    /// pointer it loads: a box's from the pointer its leading fields hold.
    #[must_use]
    pub const fn loads_pointer(self) -> bool {
        self.is_dereference() || matches!(self, Self::BoxDereference)
    }
}
#[derive(Clone, Copy)]
pub struct Projection {
    pub base: Place,
    pub kind: ProjectionKind,
    pub ty: TypeId,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LocalKind {
    Parameter(u32),
    /// Owned source ellipsis cursor, outside the public fixed parameter list.
    Variadic,
    Binding,
    Merge,
    /// Internal shared view; native storage holds an address, never an owned snapshot.
    Guard(GuardId),
}
#[derive(Clone, Copy)]
pub struct Local {
    /// Lexical endpoint; explicit `StorageEnd` can additionally close synthetic locals.
    pub scope: super::scopes::Id,
    /// Persistent predecessor in the live storage stack at this local's creation.
    pub storage_parent: Option<LocalId>,
    pub ty: TypeId,
    pub kind: LocalKind,
    pub definition: Option<DefId>,
    pub mutable: bool,
    pub source: BodySite,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RepeatMode {
    /// Evaluate an ordinary operand once, even when the array is empty.
    Once,
    /// Instantiate a selected constant path independently for each element.
    Constant,
}
/// Lexical operand form is retained data, never promotion or execution permission.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BinaryOperands {
    /// This operator does not consume operand syntax during promotion.
    NotRequired,
    Neither,
    Left,
    Right,
    Both,
}
impl BinaryOperands {
    #[must_use]
    pub const fn new(left: bool, right: bool) -> Self {
        match (left, right) {
            (false, false) => Self::Neither,
            (true, false) => Self::Left,
            (false, true) => Self::Right,
            (true, true) => Self::Both,
        }
    }
    #[must_use]
    pub const fn immediate(self, left: bool) -> bool {
        matches!(
            (self, left),
            (Self::Both, _) | (Self::Left, true) | (Self::Right, false)
        )
    }
}
#[derive(Clone, Copy, Debug)]
pub enum Rvalue {
    Assembly {
        instruction: u32,
        arguments: ValueList,
    },
    AssemblyOutput {
        effect: ValueId,
        operand: u32,
    },
    Unit,
    Aggregate {
        variant: Option<VariantId>,
        fields: ValueList,
    },
    /// Initialize only the selected field's bytes, leaving other storage untouched.
    Union {
        field: Selection,
        value: ValueId,
    },
    Repeat {
        value: ValueId,
        mode: RepeatMode,
    },
    Scalar(ScalarId),
    Text(crate::sema::text::Id),
    /// Inspect metadata without reading or moving the elements.
    Length(Place),
    /// Compare the exact bytes of a str place without moving it.
    TextEquals {
        place: Place,
        text: crate::sema::text::Id,
    },
    /// A by-value use; ownership and Copy selection are checked by later stages.
    Read(Place),
    /// Form a raw pointer; check access now, without creating a reference loan.
    Address(Place),
    /// Form a reference to a place without reading or moving its referent.
    Borrow {
        place: Place,
        kind: BorrowKind,
    },
    /// Copy a checked nominal view while borrowing its actual source place.
    Reborrow {
        place: Place,
        mutable: bool,
    },
    /// Non-moving constructor test; the owned input must be fully initialized.
    IsVariant {
        place: Place,
        variant: VariantId,
    },
    /// Prove an impossible match's input is initialized before ending its CFG.
    Validate(Place),
    Function(DefId),
    Constant(DefId),
    AssociatedConstant(crate::sema::values::Instance),
    SourceAssociated(crate::sema::values::execution::SourceComputation),
    /// A typed anonymous body, evaluated independently of runtime branch selection.
    InlineConstant(BodyOrigin),
    /// A generic inline body retains its complete enclosing specialization.
    InlineInstance(crate::sema::inline_constants::InlineInstance),
    /// A canonical scalar const argument; rigid parameters remain unevaluated.
    ConstArgument(crate::types::arguments::ConstId),
    Reify(ValueId),
    Constrain(ValueId),
    /// A selected structural unsizing retains every terminal proof input.
    Unsize {
        value: ValueId,
        conversion: crate::types::unsizing::Conversion<TypeId>,
    },
    Unary {
        operator: Unary,
        operand: ValueId,
        literal: bool,
    },
    Binary {
        operands: BinaryOperands,
        operator: Punctuation,
        left: ValueId,
        right: ValueId,
    },
    Cast {
        kind: Cast,
        operand: ValueId,
        /// Formation of a transparent direct variant constructor, not a block value.
        direct_variant: bool,
    },
    /// A checked call operator; operand zero owns or borrows the selected receiver.
    Invoke {
        kind: crate::support::call_traits::CallTrait,
        signature: TypeId,
        arguments: ValueList,
    },
    Call {
        signature: TypeId,
        callee: ValueId,
        arguments: ValueList,
    },
    /// Consume a converted future and produce the selected Ready output on resumption.
    Await {
        future: ValueId,
        poll: ValueId,
        signature: TypeId,
        ready: VariantId,
    },
    /// Evaluate an owned item and produce the checked resume value on continuation.
    Yield {
        value: ValueId,
    },
    /// Construct the dormant instance and snapshot its authored captures.
    Generator {
        owner: DefId,
        inputs: ValueList,
    },
    /// A canonical language operation, with independent unsafe and const permissions.
    Intrinsic {
        intrinsic: crate::support::intrinsics::Intrinsic,
        instance: crate::types::instance::Instance,
        arguments: ValueList,
    },
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BorrowKind {
    Immediate,
    TwoPhase,
    /// Capture-only exclusive formation; source binding replacement stays separate.
    UniqueImmutable,
}
#[derive(Clone, Copy)]
pub struct Value {
    pub ty: TypeId,
    pub kind: Rvalue,
}
/// A value used as a temporary place. Its scope belongs to this use's syntax,
/// which can differ from the expression that originally produced the value.
#[derive(Clone, Copy)]
pub struct Temporary {
    pub lifetime: super::scopes::Lifetime,
    pub value: ValueId,
    pub source: BodySite,
    pub block: BlockId,
    /// Materialization happens immediately before this global statement index.
    pub before: u32,
    /// Number of previously emitted storage exits; orders events at the same point.
    pub exits_before: u32,
}
/// A compiler flag never occupies projection zero, the entry receiver.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameFlagSlot(std::num::NonZeroU32);
impl FrameFlagSlot {
    pub(crate) fn new(id: ProjectionId) -> Result<Self, &'static str> {
        std::num::NonZeroU32::new(id.0)
            .map(Self)
            .ok_or("future flag cannot use the entry receiver")
    }

    pub(crate) const fn projection(self) -> ProjectionId {
        ProjectionId(self.0.get())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameVacancyKind {
    Vacant,
    /// The product's own bit is conditional. Its descendants have separate
    /// ownership facts and must not be overwritten with the same state.
    MaybeShallow,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// Closure creation requires initialized wildcard inputs without accessing them.
    CheckInitialized(Place),
    /// A wildcard mentions a place's type without reading, moving or borrowing it.
    Mention(Place),
    /// Start a new guard attempt; previous attempts cannot keep protections live.
    GuardStart(GuardId),
    /// Keep guard protections live on paths that finish evaluating the guard.
    GuardUse(GuardId),
    /// Select a protected binding address after the pattern decision succeeds.
    BindView {
        view: LocalId,
        place: Place,
    },
    /// Form a place once; indexing checks bounds even when its value is discarded.
    Project(ProjectionId),
    /// Re-form a static pattern path relative to an already evaluated scrutinee.
    Select {
        projection: ProjectionId,
        anchor: Place,
    },
    StorageLive(LocalId),
    StorageDead(LocalId),
    /// End a persistent live-stack suffix, inclusively from last back through first.
    StorageEnd {
        first: LocalId,
        last: LocalId,
    },
    Evaluate(ValueId),
    Store {
        place: Place,
        value: ValueId,
    },
    /// One generated-family ownership transfer after its checked poison transition.
    /// The projection carries the complete actual frame/field/type coordinate.
    FutureTake {
        projection: ProjectionId,
        target: LocalId,
    },
    /// Transfer the physical backing without reading a partially moved value.
    FutureSave {
        projection: ProjectionId,
        source: LocalId,
    },
    /// Release logical local ownership into its existing pinned backing.
    FutureAnchor {
        projection: ProjectionId,
        source: LocalId,
    },
    /// Save a checked initialization bit, not the field's possibly vacant bytes.
    FutureFlag {
        projection: ProjectionId,
        flag: ProjectionId,
    },
    /// Restore the original vacant subplace immediately after a frame transfer.
    FutureHole {
        projection: ProjectionId,
        target: LocalId,
        kind: FrameVacancyKind,
        flag: Option<FrameFlagSlot>,
    },
    /// Destroy one occupied frame field in place under the generated state proof.
    FutureDrop(ProjectionId),
    /// Destroy a field only when its saved initialization bit is set.
    FutureDropIf {
        projection: ProjectionId,
        flag: ProjectionId,
    },
}
impl Action {
    #[must_use]
    pub const fn end_storage(first: LocalId, last: LocalId) -> Self {
        if first.0 == last.0 {
            Self::StorageDead(first)
        } else {
            Self::StorageEnd { first, last }
        }
    }
}
#[derive(Clone, Copy)]
pub struct Statement {
    pub source: BodySite,
    pub action: Action,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Terminator {
    Jump(BlockId),
    /// The imaginary successor participates in ownership checking, never execution.
    FalseEdge {
        real: BlockId,
        imaginary: BlockId,
    },
    Branch {
        condition: ValueId,
        yes: BlockId,
        no: BlockId,
    },
    /// The final statement can transfer to the cleanup edge instead of returning.
    Unwind {
        normal: BlockId,
        cleanup: BlockId,
    },
    /// Finish a normal cleanup group at this point, then continue or unwind.
    UnwindCleanup {
        normal: BlockId,
        cleanup: BlockId,
        before: u32,
    },
    /// Leave the current body with the exception that entered its cleanup.
    Resume,
    Return(ValueId),
    Unreachable,
    /// A checked diverging failure using the current abort runtime contract.
    Panic,
}
#[derive(Clone, Copy)]
pub struct Block {
    pub start: u32,
    pub end: u32,
    pub terminator: Terminator,
    pub source: BodySite,
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Owner {
    /// The single authored deferred body; it is never its public constructor.
    AsyncBody {
        identity: crate::types::opaque::OpaqueId,
        future: TypeId,
        signature: TypeId,
    },
    /// Transient owned materialization, consumed directly by the poll transform.
    AsyncApplication {
        identity: crate::types::opaque::OpaqueId,
        future: TypeId,
        signature: TypeId,
    },
    GeneratorBody {
        definition: DefId,
        generator: TypeId,
        signature: TypeId,
    },
    FutureEntry {
        key: crate::types::future::EntryKey,
        /// Actual required entry signature; not the deferred body's Output signature.
        signature: TypeId,
        /// The generated body's separately opened proof universe.
        execution: TypeId,
    },
    ClosureAdapter {
        adapter: crate::types::closure::Adapter,
        signature: TypeId,
    },
    Closure {
        identity: crate::types::closure::ClosureId,
        signature: TypeId,
        /// Checked hidden receiver signature, separate from the public callable.
        execution: Option<TypeId>,
    },
    /// A declaration-time constant requiring lifetime/loan proof, never a native function.
    AnonymousConstant,
    AnonymousInstance(crate::sema::inline_constants::InlineInstance),
    InitializerInstance {
        instance: crate::sema::values::Instance,
        kind: InitializerKind,
    },
    Function {
        definition: DefId,
        /// Selected public callable signature, including its own binder.
        signature: TypeId,
        /// Body-local signature retained by actual specialization. Originals
        /// have no separate execution view; this is data, not proof permission.
        execution: Option<TypeId>,
    },
    Initializer {
        definition: DefId,
        kind: InitializerKind,
    },
}
impl Owner {
    pub(crate) const fn signatures(self) -> Option<(TypeId, TypeId)> {
        match self {
            Self::Function {
                signature,
                execution,
                ..
            }
            | Self::Closure {
                signature,
                execution,
                ..
            } => Some((
                signature,
                match execution {
                    Some(owned) => owned,
                    None => signature,
                },
            )),
            Self::FutureEntry {
                signature,
                execution,
                ..
            } => Some((signature, execution)),
            Self::ClosureAdapter { signature, .. }
            | Self::AsyncBody { signature, .. }
            | Self::GeneratorBody { signature, .. }
            | Self::AsyncApplication { signature, .. } => Some((signature, signature)),
            _ => None,
        }
    }
    pub(crate) const fn key(self, source: BodyOrigin) -> BodyKey {
        match self {
            Self::AsyncBody { identity, .. } => BodyKey::AsyncBody(identity),
            Self::AsyncApplication { future, .. } => BodyKey::AsyncApplication(future),
            Self::GeneratorBody { definition, .. } => BodyKey::GeneratorBody(definition),
            Self::FutureEntry { key, .. } => BodyKey::FutureEntry(key),
            Self::ClosureAdapter { adapter, .. } => BodyKey::ClosureAdapter(adapter),
            Self::Function { definition, .. } | Self::Initializer { definition, .. } => {
                BodyKey::Declaration(definition)
            }
            Self::AnonymousConstant => match source {
                BodyOrigin::Source(source) => BodyKey::Anonymous(source),
                BodyOrigin::Imported(body) => BodyKey::Imported(body.id()),
            },
            Self::AnonymousInstance(instance) => BodyKey::AnonymousInstance(instance),
            Self::InitializerInstance { instance, .. } => BodyKey::InitializerInstance(instance),
            Self::Closure { identity, .. } => BodyKey::Closure(identity),
        }
    }
}
/// Declaration identity is separate from shared diagnostic provenance.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BodyKey {
    AsyncBody(crate::types::opaque::OpaqueId),
    AsyncApplication(TypeId),
    GeneratorBody(DefId),
    FutureEntry(crate::types::future::EntryKey),
    ClosureAdapter(crate::types::closure::Adapter),
    Declaration(DefId),
    Closure(crate::types::closure::ClosureId),
    Anonymous(NodeKey),
    Imported(ImportedBodyId),
    AnonymousInstance(crate::sema::inline_constants::InlineInstance),
    InitializerInstance(crate::sema::values::Instance),
}
#[derive(Clone)]
pub struct Body {
    /// Cold owned assembly effects; absent bodies allocate no payload.
    pub assembly: Option<Box<super::assembly::Payload>>,
    /// Canonical types of static places actually referenced by this CFG.
    pub static_types: Option<std::sync::Arc<crate::support::hash::HashMap<DefId, TypeId>>>,
    /// Immutable declaration permissions, shared by checked bodies and instances.
    pub static_permissions: Option<std::sync::Arc<crate::sema::model::StaticPermissions>>,
    /// Constant eligibility applies independently of whether execution is demanded.
    pub const_context: bool,
    /// Concrete specialization identity; diagnostics keep the original source owner.
    pub instance: Option<crate::types::instance::Instance>,
    /// Destructible rvalues, including values never materialized as borrowed places.
    pub owned: Option<Box<super::drops::values::Facts>>,
    pub storage: Option<super::storage::Facts>,
    pub promotions: Option<super::promote::Facts>,
    /// Lifetime-equivalent callable identities selected only after a complete body proof.
    pub resolved_callables: Option<Box<ResolvedCallables>>,
    /// Selected checked environment entries; created before the ordinary body proof.
    pub closure_calls: Option<Box<super::invocation_entries::Entries>>,
    pub temporaries: Vec<Temporary>,
    pub guards: Vec<Guard>,
    /// Proof-only tested places, including places in inactive variants. Never evaluated.
    pub guard_places: Vec<Place>,
    pub projections: Vec<Projection>,
    pub owner: Owner,
    pub source: BodyOrigin,
    pub result: TypeId,
    pub locals: Vec<Local>,
    pub values: Vec<Value>,
    pub scalars: Vec<Scalar>,
    pub arguments: Vec<ValueId>,
    pub statements: Vec<Statement>,
    pub blocks: Vec<Block>,
}
pub use super::callable_inputs::CallableInputs;
pub type ResolvedCallables = CallableInputs;
pub(crate) use super::callable_inputs::CallerSite;
impl Body {
    pub(crate) const fn root_site(&self) -> BodySite {
        self.source.root_body_site()
    }
    /// Error reporting may use the owner's real root for malformed site data;
    /// this helper never admits a proof obligation or validates imported IR.
    pub(crate) fn diagnostic_site(&self, site: BodySite) -> ProofSite {
        self.source
            .proof_site(site)
            .unwrap_or_else(|_| self.source.root_site())
    }
    /// AST-only consumers must first establish the enclosing source owner.
    pub(crate) fn syntax_site(&self, site: BodySite) -> Result<NodeKey, &'static str> {
        let node = crate::syntax::ast::NodeId::checked(site.index())
            .ok_or("invalid source operation site")?;
        self.source
            .source_site(node)?
            .source()
            .ok_or("imported body has no syntax site")
    }
    /// The identity a consumed body leaves behind: owner, source, result type,
    /// instance and constant context, without any CFG payload.
    #[must_use]
    pub(crate) fn header(&self) -> Self {
        Self {
            assembly: None,
            static_types: None,
            static_permissions: None,
            const_context: self.const_context,
            instance: self.instance,
            owned: None,
            storage: None,
            promotions: None,
            resolved_callables: None,
            closure_calls: None,
            temporaries: Vec::new(),
            guards: Vec::new(),
            guard_places: Vec::new(),
            projections: Vec::new(),
            owner: self.owner,
            source: self.source,
            result: self.result,
            locals: Vec::new(),
            values: Vec::new(),
            scalars: Vec::new(),
            arguments: Vec::new(),
            statements: Vec::new(),
            blocks: Vec::new(),
        }
    }
    /// Owned payload only: shared static metadata and canonical arena values
    /// remain charged to their original owners, never to each cloned body.
    pub(crate) fn allocation_bytes(&self) -> usize {
        use crate::support::retained::{sum, vector};
        sum([
            self.assembly.as_ref().map_or(0, |data| {
                size_of::<super::assembly::Payload>().saturating_add(data.allocation_bytes())
            }),
            self.closure_calls
                .as_ref()
                .map_or(0, |calls| calls.retained_bytes()),
            vector(&self.temporaries),
            vector(&self.guards),
            vector(&self.guard_places),
            vector(&self.projections),
            vector(&self.locals),
            vector(&self.values),
            vector(&self.scalars),
            vector(&self.arguments),
            vector(&self.statements),
            vector(&self.blocks),
            self.storage.as_ref().map_or(0, |facts| {
                sum([vector(&facts.scopes), vector(&facts.exits)])
            }),
            self.owned.as_ref().map_or(0, |facts| {
                size_of::<super::drops::values::Facts>().saturating_add(facts.allocation_bytes())
            }),
            self.promotions
                .as_ref()
                .map_or(0, super::promote::Facts::allocation_bytes),
            self.resolved_callables.as_ref().map_or(0, |facts| {
                size_of::<ResolvedCallables>().saturating_add(facts.allocation_bytes())
            }),
        ])
    }
    pub(crate) fn retained_bytes(&self) -> usize {
        size_of::<Self>().saturating_add(self.allocation_bytes())
    }
    pub(crate) fn callable_allocation_bytes(&self) -> usize {
        self.resolved_callables.as_ref().map_or(0, |facts| {
            facts
                .targets
                .as_ref()
                .map_or(0, crate::support::retained::map)
                .saturating_add(std::mem::size_of_val(facts.sites.as_slice()))
        })
    }
    /// Read place types from retained CFG facts, including external static storage.
    #[must_use]
    pub fn place_type(&self, place: Place) -> Option<TypeId> {
        match place {
            Place::Local(id) => self.locals.get(id.0 as usize).map(|l| l.ty),
            Place::Temporary(id) => self.values.get(id.0 as usize).map(|v| v.ty),
            Place::Projection(id) => self.projections.get(id.0 as usize).map(|p| p.ty),
            Place::Static(id) => self.static_types.as_ref()?.get(&id).copied(),
        }
    }
    #[must_use]
    pub const fn key(&self) -> BodyKey {
        self.owner.key(self.source)
    }
    pub(crate) fn callable_targets(
        &self,
    ) -> crate::support::hash::HashMap<
        crate::types::instance::Instance,
        crate::types::instance::Instance,
    > {
        self.resolved_callables
            .as_ref()
            .map_or_else(crate::support::hash::HashMap::default, |resolved| {
                resolved.targets.clone().unwrap_or_default()
            })
    }
    #[must_use]
    pub fn callable_target(
        &self,
        original: crate::types::instance::Instance,
    ) -> crate::types::instance::Instance {
        self.resolved_callables
            .as_ref()
            .and_then(|resolved| resolved.targets.as_ref())
            .and_then(|targets| targets.get(&original))
            .copied()
            .unwrap_or(original)
    }
    #[must_use]
    pub fn statements(&self, block: &Block) -> &[Statement] {
        &self.statements[block.start as usize..block.end as usize]
    }
    #[must_use]
    pub fn arguments(&self, list: ValueList) -> &[ValueId] {
        &self.arguments[list.start as usize..list.end as usize]
    }
}
/// Allocation-free reverse traversal of a persistent live-storage suffix.
pub struct StorageRange<'a> {
    locals: &'a [Local],
    first: LocalId,
    next: Option<LocalId>,
}
impl<'a> StorageRange<'a> {
    pub(crate) const fn new(locals: &'a [Local], first: LocalId, last: LocalId) -> Self {
        Self {
            locals,
            first,
            next: Some(last),
        }
    }
}
impl Body {
    #[must_use]
    pub fn storage_range(&self, first: LocalId, last: LocalId) -> StorageRange<'_> {
        StorageRange {
            locals: &self.locals,
            first,
            next: Some(last),
        }
    }
}
impl Iterator for StorageRange<'_> {
    type Item = Result<LocalId, &'static str>;
    fn next(&mut self) -> Option<Self::Item> {
        let id = self.next.take()?;
        let Some(local) = self
            .locals
            .get(id.0 as usize)
            .filter(|_| id.0 >= self.first.0)
        else {
            return Some(Err("invalid storage range endpoint"));
        };
        if id != self.first {
            let Some(parent) = local
                .storage_parent
                .filter(|p| p.0 < id.0 && p.0 >= self.first.0)
            else {
                return Some(Err("storage range does not follow live ancestry"));
            };
            self.next = Some(parent);
        }
        Some(Ok(id))
    }
}
pub struct Program {
    pub drops: Option<super::drops::Pending>,
    pub bodies: Vec<Body>,
    pub region_equalities: Vec<RegionEquality>,
    pub coercions: Vec<crate::sema::model::Coercion>,
    pub outlives: Vec<crate::sema::model::Outlives>,
    pub body_regions: Vec<crate::sema::numbered_regions::AllocatedRegion>,
}

#[cfg(test)]
const _: [(); 16] = [(); size_of::<Action>()];
#[cfg(test)]
const _: [(); 24] = [(); size_of::<ProjectionKind>()];
#[cfg(test)]
const _: [(); 40] = [(); size_of::<Projection>()];
#[cfg(test)]
const _: [(); 20] = [(); size_of::<Statement>()];
