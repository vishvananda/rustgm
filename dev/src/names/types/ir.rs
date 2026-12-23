use crate::on_demand::OnDemand;
use crate::source::{Missing, output_index};
pub(super) use build::resumable::{FramePlanner, GeneratorBody};
mod build;
pub(super) use build::{CaptureWork, CleanupDemand, PreparedInstances};
mod captured;
pub(super) use captured::CapturedCfg;
mod template;
pub(super) use template::{BodyDependencies, ImportedBody, MetadataCall, MetadataChecks};
mod destruction;
pub(super) use destruction::RecipeId;

mod facts;
mod flow;
pub(crate) use flow::Ownership;
mod loan_inputs;
mod loans;
pub(crate) use loans::LoanInspection;
pub(super) mod lowir;
mod output;

use std::fmt;
use std::num::NonZeroU32;
use std::ops::Range;

use super::{
    AggregateOp, Cast, DefId, InitializerKind, NodeId, RegionFact, Scalar, Site, TypeId, Types,
};
use crate::assembly::{FloatAssembly, MaskedMove, MemoryAssembly, ScalarAssembly, StreamingMove};
use crate::syntax::{BinaryOp, UnaryOp};

// A missing fact after type checking is an internal failure. Only the
// boundary that requested a body converts it to an expansion error.
type BuildResult<T> = std::result::Result<T, Missing>;

/// Body tables store compact offsets. Reject an unrepresentable body before
/// publishing an index that aliases an earlier row.
fn table_index(index: usize) -> std::result::Result<u32, &'static str> {
    u32::try_from(index).map_err(|_| "body IR table exceeds the 32-bit index range")
}

// Imported and captured bodies relocate whole tables. Check the combined
// length once so every source index and exclusive end fits after relocation.
fn append_base<T>(target: &[T], source: &[T]) -> BuildResult<u32> {
    let start = output_index(target.len())?;
    start
        .checked_add(output_index(source.len())?)
        .ok_or(Missing("representable combined body table"))?;
    Ok(start)
}

macro_rules! ids {
    ($($name:ident: $prefix:literal),+ $(,)?) => {$(
        #[derive(Clone, Copy, Debug, Hash, PartialEq, Eq, PartialOrd, Ord)]
        struct $name(NonZeroU32);

        impl $name {
            fn new(index: usize) -> Self {
                Self(NonZeroU32::new(u32::try_from(index).unwrap() + 1).unwrap())
            }

            fn ordinal(self) -> u32 {
                self.0.get() - 1
            }

            fn index(self) -> usize {
                self.ordinal() as usize
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(out, concat!($prefix, "{}"), self.index())
            }
        }
    )+};
}

ids!(LocalId: "l", ValueId: "v", BlockId: "b", ProjectionId: "p", PathId: "p");

#[derive(Clone, Copy)]
struct AwaitPoint {
    pending: BlockId,
    child: LocalId,
    poll: ValueId,
}

pub(crate) struct BodyCrate {
    pub(super) warnings: Vec<super::attributes::Warning>,
    types: Types,
    aggregates: super::aggregates::Aggregates,
    regions: Vec<RegionFact>,
    scalars: Vec<Scalar>,
    imported_scalars: Vec<[u8; 16]>,
    pattern_ranges: Vec<super::patterns::ranks::Ranks>,
    text: super::patterns::Text,
    data: Option<Box<super::constants::Data>>,
    recipes: destruction::Recipes,
    recipe_numbers: Vec<u32>,
    model: Model,
    naked_assembly: Option<Box<crate::fasthash::HashMap<DefId, Site>>>,
    global_assembly: Box<[DefId]>,
    inline_assembly: Vec<std::sync::Arc<crate::assembly::template::Template>>,
    intrinsics: Vec<super::instances::Intrinsic>,
    target_features:
        Option<Box<crate::fasthash::HashMap<DefId, super::x86_features::TargetFeatures>>>,
    overflow_checks: bool,
    arithmetic: crate::names::Arithmetic,
    wrapping_bodies: Option<Box<crate::fasthash::HashSet<DefId>>>,
    validity_panic: Option<(DefId, TypeId)>,
    poll_ready: Option<u32>,
    caller_tracking: Option<Box<crate::fasthash::HashSet<DefId>>>,
    caller_layout: Option<Box<super::caller::LocationLayout>>,
    instance_symbols: crate::fasthash::HashMap<TypeId, DefId>,
    scoped_instance_symbols: Option<Box<crate::fasthash::HashMap<(DefId, TypeId), DefId>>>,
    resume_scopes: Option<Box<crate::fasthash::HashMap<DefId, DefId>>>,
    instance_names: crate::fasthash::HashMap<DefId, (DefId, usize)>,
    storage_aliases: Option<Box<crate::fasthash::HashMap<DefId, DefId>>>,
    drop_methods: crate::fasthash::HashMap<(DefId, TypeId), DefId>,
    symbolic_inputs: crate::fasthash::HashMap<DefId, super::store::List>,
    object_methods: crate::fasthash::HashMap<super::store::List, u32>,
    object_instances: Option<Box<super::instances::object::Objects>>,
    callable_adapter_base: usize,
    closure_count: u32,
    async_call_methods: [Option<DefId>; 3],
    imported_closures: Box<[DefId]>,
    unpin_negative: Option<Box<crate::fasthash::HashSet<DefId>>>,
    unpin_negative_blanket: bool,
}

impl BodyCrate {
    /// Whether integer overflow in `symbol`'s body panics: this crate's
    /// arithmetic is checked, and the body is not one imported from a crate
    /// whose arithmetic wraps (`TypedCrate::set_body_wraps`).
    fn checks_overflow(&self, symbol: DefId) -> bool {
        self.arithmetic == crate::names::Arithmetic::Checked
            && !self.wrapping_bodies.as_ref().is_some_and(|bodies| {
                let definition = self
                    .instance_names
                    .get(&symbol)
                    .map_or(symbol, |&(def, _)| def);
                bodies.contains(&definition)
            })
    }

    fn tracks_caller(&self, symbol: DefId) -> bool {
        self.caller_layout.is_some()
            && self.caller_tracking.as_ref().is_some_and(|tracked| {
                let definition = self
                    .instance_names
                    .get(&symbol)
                    .map_or(symbol, |&(def, _)| def);
                tracked.contains(&definition)
            })
    }

    fn call_adapter_in(&self, owner: DefId, site: Site) -> Option<DefId> {
        let calls = &self.object_instances.as_ref()?.calls;
        calls
            .get(&(owner, site))
            .or_else(|| {
                let scope = self.resume_scopes.as_ref()?.get(&owner)?;
                calls.get(&(*scope, site))
            })
            .copied()
    }

    fn callable(&self, ty: TypeId) -> Option<DefId> {
        match self.types.get(ty) {
            super::store::Shape::Item(def, ..) => {
                Some(self.instance_symbols.get(&ty).copied().unwrap_or(def))
            }
            super::store::Shape::Closure(id, ..) => Some(
                self.instance_symbols
                    .get(&ty)
                    .copied()
                    .unwrap_or_else(|| id.symbol()),
            ),
            _ => None,
        }
    }

    fn callable_in(&self, owner: DefId, ty: TypeId) -> Option<DefId> {
        self.scoped_instance_symbols
            .as_ref()
            .and_then(|symbols| {
                symbols
                    .get(&(owner, ty))
                    .or_else(|| {
                        let scope = self.resume_scopes.as_ref()?.get(&owner)?;
                        symbols.get(&(*scope, ty))
                    })
                    .copied()
            })
            .or_else(|| self.callable(ty))
    }

    pub(crate) fn warnings(&self) -> &[super::Warning] {
        &self.warnings
    }
}

#[derive(Default)]
struct Model {
    generator_frames:
        Option<Box<crate::fasthash::HashMap<DefId, build::resumable::GeneratorFrame>>>,
    plan_destruction: bool,
    native_calls: bool,
    destruction: destruction::Selected,
    bodies: Vec<Body>,
    reference_operation: Option<Site>,
    statement_start: usize,
    locals: Vec<Local>,
    projections: Vec<Projection>,
    aggregates: Vec<AggregateValue>,
    fields: Vec<(u32, ValueId)>,
    values: Vec<Value>,
    arguments: Vec<ValueId>,
    large_calls: Vec<(u32, u32)>,
    offset_steps: OnDemand<Vec<super::layout::OffsetStep>>,
    imported_call_targets: Option<Box<crate::fasthash::HashMap<usize, DefId>>>,
    caller_sites: Vec<(u32, super::caller::PortableSite)>,
    caller_definitions: Option<Box<crate::fasthash::HashMap<DefId, super::caller::PortableSite>>>,
    statements: Vec<Statement>,
    blocks: Vec<Block>,
    guard_bodies: Vec<GuardBody>,
    guards: Vec<Guard>,
    guard_tests: Vec<Place>,
    guard_views: Vec<GuardView>,
    guard_aliases: crate::fasthash::HashMap<u32, Vec<Place>>,
    guard_alias_count: usize,
    guard_bindings: Vec<Place>,
    selections: Vec<ProjectionId>,
    promoted_temporaries: crate::fasthash::HashMap<usize, PromotedTemporary>,
    two_phase: crate::fasthash::HashMap<usize, ValueId>,
    // Proof scratch for the most recently built body.
    guard_decisions: Vec<GuardDecision>,
    temporary_ends: crate::fasthash::HashMap<ValueId, TemporaryEnd>,
    scoped_copies: crate::fasthash::HashSet<TypeId>,
}

impl Model {
    fn current_body(&self) -> super::Result<&Body> {
        self.bodies
            .last()
            .ok_or_else(|| super::Missing("current body").into())
    }

    fn storage_needs_drop(&self, types: &Types, ty: TypeId) -> bool {
        types.storage_needs_drop(ty) && !self.scoped_copies.contains(&ty)
    }

    fn offset_steps(&self) -> &[super::layout::OffsetStep] {
        self.offset_steps.as_slice()
    }

    fn extend_offset_steps(&mut self, steps: &[super::layout::OffsetStep]) -> BuildResult<u32> {
        let start = append_base(self.offset_steps(), steps)?;
        if !steps.is_empty() {
            self.offset_steps.ensure().extend_from_slice(steps);
        }
        Ok(start)
    }
}

struct TemporaryEnd {
    block: BlockId,
    statement: u32,
}

#[derive(Clone, Copy)]
enum PromotedTemporary {
    Local(Site),
    Imported(crate::names::metadata::InlineId),
}

#[derive(Clone)]
struct Body {
    hints: super::store::CodegenHints,
    def: DefId,
    source: Site,
    result: TypeId,
    kind: BodyKind,
    flags: u8,
    deferred_locals: bool,
    portable_reborrows: bool,
    guard_index: Option<NonZeroU32>,
    locals: ArenaRange,
    projections: ArenaRange,
    values: ArenaRange,
    blocks: ArenaRange,
}

impl Body {
    // Constant validation proved that the active payload needs no drop.
    // This does not grant the temporary a promoted lifetime.
    fn drop_free_scrutinee(&self, typed: &super::TypedCrate, source: NodeId) -> bool {
        matches!(self.kind, BodyKind::Initializer(_))
            && typed
                .contracts
                .drop_free_scrutinees
                .contains(&self.source.child(source))
    }

    fn owns_const_temporary(&self, place: Place, kind: BorrowKind) -> bool {
        matches!(self.kind, BodyKind::Initializer(_))
            && matches!(place, Place::Temporary(_))
            && matches!(kind, BorrowKind::Shared)
    }

    const IMAGINARY: u8 = 1;
    const MOVES: u8 = 2;
    const BORROWS: u8 = 4;
    const POINTER_SNAPSHOTS: u8 = 8;
    const TEXT_LITERALS: u8 = 16;
    const DESTRUCTION: u8 = 32;
    const REPLACEMENT_DROP: u8 = 64;
    const CAPTURE_RECEIVER: u8 = 128;

    fn has(&self, flag: u8) -> bool {
        self.flags & flag != 0
    }

    fn record(&mut self, flag: u8, present: bool) {
        if present {
            self.flags |= flag;
        }
    }
}

#[derive(Clone)]
struct ArenaRange {
    first: u32,
    end: u32,
}

// Body-relative values of one guarded match arm's decision and captures.
// The decision ends before its captures start. The guard expression itself
// is outside these ranges, even if it matches the same scrutinee again.
struct GuardDecision {
    match_id: u32,
    tests: Range<u32>,
    captures_end: u32,
}

#[derive(Clone)]
struct Guard {
    tests: Range<u32>,
    views: Range<u32>,
    bindings: Range<u32>,
}

#[derive(Clone)]
struct GuardBody {
    guards: ArenaRange,
    selections: ArenaRange,
    tests: ArenaRange,
}

#[derive(Clone)]
struct GuardView {
    guard: u32,
    local: LocalId,
    origin: Option<Place>,
    multiple: bool,
    by_ref: bool,
}

impl ArenaRange {
    fn start(first: usize) -> BuildResult<Self> {
        Ok(Self {
            first: output_index(first)?,
            end: 0,
        })
    }

    fn finish(&mut self, end: usize) -> BuildResult<()> {
        self.end = output_index(end)?;
        Ok(())
    }

    fn first(&self) -> usize {
        self.first as usize
    }

    fn indices(&self) -> Range<usize> {
        self.first()..self.end as usize
    }
}

#[derive(Clone, Copy)]
enum BodyKind {
    Function(TypeId),
    Initializer(InitializerKind),
}

#[derive(Clone, Copy)]
enum LocalRole {
    Parameter(u32),
    Binding { initialized: bool },
    Merge,
    PatternChoice,
    GuardView(u32),
    Temporary(Option<ValueId>),
}

#[derive(Clone)]
struct Local {
    ty: TypeId,
    def: Option<DefId>,
    source: NodeId,
    storage_parent: Option<LocalId>,
    role: LocalRole,
    mutable: bool,
    assigned: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Place {
    Local(LocalId),
    Static(DefId),
    Projection(ProjectionId),
    Temporary(ValueId),
}

#[derive(Clone)]
struct Projection {
    base: Place,
    ty: TypeId,
    kind: ProjectionKind,
}

#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
enum DereferenceUse {
    Place = 0,
    CastAddress = 1,
    SelectedVariant = 2,
    Wildcard = 3,
}

impl DereferenceUse {
    fn reborrow(cast_address: bool) -> Self {
        if cast_address {
            Self::CastAddress
        } else {
            Self::Place
        }
    }
}

#[derive(Clone, Copy)]
enum ProjectionKind {
    Dereference {
        region: super::Region,
        mutable: bool,
        usage: DereferenceUse,
        raw: bool,
    },
    OwnedDeref {
        owner: TypeId,
    },
    Field {
        owner: TypeId,
        selection: AggregateOp,
    },
    Elements {
        array: TypeId,
        first: [u32; 2],
    },
    Subarray {
        array: TypeId,
        first: [u32; 2],
    },
    Slice(SliceProjection),
    Index {
        array: TypeId,
        index: ValueId,
    },
}

const BOX_PAYLOAD: u32 = u32::MAX;

#[derive(Clone, Copy, Debug)]
enum SliceProjection {
    Index(u32),
    FromEnd(u32, u32),
    Subslice(u32, u32),
    Range(ValueId, ValueId),
}

#[cfg(test)]
const _: () = assert!(std::mem::size_of::<SliceProjection>() == 12);

#[derive(Clone)]
struct AggregateValue {
    variant: Option<u32>,
    fields: Range<u32>,
}

struct Value {
    ty: TypeId,
    kind: Rvalue,
}

#[derive(Clone, Copy)]
enum BorrowKind {
    Shared,
    SharedCapturedPlace,
    Mutable,
    SharedReceiver,
    SharedComparison,
    MutableReceiver,
    UniqueCapture,
    MutableCapture,
    RawShared,
    RawMutable,
    MutableCapturedPlace,
}

impl BorrowKind {
    fn new(mutable: bool) -> Self {
        if mutable { Self::Mutable } else { Self::Shared }
    }

    fn receiver(mutable: bool) -> Self {
        if mutable {
            Self::MutableReceiver
        } else {
            Self::SharedReceiver
        }
    }

    fn mutable(self) -> bool {
        matches!(
            self,
            Self::Mutable
                | Self::MutableCapturedPlace
                | Self::MutableReceiver
                | Self::UniqueCapture
                | Self::MutableCapture
                | Self::RawMutable
        )
    }
}

#[derive(Clone, Copy)]
enum Rvalue {
    Unit,
    Aggregate(u32),
    Variant(u32),
    VariantTest(Place, u32),
    RangeTest(Place, u32),
    SliceTest(Place, u32, bool),
    Length(Place),
    TextTest(Place, u32),
    TextLiteral(u32),
    Immediate(u32),
    Repeat(ValueId),
    Scalar(u32),
    ImportedScalar(u32),
    ConstParameter(DefId),
    AggregateArgument(u32),
    Read(Place, ReadKind),
    Borrow(Place, BorrowKind),
    Function(DefId),
    Constant(DefId),
    InlineConstant(Site),
    ImportedInline(crate::names::metadata::InlineId),
    AssociatedConstant(DefId, Site),
    ImportedAssociatedConstant(u32),
    Reify(ValueId),
    Constrain(ValueId),
    Unary(UnaryOp, ValueId, bool),
    Binary(BinaryOp, ValueId, ValueId),
    StreamingStore(StreamingMove, ValueId, ValueId),
    StreamingLoad(StreamingMove, ValueId),
    ScalarAssembly(ScalarAssembly, [Option<ValueId>; 2]),
    CpuId(ValueId, ValueId),
    DivideWide([ValueId; 3]),
    FloatAssembly(FloatAssembly, [Option<ValueId>; 3]),
    MemoryAssembly(MemoryAssembly, u32),
    InlineAssembly(u32, u32),
    AssemblySymbol(DefId),
    InlineOutput(ValueId, u8),
    MaskedAssembly(MaskedMove, [Option<ValueId>; 3]),
    LayoutOffset(TypeId, u32, u32),
    Cast(Cast, ValueId),
    Call {
        signature: TypeId,
        callee: ValueId,
        args: CallOperands,
        // The template has no reference storage at this result position.
        symbolic_result: bool,
        // An implicit trait call can consume a preceding thin call result
        // directly when there are no other uses of that result.
        forward_call_arguments: bool,
        index_result: bool,
    },
}

#[derive(Clone, Copy)]
struct CallOperands(u32);

impl CallOperands {
    // A normal call packs its start and length into the CFG value record.
    // Large arenas and unusually wide calls retain full-width indices.
    const INDEXED: u32 = 1 << 31;
    const START_BITS: u32 = 24;
    const START_LIMIT: u32 = 1 << Self::START_BITS;

    fn new(large: &mut Vec<(u32, u32)>, first: u32, count: u32) -> BuildResult<Self> {
        Ok(
            if first < Self::START_LIMIT && count < (Self::INDEXED >> Self::START_BITS) {
                Self(first | (count << Self::START_BITS))
            } else {
                let index = output_index(large.len())?;
                if index >= Self::INDEXED {
                    return Err(Missing("representable large call index"));
                }
                large.push((first, count));
                Self(Self::INDEXED | index)
            },
        )
    }

    fn bounds(self, large: &[(u32, u32)]) -> (u32, u32) {
        if self.0 < Self::INDEXED {
            (self.0 & (Self::START_LIMIT - 1), self.0 >> Self::START_BITS)
        } else {
            large[(self.0 & !Self::INDEXED) as usize]
        }
    }
}

#[cfg(test)]
const _: () = assert!(std::mem::size_of::<Value>() == 20);

impl Model {
    fn call_operands(&self, args: CallOperands) -> &[ValueId] {
        let (first, count) = args.bounds(&self.large_calls);
        &self.arguments[first as usize..(first + count) as usize]
    }

    fn async_closure_frame(
        &mut self,
        typed: &super::TypedCrate,
        first_value: usize,
        receiver: Option<ValueId>,
        arguments: std::ops::Range<usize>,
    ) -> BuildResult<Rvalue> {
        let first = self.fields.len();
        for argument in receiver
            .into_iter()
            .chain(self.arguments[arguments].iter().copied())
        {
            if typed
                .types
                .has_frame_field(self.values[first_value + argument.index()].ty)
            {
                let field = output_index(self.fields.len() - first + 1)?;
                self.fields.push((field, argument));
            }
        }
        let id = output_index(self.aggregates.len())?;
        self.aggregates.push(AggregateValue {
            variant: None,
            fields: output_index(first)?..output_index(self.fields.len())?,
        });
        Ok(Rvalue::Aggregate(id))
    }

    fn caller_site(&self, index: usize) -> Option<super::caller::PortableSite> {
        let index = u32::try_from(index).ok()?;
        let slot = self
            .caller_sites
            .binary_search_by_key(&index, |&(value, _)| value)
            .ok()?;
        Some(self.caller_sites[slot].1)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ReadKind {
    Copy,
    Move,
    // An aligned pointer read in the generated mutable slice cursor. The
    // cursor replaces the old reference with its disjoint tail before return.
    SliceCursor,
    // A field of compiler-owned storage transferred by aggregate coercion.
    CoercionField,
}

#[derive(Clone, Copy)]
struct Statement {
    source: NodeId,
    kind: Instruction,
}

#[derive(Clone, Copy)]
enum Instruction {
    Live(LocalId),
    Dead(LocalId),
    EndStorage { first: LocalId, last: LocalId },
    Store(Place, ValueId),
    Project(ProjectionId),
    Select(ProjectionId),
    Probe(Place),
    ProbeValue(Place),
    Mention(Place),
    Validate(Place),
    CaptureInput(Place),
    GuardStart(u32),
    GuardUse(u32), // Guard view index.
    GuardEnd(u32),
    BindView(LocalId, Place),
    Eval(ValueId),
    EndTemporary(ValueId),
    TransferTemporary(LocalId),
    EndBorrowedTemporary(ValueId),
    RequireDestruction(LocalId),
    Destroy(u32),
    DestroyParts(u32),
    DropFlag(u32, bool),
}

#[derive(Clone)]
struct Block {
    statements: Range<u32>,
    terminator: Terminator,
    source: NodeId,
}

impl Model {
    // Exclude proof scratch such as guard_decisions. The next body clears it
    // before building its own decisions, so it cannot be charged to either
    // body's retained storage.
    fn retained_storage(&self) -> usize {
        fn bytes<T>(records: &[T]) -> usize {
            std::mem::size_of_val(records)
        }
        bytes(&self.bodies)
            + self.generator_frames.as_ref().map_or(0, |frames| {
                frames
                    .values()
                    .map(|frame| {
                        std::mem::size_of_val(frame)
                            + bytes(&frame.saved)
                            + bytes(&frame.reloads)
                            + bytes(&frame.loop_exits)
                            + bytes(&frame.await_blocks)
                    })
                    .sum()
            })
            + bytes(&self.locals)
            + bytes(&self.projections)
            + bytes(&self.aggregates)
            + bytes(&self.fields)
            + bytes(&self.values)
            + bytes(&self.arguments)
            + bytes(&self.large_calls)
            + bytes(&self.caller_sites)
            + self.caller_definitions.as_ref().map_or(0, |sites| {
                sites.capacity() * std::mem::size_of::<(DefId, super::caller::PortableSite)>()
            })
            + self.imported_call_targets.as_ref().map_or(0, |targets| {
                targets.capacity() * std::mem::size_of::<(usize, DefId)>()
            })
            + bytes(&self.statements)
            + bytes(&self.blocks)
            + bytes(&self.guard_bodies)
            + bytes(&self.guards)
            + bytes(&self.guard_tests)
            + bytes(&self.guard_views)
            + bytes(&self.guard_bindings)
            + bytes(&self.selections)
            + self.guard_alias_count * std::mem::size_of::<Place>()
            + self.promoted_temporaries.len() * std::mem::size_of::<(usize, PromotedTemporary)>()
            + self.two_phase.len() * std::mem::size_of::<(usize, ValueId)>()
            + self.destruction.storage()
    }

    fn clear(&mut self) {
        self.destruction.clear();
        self.scoped_copies.clear();
        self.reference_operation = None;
        self.bodies.clear();
        if let Some(frames) = &mut self.generator_frames {
            frames.clear();
        }
        self.locals.clear();
        self.projections.clear();
        self.aggregates.clear();
        self.fields.clear();
        self.values.clear();
        self.arguments.clear();
        self.large_calls.clear();
        self.imported_call_targets = None;
        self.caller_sites.clear();
        self.caller_definitions = None;
        self.statements.clear();
        self.blocks.clear();
        self.guard_bodies.clear();
        self.guards.clear();
        self.guard_tests.clear();
        self.guard_views.clear();
        self.guard_aliases.clear();
        self.guard_alias_count = 0;
        self.guard_bindings.clear();
        self.selections.clear();
        self.promoted_temporaries.clear();
        self.two_phase.clear();
        self.guard_decisions.clear();
        self.temporary_ends.clear();
    }

    fn guard_body(&self, body: &Body) -> Option<&GuardBody> {
        body.guard_index
            .map(|id| &self.guard_bodies[(id.get() - 1) as usize])
    }

    fn guard_range(&self, body: &Body) -> Range<usize> {
        self.guard_body(body)
            .map_or(0..0, |facts| facts.guards.indices())
    }

    fn guard_origins(&self, body: &Body, local: LocalId) -> &[Place] {
        let LocalRole::GuardView(id) = self.locals[body.locals.first() + local.index()].role else {
            return &[];
        };
        let view = &self.guard_views[id as usize];
        if view.multiple {
            &self.guard_aliases[&id]
        } else {
            view.origin.as_slice()
        }
    }

    fn locals(&self, body: &Body) -> &[Local] {
        &self.locals[body.locals.indices()]
    }

    fn blocks(&self, body: &Body) -> &[Block] {
        &self.blocks[body.blocks.indices()]
    }

    fn value(&self, body: &Body, id: ValueId) -> &Value {
        &self.values[body.values.first() + id.index()]
    }

    fn projection(&self, body: &Body, id: ProjectionId) -> &Projection {
        &self.projections[body.projections.first() + id.index()]
    }

    fn place_root(&self, body: &Body, mut place: Place) -> Option<Place> {
        while let Place::Projection(id) = place {
            let projection = self.projection(body, id);
            if matches!(projection.kind, ProjectionKind::Dereference { .. }) {
                return None;
            }
            place = projection.base;
        }
        Some(place)
    }

    fn statements(&self, block: &Block) -> &[Statement] {
        &self.statements[block.statements.start as usize..block.statements.end as usize]
    }
}

#[derive(Clone, Copy)]
enum Terminator {
    Jump(BlockId),
    Yield(ValueId, BlockId),
    Branch(ValueId, BlockId, BlockId),
    FalseEdge(BlockId, BlockId),
    Invoke(ValueId, BlockId, BlockId),
    CheckBounds(ProjectionId, BlockId, BlockId),
    DropScope(BlockId, BlockId),
    Return(ValueId),
    Abort,
    Resume,
    TerminateUnwind,
    Unreachable,
}

impl Terminator {
    fn successors(&self) -> [Option<BlockId>; 2] {
        match *self {
            Self::Jump(next) | Self::Yield(_, next) => [Some(next), None],
            Self::Branch(_, yes, no) | Self::FalseEdge(yes, no) => [Some(yes), Some(no)],
            Self::Invoke(_, normal, cleanup)
            | Self::CheckBounds(_, normal, cleanup)
            | Self::DropScope(normal, cleanup) => [Some(cleanup), Some(normal)],
            Self::Return(_)
            | Self::Abort
            | Self::Resume
            | Self::TerminateUnwind
            | Self::Unreachable => [None, None],
        }
    }
}
