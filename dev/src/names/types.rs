use crate::on_demand::OnDemand;
use crate::source::output_index;
mod aggregates;
mod assembly;
mod attributes;
mod body;
pub(super) mod caller;
mod constants;
mod dead_places;
mod declarations;
mod equality;
mod field_reflection;
mod inhabitation;
mod instances;
mod ir;
mod layout;
mod linkage;
mod metadata;
mod output;
mod patterns;
mod regions;
mod startup;
mod storage_tail;
mod store;
mod terms;
mod type_identity;
mod type_patterns;
mod x86_features;
mod x86_intrinsics;

pub use attributes::LintKind as WarningCode;
pub(crate) use attributes::Warning;
pub(crate) use ir::lowir::{ObjectWriter, Program, UnitWriter};
pub(crate) use linkage::LibraryIdentity;
pub(crate) use linkage::NativeLinks;
pub(crate) use linkage::TargetIntrinsicCensus;
pub(crate) use x86_features::supported_feature_names as x86_target_features;

use crate::fasthash::{HashMap, HashSet};
use std::num::NonZeroU32;

use crate::source::{Offset, Span};
use crate::syntax::{BinaryOp, Children, NodeId, Syntax, UnaryOp};

use super::{
    DefId, Error, ExpansionError, FileId, Graph, Key, Missing, Namespace, ROOT_SCOPE, Site, Target,
};
use store::{Region, TypeId, Types};

type ProjectionArguments = HashMap<Site, Vec<(Site, Site)>>;

type ImportedAsyncFrames = HashMap<ClosureId, [Option<(DefId, u32)>; 2]>;

type FutureDropRanges = HashMap<TypeId, Box<[(u32, u32)]>>;

type ResumableTemplates = HashMap<u32, Vec<(Site, TypeId)>>;

type ClosureLexicalOwners = HashMap<ClosureId, (Site, Option<Site>)>;

type BoundCallReceivers = HashMap<Site, (TypeId, Option<TypeId>)>;

type DeclarationNumbers = (
    Vec<(DefId, usize)>,
    Option<(usize, usize)>,
    Vec<(DefId, usize)>,
);

type Result<T> = std::result::Result<T, ExpansionError>;
type FactResult<T> = std::result::Result<T, Missing>;

/// Encode a zero-based table position in an optional nonzero handle.
fn table_slot(index: u32) -> Result<NonZeroU32> {
    NonZeroU32::MIN
        .checked_add(index)
        .ok_or_else(|| Error::internal("table position exceeds nonzero handle range").into())
}

pub(super) const METADATA_PRIMITIVES: usize = store::Primitive::ALL.len();

impl TypedCrate {
    // Only visit expression nodes after the checker has recorded their types.
    // The table is sparse because syntax also contains non-expression nodes.
    fn expression_type(&self, site: Site) -> TypeId {
        let Some(ty) = self.facts[site.file.index()][site.node.index()] else {
            unreachable!("checked expression has no type at {site:?}");
        };
        ty
    }

    fn definition_type(&self, def: DefId) -> std::result::Result<TypeId, Missing> {
        self.definitions
            .get(def.index())
            .copied()
            .flatten()
            .ok_or(Missing("type of a resolved definition"))
    }
}

impl Graph {
    pub(super) fn ensure_primitives(&mut self) -> DefId {
        if let Some(base) = self.primitive_base {
            return base;
        }
        let base = DefId::new(self.definitions.len());
        self.primitive_base = Some(base);
        for primitive in store::Primitive::ALL {
            let name = self.names.intern(primitive.name());
            self.new_def(super::Definition {
                name,
                scope: ROOT_SCOPE,
                access: super::Access::PUBLIC,
                site: None,
                members: None,
                namespace: Namespace::Type,
                kind: super::Kind::Primitive,
            });
        }
        base
    }

    pub(super) fn primitive_definition(&self, ordinal: u32) -> Option<DefId> {
        let base = self.primitive_base?;
        ((ordinal as usize) < METADATA_PRIMITIVES)
            .then(|| DefId::new(base.index() + ordinal as usize))
    }
}

#[derive(Clone, Copy)]
struct Function {
    hints: store::CodegenHints,
    def: DefId,
    source: Site,
    signature: TypeId,
    body: Site,
    parameters: (u32, u32),
    facts: u32,
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
struct ClosureId(u32);

impl ClosureId {
    // Source definitions and monomorphizations grow from the bottom.
    // Virtual table methods use the top of the definition ID space.
    const FIRST_SYMBOL: usize = 1 << 31;
    const IMPORTED: u32 = 1 << 31;

    fn symbol(self) -> DefId {
        if self.0 & Self::IMPORTED != 0 {
            DefId::new((self.0 & !Self::IMPORTED) as usize)
        } else {
            DefId::new(Self::FIRST_SYMBOL + self.0 as usize)
        }
    }

    fn imported(def: DefId) -> Option<Self> {
        let index = u32::try_from(def.index()).ok()?;
        (def.index() < Self::FIRST_SYMBOL).then_some(Self(Self::IMPORTED | index))
    }

    fn from_symbol(def: DefId, count: u32) -> Option<Self> {
        let index = def.index().checked_sub(Self::FIRST_SYMBOL)?;
        let index = u32::try_from(index).ok()?;
        (index < count).then_some(Self(index))
    }
}

#[derive(Clone, Copy)]
struct MethodCall {
    callable: TypeId,
    receiver: TypeId,
    borrow: Option<TypeId>,
    dereferences: u32,
}

#[derive(Clone, Copy)]
struct Initializer {
    def: DefId,
    source: Site,
    ty: TypeId,
    value: Site,
    kind: InitializerKind,
    facts: u32,
}

#[derive(Clone, Copy)]
struct Parameter {
    source: NodeId,
    def: Option<DefId>,
    ty: TypeId,
    index: u32,
}

#[derive(Clone, Copy, Default)]
struct FactOffsets {
    links: u32,
    scalars: u32,
    operations: u32,
    adjustments: u32,
}

impl FactOffsets {
    fn checked(
        links: usize,
        scalars: usize,
        operations: usize,
        adjustments: usize,
    ) -> FactResult<Self> {
        Ok(Self {
            links: output_index(links)?,
            scalars: output_index(scalars)?,
            operations: output_index(operations)?,
            adjustments: output_index(adjustments)?,
        })
    }
}

#[derive(Clone, Copy)]
enum InitializerKind {
    Const,
    Static,
    StaticMut,
}

#[derive(Clone, Copy)]
enum NodeLink {
    Binding(DefId),
    Data(DefId),
    ImportedConstant(u32),
    Direct(DefId),
    Control(NodeId),
    Callable(TypeId),
    ClosurePointer(TypeId),
    BoundCallable(TypeId),
    Closure(ClosureId),
    ObjectConversion(store::List),
    InlineConstant(u32),
}

#[cfg(test)]
const _: () = assert!(std::mem::size_of::<NodeLink>() == 8);

#[derive(Clone, Copy)]
enum ScalarKind {
    Integer,
    Float(crate::literal::number::FloatType),
    Bool,
    Char,
}

impl ScalarKind {
    fn of_type(types: &Types, ty: TypeId) -> Option<Self> {
        use store::{Primitive, Shape};

        match types.get(ty) {
            Shape::Primitive(Primitive::Integer(_)) => Some(Self::Integer),
            Shape::Primitive(Primitive::Float(kind)) => Some(Self::Float(kind)),
            Shape::Primitive(Primitive::Bool) => Some(Self::Bool),
            Shape::Primitive(Primitive::Char) => Some(Self::Char),
            _ => None,
        }
    }
}

#[derive(Clone, Copy)]
struct Scalar {
    site: Site,
    kind: ScalarKind,
    bits: [u8; 16],
}

#[derive(Clone, Copy)]
enum Operation<T> {
    AssemblySymbol(DefId),
    Unary(UnaryOp, T, bool),
    Borrow(bool),
    RawAddress { mutable: bool, readdress: bool },
    Dereference(T),
    IndexDynamic,
    IndexRange(T, u32, u32),
    IndexDeref(u32, u32, bool),
    Binary(BinaryOp, T, T),
    Assign(DefId, BinaryOp, T, T),
    AssignProject(BinaryOp, T, T),
    CompoundCall(T, T),
    OperatorCall(T, T),
    ComparisonCall(T, T),
    IndexCall(T, T, u32, u32),
    DerefCall(u32),
    FieldDeref(AggregateOp, u32, u32),
    For(u32),
    Await(u32),
    Generator,
    AsyncBlock,
    Coroutine,
    Cast(Cast, T, T),
    Call(T),
    CallDeref(T, u32),
    CallBorrow(T, T, u32),
    CallDerefChain(T, CallDerefChain),
    CallBorrowDerefChain(T, T, CallDerefChain),
    MethodDeref(T, u32, u32),
    Predicate,
    Aggregate(AggregateOp),
    ClosureMention,
    ConstantRepeat,
}

#[derive(Clone, Copy, Default)]
struct CallDerefChain {
    first: u32,
    count: u16,
    references: u16,
}

#[derive(Clone, Copy)]
struct ForCalls<T> {
    conversion: (T, T),
    next: (T, T),
    pattern: patterns::PatternId,
}

#[derive(Clone, Copy)]
struct AwaitPlan<T> {
    conversion: (T, T),
    poll: (T, T),
}

#[cfg(test)]
const _: () = assert!(std::mem::size_of::<AwaitPlan<TypeId>>() == 16);

#[derive(Clone, Copy)]
enum DerefStep<T> {
    Trait {
        item: T,
        signature: T,
        references: u32,
    },
    OwnedBox {
        owner: T,
        references: u32,
    },
}

impl<T> DerefStep<T> {
    fn references(&self) -> u32 {
        match *self {
            Self::Trait { references, .. } | Self::OwnedBox { references, .. } => references,
        }
    }
}

impl<T: Copy> Operation<T> {
    fn call(self) -> (T, Option<T>, u32) {
        match self {
            Self::Call(signature) | Self::MethodDeref(signature, ..) => (signature, None, 0),
            Self::CallDeref(signature, dereferences) => (signature, None, dereferences),
            Self::CallBorrow(signature, borrow, dereferences) => {
                (signature, Some(borrow), dereferences)
            }
            Self::CallDerefChain(signature, chain) => {
                (signature, None, u32::from(chain.references))
            }
            Self::CallBorrowDerefChain(signature, borrow, chain) => {
                (signature, Some(borrow), u32::from(chain.references))
            }
            _ => unreachable!(),
        }
    }

    fn call_deref_chain(self) -> Option<CallDerefChain> {
        match self {
            Self::CallDerefChain(_, chain) | Self::CallBorrowDerefChain(_, _, chain) => Some(chain),
            _ => None,
        }
    }

    fn new_deref_call(signature: T, borrow: Option<T>, chain: CallDerefChain) -> Self {
        match borrow {
            Some(borrow) => Self::CallBorrowDerefChain(signature, borrow, chain),
            None => Self::CallDerefChain(signature, chain),
        }
    }

    fn new_call(signature: T, borrow: Option<T>, dereferences: u32) -> Self {
        match (borrow, dereferences) {
            (Some(borrow), count) => Self::CallBorrow(signature, borrow, count),
            (None, 0) => Self::Call(signature),
            (None, count) => Self::CallDeref(signature, count),
        }
    }
}

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
enum AggregateOp {
    Constructor(u32),
    Field(u32),
    TupleField(u32),
}

#[derive(Clone, Copy, Debug)]
enum Cast {
    IntegerToInteger,
    EnumToInteger,
    IntegerToFloat,
    FloatToInteger,
    FloatToFloat,
    BoolToInteger,
    CharToInteger,
    U8ToChar,
    FunctionPointer,
    RawPointer,
    ReferenceUnsize,
    IntegerToPointer,
    PointerToInteger,
    FunctionToPointer,
    FunctionToInteger,
    Identity,
}

#[derive(Clone, Copy)]
enum Adjustment<T> {
    Never,
    FunctionPointer,
    RawPointer,
    Dereference,
    DerefCall(u32),
    Unsize(store::List),
    Reborrow(T, ReborrowKind),
    Equality,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ReborrowKind {
    Shorten,
    Unsize,
    Cast,
    ReturnedCast,
}

#[derive(Clone, Copy)]
enum RegionOrigin {
    Annotation,
    CallableAnnotation,
    Inference,
    ItemArgument,
    ResultArgument,
    LocalInput,
    CallArgument,
    ExpressionBorrow,
    ClosureResult,
    PatternBorrow,
    PatternInput,
    UniversalAlias,
    QuantifiedProof,
    QuantifiedUniversal(u32),
    QuantifiedWitness(u32),
    ConstantDeclarationProof,
    ProjectionBinder,
    ProjectionWitness,
}

#[derive(Clone, Copy)]
enum RegionCoercion {
    FunctionPointer,
    FunctionCast,
    RawPointer,
    RawElement(bool),
    Reborrow,
    ArrayToSlice,
    SameShape,
    CallInput,
    ProjectedArgument,
    LocalInput,
}

#[derive(Clone, Copy)]
enum RegionFact {
    Equal {
        body: Site,
        source: Site,
        regions: [[u32; 2]; 2],
    },
    AliasEqual {
        body: Site,
        source: Site,
        regions: [[u32; 2]; 2],
    },
    FamilyRegion {
        body: Site,
        source: Site,
        regions: [[u32; 2]; 2],
    },
    BoundInput {
        body: Site,
        source: Site,
        ty: TypeId,
        first: NonZeroU32,
    },
    FamilyType {
        body: Site,
        source: Site,
        ty: TypeId,
        target: [u32; 2],
    },
    Variable {
        body: Site,
        source: Site,
        region: Region,
        origin: RegionOrigin,
    },
    ClosureInput {
        body: Site,
        caller: NonZeroU32,
        slot: u32,
    },
    ClosureArgument {
        body: Site,
        shared: NonZeroU32,
        local: [u32; 2],
    },
    ClosureReceiver {
        body: Site,
        lexical: u32,
        input: u32,
    },
    ClosureCapture {
        body: Site,
        enclosing: Site,
        slot: u32,
        origin: [u32; 2],
    },
    // A resumed closure's requirement between two regions of its creator,
    // `longer: shorter` in the creator's frame. The creator proves it.
    ClosureRequirement {
        body: Site,
        enclosing: Site,
        regions: [[u32; 2]; 2],
    },
    Coercion {
        body: Site,
        source: Site,
        actual: TypeId,
        expected: TypeId,
        kind: RegionCoercion,
    },
    DiscardedRepeat {
        body: Site,
        source: Site,
        actual: TypeId,
        expected: TypeId,
        // The operand and element use consecutive proof-only region slots.
        first: NonZeroU32,
    },
}

#[cfg(test)]
const _: () = assert!(std::mem::size_of::<RegionFact>() == 36);

#[derive(Default)]
struct BodyRegions {
    signatures: HashMap<Site, declarations::generics::SignatureRegions>,
    record_results: Option<Box<HashMap<DefId, declarations::generics::ProjectedRecordResult>>>,
    record_field_paths: Option<Box<store::Lists<u32>>>,
    annotations: Option<Box<HashMap<Site, (Site, Region)>>>,
    projection_arguments: Option<Box<ProjectionArguments>>,
    borrowed_locals: Option<Box<crate::fasthash::HashSet<DefId>>>,
    shared_closure_inputs: Option<Box<body::closure::SharedInputs>>,
}

struct RegionUnit {
    root: Site,
    next: NonZeroU32,
}

impl RegionUnit {
    fn new(root: Site) -> Self {
        Self {
            root,
            next: NonZeroU32::MIN,
        }
    }

    fn fresh(&mut self, facts: &mut Vec<RegionFact>, source: Site, origin: RegionOrigin) -> Region {
        let region = Region::Pending(self.next);
        self.next = crate::arena_index::advance(self.next, 1);
        facts.push(RegionFact::Variable {
            body: self.root,
            source,
            region,
            origin,
        });
        region
    }

    fn allocate_aliases(
        &mut self,
        facts: &mut Vec<RegionFact>,
        source: Site,
        count: u32,
        aliases: &mut Vec<Region>,
    ) -> bool {
        if count == 0 || !aliases.is_empty() {
            return false;
        }
        aliases.extend((0..count).map(|_| self.fresh(facts, source, RegionOrigin::UniversalAlias)));
        true
    }
}

#[derive(Default)]
struct BodyFeatures {
    direct_source_call: bool,
    requires_unwind: bool,
    object_conversions: bool,
}

pub(crate) struct TypedCrate {
    move_diagnostics: Option<Box<attributes::MoveDiagnostics>>,
    inspected_receivers: Vec<(Site, Site, DefId, TypeId, bool)>,
    loan_profile: bool,
    body_features: BodyFeatures,
    associated: declarations::receivers::Inventory,
    traits: declarations::traits::TraitTable,
    trait_aliases: Option<Box<declarations::traits::Aliases>>,
    normalized_nodes: Option<Box<HashMap<Site, (TypeId, TypeId)>>>,
    normalized_definitions: Option<Box<HashMap<DefId, (TypeId, TypeId)>>>,
    opaque_returns: Option<Box<declarations::OpaqueReturns>>,
    types: Types,
    aggregates: aggregates::Aggregates,
    layout_order: Vec<TypeId>,
    definitions: Vec<Option<TypeId>>,
    facts: Vec<Vec<Option<TypeId>>>,
    links: Vec<(Site, NodeLink)>,
    // Lazy metadata loading can occur inside a local body's fact range.
    imported_links: Vec<(Site, NodeLink)>,
    fact_count: usize,
    scalars: Vec<Scalar>,
    // Portable operands outlive the body-fact batches drained by const queries.
    imported_scalars: Vec<[u8; 16]>,
    operations: Vec<(Site, Operation<TypeId>)>,
    for_calls: Vec<ForCalls<TypeId>>,
    await_plans: Vec<AwaitPlan<TypeId>>,
    await_variants: Option<[DefId; 2]>,
    await_conversion_checked: bool,
    async_functions: Option<Box<HashMap<DefId, (TypeId, TypeId)>>>,
    async_closures: Option<Box<crate::fasthash::HashSet<ClosureId>>>,
    imported_async_closure_frames: Option<Box<ImportedAsyncFrames>>,
    future_outputs: Option<Box<HashMap<TypeId, TypeId>>>,
    future_drops: Option<Box<FutureDropRanges>>,
    generator_contract: Option<body::resumable::GeneratorContract>,
    coroutine_variants: Option<[u32; 2]>,
    resumable_environments: Option<Box<HashMap<DefId, body::closure::Environment>>>,
    resumable_templates: Option<Box<ResumableTemplates>>,
    generator_bodies: Option<Box<HashMap<TypeId, ir::GeneratorBody>>>,
    frames_prepared: bool,
    deref_steps: Vec<DerefStep<TypeId>>,
    unsize_paths: Option<Box<store::Lists<u32>>>,
    adjustments: Vec<(Site, Adjustment<TypeId>, TypeId)>,
    autoderefs: HashMap<Site, u32>,
    functions: Vec<Function>,
    naked_assembly: Option<Box<HashMap<DefId, Site>>>,
    inline_assembly: Vec<std::sync::Arc<crate::assembly::template::Template>>,
    closures: Vec<Function>,
    closure_count: u32,
    closure_signature_owners: Option<Box<HashMap<ClosureId, body::closure::SignatureOwner>>>,
    closure_contract_owners: Option<Box<HashMap<DefId, DefId>>>,
    closure_mentions: Option<Box<body::closure::WildcardCaptures>>,
    closure_environments: Option<Box<HashMap<ClosureId, body::closure::Environment>>>,
    closure_lexical_owners: Option<Box<ClosureLexicalOwners>>,
    named_closures: Option<Box<HashMap<ClosureId, DefId>>>,
    imported_closure_kinds: Option<Box<HashMap<ClosureId, crate::names::external::CallTrait>>>,
    pending_closure_kinds:
        Option<Box<HashMap<ClosureId, Option<crate::names::external::CallTrait>>>>,
    mutable_callbacks: Option<Box<HashSet<ClosureId>>>,
    opaque_call_adapters: Option<Box<HashMap<Site, TypeId>>>,
    bound_call_receivers: Option<Box<BoundCallReceivers>>,
    generated_bound_calls: Option<Box<HashMap<Site, DefId>>>,
    templates: HashMap<DefId, instances::Template>,
    instances: Option<Result<instances::Instances>>,
    captured_cfgs: Option<Box<HashMap<DefId, ir::CapturedCfg>>>,
    template_type_count: usize,
    checked_const_argument_bodies: usize,
    generic_parameters: Vec<DefId>,
    initializers: Vec<Initializer>,
    parameters: Vec<Parameter>,
    body_facts: Vec<FactOffsets>,
    transfer_bodies: Vec<u32>,
    contracts: regions::Declarations,
    argument_values: Option<Box<constants::ArgumentValues>>,
    constant_publication: Option<Box<constants::publication::Arguments>>,
    inline_constants: Option<Box<HashMap<Site, constants::InlineSource>>>,
    layout_offsets: Option<Box<HashMap<Site, Box<[layout::OffsetStep]>>>>,
    reflected_tables: OnDemand<std::collections::VecDeque<(Site, TypeId, TypeId)>>,
    metadata_promotions: OnDemand<Vec<constants::PromotionSource>>,
    source_constant_ids: Option<Box<[DefId]>>,
    imported_constants: HashMap<DefId, constants::TypedValue>,
    imported_value_graphs: HashMap<DefId, metadata::ValueGraph>,
    imported_statics: HashMap<DefId, constants::ImportedStatic>,
    imported_symbols: HashMap<DefId, Box<str>>,
    imported_foreign_unwind: Option<Box<HashSet<DefId>>>,
    imported_specialization_names: HashMap<DefId, Box<str>>,
    caller_tracking: Option<Box<HashSet<DefId>>>,
    // The functions and closures with `#[rustc_inherit_overflow_checks]`,
    // recorded only in a crate whose own arithmetic wraps.
    inherit_overflow_checks: Option<Box<HashSet<Site>>>,
    // Imported bodies whose arithmetic wraps: their crate's did, and they
    // do not inherit the overflow checks of this one.
    wrapping_bodies: Option<Box<HashSet<DefId>>>,
    target_features: Option<Box<HashMap<DefId, x86_features::TargetFeatures>>>,
    caller_layout: Option<Box<caller::LocationLayout>>,
    const_methods: Option<Box<HashSet<DefId>>>,
    const_closures: Option<Box<HashMap<DefId, Option<DefId>>>>,
    export_generics: Option<Box<declarations::Generics>>,
    metadata_plan: Option<Box<metadata::ExportPlan>>,
    imported_bodies: HashMap<DefId, std::sync::Arc<ir::ImportedBody>>,
    imported_inline:
        Option<Box<HashMap<super::metadata::InlineId, std::sync::Arc<metadata::ImportedInline>>>>,
    imported_body_storage: usize,
    imported_const_functions: crate::fasthash::HashSet<DefId>,
    data: Option<Box<constants::Data>>,
    regions: Vec<RegionFact>,
    patterns: patterns::Patterns,
}

struct TypeListing {
    types: bool,
    callable_bounds: bool,
    semantics: bool,
}

struct FlowChecks {
    patterns: bool,
    regions: bool,
    loans: bool,
}

#[derive(Default)]
struct DeclarationStatus {
    reserved_initializers: bool,
    aggregate_properties_ready: bool,
    private_nominal: bool,
}

struct CheckRequests {
    bodies: bool,
    metadata_self_check: bool,
    type_names: bool,
}

struct ConstChecks {
    calls: bool,
    inspect: bool,
}

#[derive(Default)]
struct TraitFeatures {
    inherent_associated_types: bool,
    auto_traits: bool,
    trait_alias: bool,
}

#[derive(Default)]
struct CrateFeatures {
    wide_float: u8,
    rustc_attrs: bool,
    aggregate_const: bool,
    callable_abis: u8,
    traits: TraitFeatures,
}

struct Checker<'a> {
    graph: &'a Graph,
    features: CrateFeatures,
    listing: TypeListing,
    flow: FlowChecks,
    status: DeclarationStatus,
    requests: CheckRequests,
    constants: ConstChecks,

    root_node: NodeId,
    library: Option<&'a linkage::Library>,
    typed: TypedCrate,
    references: HashMap<Site, DefId>,
    associated_values: HashMap<Site, DefId>,
    associated_types: HashMap<Site, (DefId, super::ScopeId)>,
    inherent: declarations::receivers::InherentMethods,
    trait_visibility: declarations::trait_visibility::TraitVisibility,
    trait_probe: Option<Box<terms::Terms>>,
    header_readiness: Option<Box<declarations::receivers::readiness::Readiness>>,
    early_inherent: Option<Box<declarations::receivers::early_methods::EarlyMethods>>,
    inspect_traits: bool,
    inspect_generics: bool,
    equality: equality::Equality,
    accessible_types: crate::fasthash::HashSet<(super::ModuleId, TypeId)>,
    field_names: HashMap<u32, HashMap<Box<str>, u32>>,
    object_reflection: Option<Box<type_identity::table::Proofs>>,
    bindings: HashMap<Site, DefId>,
    associated_type_depth: u8,
    ungated_wide_type: Option<Site>,
    body_binders: HashMap<Site, declarations::Binder>,
    body_regions: BodyRegions,
    opaque_readiness: Option<Box<body::readiness::Readiness>>,
    erased_binder_sites: Option<Box<crate::fasthash::HashSet<Site>>>,
    future_markers: Vec<(Site, DefId, TypeId, Option<DefId>)>,
    explicit_destructors: crate::fasthash::HashSet<Site>,
    generics: declarations::Generics,
    applications: aggregates::ApplicationWork,
    storage_properties: Option<Box<aggregates::StorageProperties>>,
    pending_fields: Option<Box<aggregates::FieldDeclarations>>,
    const_queries: Option<Box<constants::Queries>>,
    metadata_work: Option<Box<metadata::ImportWork<'a>>>,
    const_facts: constants::ConstantFacts,
    dead_places: dead_places::DeadPlaces,
    transmute_uses: Option<Box<declarations::TransmuteUses>>,
    source_copy_next: Option<usize>,
    caller_intrinsic: Option<DefId>,
    source_operator_methods: Option<Box<HashMap<DefId, DefId>>>,
    for_lowir: bool,
    constant_language: Option<Box<ConstantLanguage>>,
    attributes: Option<attributes::Attributes>,
}

#[derive(Default)]
struct ConstantLanguage {
    parameter: Option<DefId>,
    pointee_sized: Option<DefId>,
    meta_sized: Option<DefId>,
    sized: Option<DefId>,
    destruct: Option<DefId>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TypeMode {
    Types,
    Semantics(SemanticView),
    Patterns,
    Bodies,
    LowIr,
    Constants { source_core: bool },
    Layouts,
    Regions,
    Loans,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum SemanticView {
    Crate,
    Trait,
    Generic,
}

impl Graph {
    pub(crate) fn loans(&self, warnings: &mut Vec<Warning>) -> Result<ir::LoanInspection> {
        let (typed, attributes) =
            self.check_types(Some(attributes::Attributes::check(self)?), TypeMode::Loans)?;
        *warnings = attributes.ok_or(Missing("checked attributes"))?.warnings;
        typed.check_loans(self)
    }

    pub(crate) fn region_contracts(
        &self,
        warnings: &mut Vec<Warning>,
    ) -> Result<regions::Contracts> {
        let (typed, attributes) = self.check_types(
            Some(attributes::Attributes::check(self)?),
            TypeMode::Regions,
        )?;
        *warnings = attributes.ok_or(Missing("checked attributes"))?.warnings;
        typed.check_regions(self)
    }

    pub(crate) fn inspect_semantics(
        &mut self,
        view: SemanticView,
    ) -> Result<(TypedCrate, Vec<Warning>)> {
        if view != SemanticView::Crate {
            self.reserve_anonymous_type_inputs();
        }
        let (typed, attributes) = self.check_types(
            Some(attributes::Attributes::check(self)?),
            TypeMode::Semantics(view),
        )?;
        Ok((
            typed,
            attributes.ok_or(Missing("checked attributes"))?.warnings,
        ))
    }

    pub(crate) fn typecheck(&mut self, warnings: &mut Vec<Warning>) -> Result<TypedCrate> {
        self.validate_feature_requests()?;
        if self.source_provider() {
            self.resolve_source_intrinsics(true)?;
        }
        self.reserve_anonymous_type_inputs();
        let library = linkage::Library::discover(self, false)?;
        self.check_types_with_library(
            Some(attributes::Attributes::check(self)?),
            TypeMode::Types,
            Some(&library),
            Some(warnings),
            false,
        )
        .map(|(typed, _)| typed)
    }

    pub(crate) fn select_patterns(&self) -> Result<(TypedCrate, Vec<Warning>)> {
        let (typed, attributes) = self.check_types(
            Some(attributes::Attributes::check(self)?),
            TypeMode::Patterns,
        )?;
        Ok((
            typed,
            attributes.ok_or(Missing("checked attributes"))?.warnings,
        ))
    }

    pub(crate) fn build_bodies(&self) -> Result<ir::BodyCrate> {
        let (typed, attributes) =
            self.check_types(Some(attributes::Attributes::check(self)?), TypeMode::Bodies)?;
        Ok(typed.build_bodies(
            self,
            attributes.ok_or(Missing("checked attributes"))?.warnings,
        )?)
    }

    pub(crate) fn ownership(&self, warnings: &mut Vec<Warning>) -> Result<ir::Ownership> {
        if self.source_provider() {
            self.validate_feature_requests()?;
        }
        let (typed, attributes) =
            self.check_types(Some(attributes::Attributes::check(self)?), TypeMode::Loans)?;
        *warnings = attributes.ok_or(Missing("checked attributes"))?.warnings;
        typed.check_ownership(self)
    }

    fn library_body_abi(&self, site: Site) -> Option<store::Abi> {
        let crate::syntax::items::ItemKind::Function { qualifiers, .. } =
            self.item_kind_at(site)?
        else {
            return None;
        };
        if !qualifiers.external() {
            return Some(store::Abi::Rust);
        }
        linkage::callable_convention(self, site, qualifiers.abi())
    }

    fn can_eval_function(&self, def: DefId, source: Site) -> bool {
        (self.is_const_function(source) || self.policy_flag(def, super::api_policy::COMPTIME))
            && !self
                .source_intrinsic(def)
                .is_some_and(super::source_bindings::SourceIntrinsic::direct)
    }

    fn is_const_function(&self, source: Site) -> bool {
        use crate::syntax::items::ItemKind;
        let Syntax::Item(item, _) = self.syntax(source) else {
            return false;
        };
        let file = self.modules.file(source.file);
        matches!(file.arena.items.records[item.0 as usize].kind,
            ItemKind::Function { ref qualifiers, .. } if qualifiers.constant)
    }

    pub(crate) fn inspect_constants(
        &mut self,
        warnings: &mut Vec<Warning>,
        source_core: bool,
    ) -> Result<TypedCrate> {
        self.resolve_source_intrinsics(source_core)?;
        self.reserve_anonymous_type_inputs();
        let library = linkage::Library::discover(self, false)?;
        let (mut typed, _) = self.check_types_with_library(
            Some(attributes::Attributes::check(self)?),
            TypeMode::Constants { source_core },
            Some(&library),
            Some(warnings),
            false,
        )?;
        typed.check_constant_bodies(self)?;
        Ok(typed)
    }

    pub(crate) fn into_lowir(
        self,
        warnings: &mut Vec<Warning>,
        identity: Option<&LibraryIdentity>,
        source_core: bool,
        export_metadata: bool,
        libc: bool,
    ) -> Result<(ir::lowir::Program, Option<super::metadata::MetadataOutput>)> {
        let (program, metadata) =
            self.into_checked_unit(warnings, identity, source_core, export_metadata, libc)?;
        Ok((program.ok_or(Missing("requested LowIR program"))?, metadata))
    }

    pub(crate) fn into_checked_unit(
        mut self,
        warnings: &mut Vec<Warning>,
        identity: Option<&LibraryIdentity>,
        source_core: bool,
        export_metadata: bool,
        libc: bool,
    ) -> Result<(
        Option<ir::lowir::Program>,
        Option<super::metadata::MetadataOutput>,
    )> {
        // In a standalone build all library policies are visible here.
        // Source sysroots also use features from the graph being built. A
        // crate on the stable channel may request none.
        if self.bootstrap_library() || self.source_options.channel == super::ReleaseChannel::Stable
        {
            self.validate_feature_requests()?;
        }
        if identity.is_none()
            && let Some(inputs) = &self.metadata
        {
            inputs
                .check_panic_profile(self.source_options.unwind)
                .map_err(|message| self.project_type_diagnostic(FileId::new(0), 0, &message))?;
        }
        self.resolve_source_intrinsics(source_core)?;
        self.reserve_anonymous_type_inputs();
        self.prepare_legacy_calls()?;
        let mut library = linkage::Library::discover(&self, identity.is_none())?;
        library.publish_metadata = export_metadata;
        let linked = (identity.is_some() || !library.names.is_empty()).then_some(&library);
        if self
            .metadata
            .as_ref()
            .is_some_and(|inputs| inputs.self_check)
        {
            // The producer's inference regions are meaningful only while replaying
            // its proof. Keep them out of the consumer's canonical type tables.
            self.check_types_with_library(None, TypeMode::LowIr, None, None, true)?;
        }
        let (mut typed, attributes) = self.check_types_with_library(
            Some(attributes::Attributes::check(&self)?),
            TypeMode::LowIr,
            linked,
            Some(warnings),
            false,
        )?;
        library.alias_weak_imports(&typed);
        library.validate_aliases(&self, &mut typed)?;
        // Native methods can carry a trait frame with no type or const parameters.
        let imports = library
            .imports
            .keys()
            .chain(typed.imported_symbols.keys().filter(|&&def| {
                self.def(def).kind == super::Kind::Function
                    && typed
                        .templates
                        .get(&def)
                        .is_none_or(|template| !template.has_parameters())
            }))
            .filter_map(|&def| {
                let ty = typed.definitions[def.index()]?;
                let store::Shape::Item(_, signature, ..) = typed.types.get(ty) else {
                    unreachable!()
                };
                Some((def, signature))
            })
            .collect();
        let main = if identity.is_none() && !self.modules.no_main {
            Some(typed.executable_main(&self, self.main_binding())?.0)
        } else {
            None
        };
        let mut instances = typed
            .instances
            .take()
            .unwrap_or_else(|| Ok(instances::Instances::default()));
        let startup = instances
            .as_mut()
            .ok()
            .and_then(|instances| instances.startup.take());
        let main = startup.map(|startup| startup.main).or(main);
        let mut entries = library.entries(main, &typed)?;
        entries.extend(startup.map(|startup| startup.symbol));
        library.include_rust_symbols(&self, identity, &typed);
        let mut metadata_plan = typed.metadata_plan.take();
        if let Some(plan) = &mut metadata_plan {
            plan.use_native_entries(&self, &typed, &library, &entries, attributes.as_ref());
        }
        drop(attributes);
        typed.types.finish_object_runtime_keys()?;
        let layout_count = if instances.is_err() {
            typed.template_type_count
        } else {
            typed.types.shapes.len()
        };
        let cleanup_layout = instances
            .as_mut()
            .ok()
            .and_then(|v| v.cleanup_layout.take());
        let mut layouts = match cleanup_layout {
            Some(work) => *work,
            None => layout::LayoutWork::default(),
        };
        if let Ok(instances) = &instances
            && let Some(objects) = &instances.objects
        {
            layouts.prepare_roots(
                &typed,
                &self,
                objects.tables.keys().map(|&(concrete, _)| concrete),
            )?;
        }
        if let Ok(instances) = &instances {
            let mut roots = instances
                .intrinsics
                .iter()
                .filter_map(|intrinsic| intrinsic.operation.layout_root())
                .peekable();
            if roots.peek().is_some() {
                layouts.prepare_roots(&typed, &self, roots)?;
            }
            for intrinsic in &instances.intrinsics {
                use super::source_bindings::SourceIntrinsic::{AlignOfVal, SizeOfVal};
                if let instances::IntrinsicOp::LayoutQuery(SizeOfVal | AlignOfVal, ty) =
                    intrinsic.operation
                    && !typed.types.sized(ty)
                    && layouts.layouts.prepare_dynamic_layout(&typed, ty).is_none()
                {
                    return Err(self.project_type_diagnostic(
                        FileId::new(0),
                        0,
                        "unsupported dynamically sized layout",
                    ));
                }
            }
        }
        if !typed.imported_statics.is_empty() {
            let mut roots: Vec<_> = typed
                .imported_statics
                .values()
                .map(|info| info.ty)
                .collect();
            roots.sort_unstable_by_key(|ty| ty.index());
            roots.dedup();
            layouts.prepare_roots(&typed, &self, roots.into_iter())?;
        }
        let layouts = layouts.executable(&typed, &self, layout_count)?;
        linkage::Library::validate_weak_statics(&self, &typed, &layouts)?;
        let native = ir::lowir::NativeTypes::new(&typed.types, &layouts);
        let mut generic_parameters = std::mem::take(&mut typed.generic_parameters);
        let imported_statics = std::mem::take(&mut typed.imported_statics);
        library
            .names
            .extend(std::mem::take(&mut typed.imported_symbols));
        let specialization_names = std::mem::take(&mut typed.imported_specialization_names);
        let metadata = if let Some(plan) = metadata_plan {
            Some(metadata::MetadataWriter::new(
                *plan,
                identity.ok_or(Missing("metadata crate identity"))?,
                &library,
            ))
        } else {
            None
        };
        let (mut bodies, order, metadata) = typed.executable_bodies(
            &self,
            (&entries, &library.static_exports),
            &layouts,
            &native,
            instances,
            metadata,
        )?;
        if self.source_options.inspection.metadata_only {
            return Ok((None, metadata));
        }
        let prepared = bodies.prepare_lowir(&self, layouts, order, &entries, native)?;
        let source_program = source_core && identity.is_none();
        let (library_declarations, source_ordinals, source_specializations) =
            self.lowir_declaration_numbers(&mut generic_parameters, source_program);
        let prefix = if source_program {
            self.source_options
                .identity
                .as_deref()
                .map(linkage::internal_prefix)
        } else {
            identity.map(|identity| identity.prefix().into())
        };
        let mut symbol_collision_sites = library.lowir_collision_sites(&self, prefix.as_deref());
        let statics = ir::lowir::StaticLinkage {
            libc,
            imports: imported_statics,
            exports: library.static_exports,
        };
        let has_dependency_metadata = self.metadata.is_some();
        let alloc_runtime = self
            .role(super::source_bindings::Role::GlobalAllocatorType)
            .is_some();
        let unwind = self.source_options.unwind;
        let mut program = bodies.lower_lowir(
            prepared,
            &entries,
            (main, startup),
            &imports,
            (&statics, &library.aliases),
            (&self, unwind),
        )?;
        program.linkage.alloc_runtime = alloc_runtime;
        program.weak_definitions = library.weak_definitions.take();
        program.linkage.has_dependency_metadata = has_dependency_metadata;
        if program.missing_object_metadata {
            return Err(Error::new(
                FileId::new(0),
                0,
                "object table requires virtual methods or destruction metadata",
            )
            .into());
        }
        program.set_declaration_numbering(
            generic_parameters,
            library_declarations,
            source_ordinals,
            source_specializations,
        );
        if identity.is_some() && program.needs_entry_fixups() {
            return Err(Error::new(
                FileId::new(0),
                0,
                "unaligned library relocations require runtime initialization",
            )
            .into());
        }
        program.linkage.native_exports = library.native_exports;
        // Library discovery visits function definitions in DefId order.
        program.linkage.external_functions = library.exports;
        library.names.extend(specialization_names);
        program.set_linkage_symbols(prefix, library.names);
        program.reconcile_exact_symbols(&mut symbol_collision_sites)?;
        program.select_object_spellings()?;
        Ok((Some(program), metadata))
    }

    fn lowir_declaration_numbers(
        &self,
        generic_parameters: &mut Vec<DefId>,
        source_program: bool,
    ) -> DeclarationNumbers {
        // Anonymous input binders belong to the source declaration prefix,
        // ahead of the synthesized library declarations.
        let inputs = self.anonymous_type_inputs().len();
        let mut library_declarations = Vec::new();
        library_declarations.extend(
            self.slice_length
                .map(|length| (length.method, length.ordinal + inputs)),
        );
        library_declarations.extend(
            self.external_option
                .as_deref()
                .map(|(option, _)| (option.some.value, option.some_ordinal + inputs)),
        );
        library_declarations.extend(self.iteration.as_deref().into_iter().flat_map(
            |(iteration, _)| {
                [
                    (iteration.identity, iteration.identity_ordinal + inputs),
                    (
                        iteration.reference_next,
                        iteration.reference_ordinal + inputs,
                    ),
                ]
            },
        ));
        library_declarations.extend(self.range.as_deref().into_iter().flat_map(|(range, _)| {
            range
                .methods
                .iter()
                .map(|method| (method.next, method.ordinal + inputs))
        }));
        library_declarations.extend(self.slice_cursors.as_deref().into_iter().flat_map(
            |(headers, _)| {
                headers.iter().flat_map(|header| {
                    [header.slice, header.array, header.next, header.inherent]
                        .into_iter()
                        .zip(header.ordinals.map(|ordinal| ordinal + inputs))
                })
            },
        ));
        library_declarations.extend(
            self.clone_hook
                .as_deref()
                .map(|header| (header.cursor_clone, header.ordinal + inputs)),
        );
        library_declarations.extend(
            self.manually_drop
                .as_deref()
                .map(|(manual, _)| (manual.new, manual.ordinal + inputs)),
        );
        library_declarations.extend(
            self.atomic
                .as_deref()
                .map(|atomic| (atomic.new, atomic.new_ordinal + inputs)),
        );
        // Operators are installed after resolution has allocated the source
        // binders, which already occupy slots in this declaration prefix.
        library_declarations.extend(
            self.assignments
                .iter()
                .map(|header| (header.method, header.method.index() + inputs)),
        );
        library_declarations.extend(
            self.operators
                .iter()
                .map(|header| (header.method, header.ordinal + inputs)),
        );
        if let Some(header) = &self.comparison {
            library_declarations.extend(
                header
                    .method_ordinals()
                    .map(|(method, ordinal)| (method, ordinal + inputs)),
            );
        }
        let imported_ordinals = self.imported_ordinal_base();
        let mut source_specializations = Vec::new();
        if let Some((first, _, base)) = imported_ordinals {
            let imported = generic_parameters.partition_point(|def| def.index() < first);
            generic_parameters.drain(..imported);
            if self.source_client() {
                let parameters = generic_parameters.len();
                generic_parameters.extend(
                    super::metadata::source_ordinals::variant_namespace_slots(self),
                );
                if generic_parameters.len() != parameters {
                    generic_parameters.sort_unstable();
                }
            }
            self.source_executable_ordinals(
                base,
                &mut library_declarations,
                &mut source_specializations,
            );
        } else if source_program {
            // The resolver's builtin macro slots never belong to the
            // source program's native declaration namespace.
            generic_parameters.extend((1..=linkage::builtin_macro_count(self)).map(DefId::new));
            generic_parameters.sort_unstable();
        }
        library_declarations.sort_unstable_by_key(|&(def, _)| def);
        (
            library_declarations,
            imported_ordinals.map(|(first, base, _)| (first, base)),
            source_specializations,
        )
    }

    fn main_binding(&self) -> Option<DefId> {
        // A test harness's generated entry replaces the crate's own `main`.
        let harness = self
            .names
            .find(super::expansion::HARNESS_MAIN)
            .filter(|&name| {
                self.binding(Key {
                    context: 0,
                    scope: ROOT_SCOPE,
                    name,
                    namespace: Namespace::Value,
                })
                .is_some()
            });
        let name = harness.or_else(|| self.names.find("main"))?;
        let binding = self.binding(Key {
            context: 0,
            scope: ROOT_SCOPE,
            name,
            namespace: Namespace::Value,
        })?;
        (!binding.ambiguous).then_some(binding.def)
    }

    pub(super) fn type_diagnostic(&self, site: Site, message: impl Into<String>) -> ExpansionError {
        let offset = self.modules.file(site.file).span(site.node).start;
        self.project_type_diagnostic(site.file, offset, message)
    }

    /// A fact that checking `site` requires is absent. Name the site, so an
    /// implementation failure in a large crate identifies its trigger.
    #[cold]
    pub(super) fn missing_fact(&self, site: Site, fact: &'static str) -> ExpansionError {
        self.internal_error(Some(site), format!("missing {fact}"))
    }

    /// An implementation failure whose message names its subject, located at
    /// `site` when the subject has local syntax.
    #[cold]
    pub(super) fn internal_error(&self, site: Option<Site>, message: String) -> ExpansionError {
        self.project_error(match site {
            Some(site) => {
                let offset = self.modules.file(site.file).span(site.node).start;
                Error::internal_at(site.file, offset, message)
            }
            None => Error::internal(message),
        })
    }

    fn project_type_diagnostic(
        &self,
        file: FileId,
        offset: Offset,
        message: impl Into<String>,
    ) -> ExpansionError {
        self.project_error(Error::new(file, offset, message))
    }

    fn project_error(&self, error: Error) -> ExpansionError {
        if let Some(expansion) = &self.expansion {
            expansion.diagnostic(self, error, None)
        } else {
            error.into()
        }
    }

    fn check_types(
        &self,
        attributes: Option<attributes::Attributes>,
        mode: TypeMode,
    ) -> Result<(TypedCrate, Option<attributes::Attributes>)> {
        let library = self
            .source_options
            .unwind
            .then(|| linkage::Library::discover(self, false))
            .transpose()?;
        self.check_types_with_library(attributes, mode, library.as_ref(), None, false)
    }

    fn associated_references(
        &self,
        use_associated_types: bool,
    ) -> (HashMap<Site, DefId>, HashMap<Site, (DefId, super::ScopeId)>) {
        let (mut associated_values, mut associated_types) =
            (HashMap::default(), HashMap::default());
        for reference in &self.references {
            if let Target::Associated(def) = reference.target {
                match reference.namespace {
                    Namespace::Value => {
                        associated_values.insert(reference.site, def);
                    }
                    Namespace::Type if use_associated_types => {
                        associated_types.insert(reference.site, (def, reference.scope));
                    }
                    _ => {}
                }
            }
        }
        (associated_values, associated_types)
    }

    fn check_types_with_library(
        &self,
        attributes: Option<attributes::Attributes>,
        mode: TypeMode,
        library: Option<&linkage::Library>,
        warnings: Option<&mut Vec<Warning>>,
        metadata_self_check: bool,
    ) -> Result<(TypedCrate, Option<attributes::Attributes>)> {
        let root_node = self.expanded_root_node()?;
        let features = self.crate_features(root_node);
        let aggregate_const = features.aggregate_const;
        let inspecting_source = matches!(mode, TypeMode::Constants { source_core: true });
        let type_table = mode == TypeMode::Types;
        let inspect_type_contracts = (type_table || mode == TypeMode::Loans)
            && (self.atomic_ordering.is_some()
                || self.syntax_features.trait_objects
                || self.definitions.locals().any(|(_, def)| {
                    def.site.is_some()
                        && matches!(def.kind, super::Kind::Trait | super::Kind::SelfType)
                }));
        let inspect_traits = inspecting_source
            || inspect_type_contracts
            || matches!(
                mode,
                TypeMode::Semantics(SemanticView::Trait | SemanticView::Generic)
            );
        let use_associated_types =
            matches!(mode, TypeMode::LowIr | TypeMode::Constants { .. }) || inspect_traits;
        let (associated_values, associated_types) =
            self.associated_references(use_associated_types);
        // The public type listing and the library must check the same bodies
        // accepted by lowering, including closures and generic aggregates.
        // Constructing the IR still belongs to the lowering request.
        let for_lowir = matches!(
            mode,
            TypeMode::Types | TypeMode::LowIr | TypeMode::Constants { .. }
        );
        let mut checker = Checker {
            graph: self,
            features,
            listing: TypeListing {
                types: type_table,
                // Declaration-only listings expose the written Fn tuple,
                // binder and Output equation. A crate with value definitions
                // needs the same callable representation as body lowering.
                callable_bounds: type_table
                    && !self.source_provider()
                    && !self.definitions.locals().any(|(_, def)| {
                        def.site.is_some()
                            && matches!(
                                def.kind,
                                super::Kind::Function | super::Kind::Const | super::Kind::Static
                            )
                    }),
                semantics: inspecting_source
                    || inspect_type_contracts
                    || matches!(mode, TypeMode::Semantics(_)),
            },
            flow: FlowChecks {
                patterns: mode == TypeMode::Patterns,
                regions: type_table
                || matches!(
                    mode,
                    TypeMode::Regions
                        | TypeMode::Loans
                        | TypeMode::LowIr
                        | TypeMode::Constants { .. }
                        | TypeMode::Semantics(_)
                )
                // Prelude enums need their type parameter slots even
                // when a field is the only use in the body IR view.
                || matches!(mode, TypeMode::Bodies | TypeMode::Patterns)
                    && (self.external_option.is_some() || self.external_result.is_some())
                || mode == TypeMode::Patterns
                    && self.modules.files.iter().any(|file| {
                            use crate::syntax::items::GenericKind;
                            file.arena
                                .items
                                .generics
                                .iter()
                                .any(|generic| !matches!(generic.kind, GenericKind::Lifetime))
                        }),
                // Use the same reference operations and coercions in the type
                // listing as in lowering. Loan verification still runs on IR.
                loans: for_lowir || mode == TypeMode::Loans,
            },
            status: DeclarationStatus::default(),
            requests: CheckRequests {
                bodies: attributes.is_some() || mode == TypeMode::Layouts,
                metadata_self_check,
                type_names: self
                    .source_intrinsics
                    .iter()
                    .any(|&(_, op)| op == super::source_bindings::SourceIntrinsic::TypeName),
            },
            constants: ConstChecks {
                calls: for_lowir,
                inspect: matches!(mode, TypeMode::Constants { .. }),
            },
            root_node,
            library,
            equality: equality::Equality::default(),
            accessible_types: crate::fasthash::HashSet::default(),
            field_names: HashMap::default(),
            object_reflection: None,
            for_lowir,
            constant_language: (self.has_source_sysroot()
                || aggregate_const
                || matches!(mode, TypeMode::Constants { source_core: true }))
            .then(|| Box::new(self.constant_language())),
            inspect_traits,
            inspect_generics: inspecting_source
                || mode == TypeMode::Semantics(SemanticView::Generic),
            attributes,
            associated_type_depth: 0,
            ungated_wide_type: None,
            body_binders: HashMap::default(),
            body_regions: BodyRegions::default(),
            opaque_readiness: None,
            erased_binder_sites: None,
            future_markers: Vec::new(),
            explicit_destructors: crate::fasthash::HashSet::default(),
            generics: declarations::Generics::default(),
            applications: aggregates::ApplicationWork::default(),
            storage_properties: None,
            pending_fields: None,
            const_queries: None,
            metadata_work: None,
            const_facts: constants::ConstantFacts::default(),
            dead_places: dead_places::DeadPlaces::default(),
            transmute_uses: None,
            source_copy_next: None,
            caller_intrinsic: self.caller_location_intrinsic(),
            source_operator_methods: None,
            typed: self.new_typed_crate(mode, inspecting_source),
            references: self
                .references
                .iter()
                .filter_map(|reference| match reference.target {
                    Target::SelfConstructor(def) => Some((reference.site, def)),
                    Target::Def(def)
                        if matches!(
                            reference.namespace,
                            Namespace::Value
                                | Namespace::Type
                                | Namespace::Lifetime
                                | Namespace::Label
                        ) =>
                    {
                        Some((reference.site, def))
                    }
                    _ => None,
                })
                .collect(),
            associated_values,
            associated_types,
            inherent: declarations::receivers::InherentMethods::default(),
            trait_visibility: declarations::trait_visibility::TraitVisibility::default(),
            trait_probe: None,
            header_readiness: None,
            early_inherent: None,
            bindings: self
                .definitions
                .iter()
                .enumerate()
                .filter_map(|(index, def)| {
                    matches!(
                        def.kind,
                        super::Kind::Local
                            | super::Kind::Parameter
                            | super::Kind::Label
                            | super::Kind::GeneratorBlock
                            | super::Kind::AsyncBlock
                            | super::Kind::Generic
                    )
                    .then_some(def.site.map(|site| (site, DefId::new(index))))
                    .flatten()
                })
                .collect(),
        };
        checker.typed.types.portable_objects = checker.for_lowir
            && (self.metadata.is_some() || library.is_some_and(|library| library.publish_metadata));
        if self.source_options.arithmetic == super::Arithmetic::Wrapping {
            checker.typed.inherit_overflow_checks = checker
                .attributes
                .as_ref()
                .and_then(|attributes| attributes.inherit_overflow_checks.clone());
        }
        if metadata_self_check {
            checker.import_metadata()?;
            checker.verify_metadata()?;
            return Ok((checker.typed, None));
        }
        if let Some(attributes) = &mut checker.attributes {
            checker.typed.move_diagnostics = attributes.move_diagnostics.take();
        }
        let outcome = checker.complete_crate_types(mode);
        if let Some(warnings) = warnings
            && let Some(attributes) = &mut checker.attributes
        {
            *warnings = std::mem::take(&mut attributes.warnings);
        }
        outcome?;
        if library.is_some_and(|library| library.publish_metadata) {
            checker.typed.export_generics = checker.generics.export_generics();
        }
        Ok((checker.typed, checker.attributes))
    }

    fn new_typed_crate(&self, mode: TypeMode, inspecting_source: bool) -> TypedCrate {
        TypedCrate {
            move_diagnostics: None,
            inspected_receivers: Vec::new(),
            loan_profile: matches!(
                mode,
                TypeMode::Loans | TypeMode::LowIr | TypeMode::Constants { .. }
            ),
            associated: declarations::receivers::Inventory::default(),
            traits: declarations::traits::TraitTable::default(),
            trait_aliases: None,
            normalized_nodes: None,
            normalized_definitions: None,
            opaque_returns: None,
            types: Types::default(),
            aggregates: aggregates::Aggregates::new(
                self.role(super::source_bindings::Role::UnsafeCell),
                self.role(super::source_bindings::Role::OwnedBox),
                self.role(super::source_bindings::Role::PhantomData),
            ),
            layout_order: Vec::new(),
            definitions: vec![None; self.definitions.len()],
            facts: self
                .modules
                .files
                .iter()
                .map(|file| vec![None; file.arena.len()])
                .collect(),
            links: Vec::new(),
            imported_links: Vec::new(),
            fact_count: 0,
            scalars: Vec::new(),
            imported_scalars: Vec::new(),
            operations: Vec::new(),
            for_calls: Vec::new(),
            await_plans: Vec::new(),
            await_variants: None,
            await_conversion_checked: false,
            async_functions: None,
            async_closures: None,
            imported_async_closure_frames: None,
            future_outputs: None,
            future_drops: None,
            generator_contract: None,
            coroutine_variants: None,
            resumable_environments: None,
            resumable_templates: None,
            generator_bodies: None,
            frames_prepared: false,
            deref_steps: Vec::new(),
            unsize_paths: None,
            adjustments: Vec::new(),
            autoderefs: HashMap::default(),
            functions: Vec::new(),
            naked_assembly: None,
            inline_assembly: self
                .expansion
                .as_ref()
                .map_or_else(Vec::new, |expanded| expanded.inline_assembly.clone()),
            closures: Vec::new(),
            closure_count: 0,
            closure_signature_owners: None,
            closure_contract_owners: None,
            closure_mentions: None,
            closure_environments: None,
            closure_lexical_owners: None,
            named_closures: None,
            imported_closure_kinds: None,
            pending_closure_kinds: None,
            mutable_callbacks: None,
            bound_call_receivers: None,
            generated_bound_calls: None,
            opaque_call_adapters: None,
            templates: HashMap::default(),
            body_features: BodyFeatures::default(),
            instances: None,
            captured_cfgs: None,
            template_type_count: 0,
            checked_const_argument_bodies: 0,
            generic_parameters: Vec::new(),
            initializers: Vec::new(),
            parameters: Vec::new(),
            body_facts: Vec::new(),
            transfer_bodies: Vec::new(),
            regions: Vec::new(),
            contracts: regions::Declarations::default(),
            imported_constants: HashMap::default(),
            imported_value_graphs: HashMap::default(),
            imported_statics: HashMap::default(),
            imported_symbols: HashMap::default(),
            imported_foreign_unwind: None,
            imported_specialization_names: HashMap::default(),
            caller_tracking: None,
            inherit_overflow_checks: None,
            wrapping_bodies: None,
            target_features: None,
            caller_layout: None,
            const_methods: None,
            const_closures: None,
            export_generics: None,
            metadata_plan: None,
            imported_bodies: HashMap::default(),
            imported_inline: None,
            imported_body_storage: 0,
            imported_const_functions: crate::fasthash::HashSet::default(),
            data: None,
            argument_values: None,
            constant_publication: None,
            inline_constants: None,
            layout_offsets: None,
            reflected_tables: OnDemand::default(),
            metadata_promotions: OnDemand::default(),
            source_constant_ids: inspecting_source.then(|| {
                self.definitions
                    .iter()
                    .enumerate()
                    .filter(|&(_, def)| {
                        matches!(def.kind, super::Kind::BuiltinMacro | super::Kind::Generic)
                    })
                    .map(|(index, _)| DefId::new(index))
                    .collect()
            }),
            patterns: patterns::Patterns::default(),
        }
    }

    fn constant_language(&self) -> ConstantLanguage {
        use super::source_bindings::{Role, string_value};
        use crate::syntax::configuration::NameAttribute;

        if self.has_source_sysroot() {
            return ConstantLanguage {
                parameter: self.role(Role::ConstParamTy),
                pointee_sized: self.role(Role::PointeeSized),
                meta_sized: self.role(Role::MetaSized),
                sized: self.role(Role::Sized),
                destruct: self.role(Role::Destruct),
            };
        }
        let sites: HashMap<_, _> = self
            .modules
            .files
            .iter()
            .enumerate()
            .flat_map(|(index, file)| {
                file.configuration
                    .name_attributes
                    .iter()
                    .filter_map(move |&(node, attr)| {
                        let NameAttribute::SourceLanguage { start, end, .. } = attr else {
                            return None;
                        };
                        if end != start + 1 {
                            return None;
                        }
                        let node = file.unwrap(node)?;
                        let role = match string_value(file, start)?.as_ref() {
                            "const_param_ty" => Role::ConstParamTy,
                            "sized" => Role::Sized,
                            "pointee_sized" => Role::PointeeSized,
                            "meta_sized" => Role::MetaSized,
                            _ => return None,
                        };
                        Some((
                            Site {
                                file: FileId::new(index),
                                node,
                            },
                            role,
                        ))
                    })
            })
            .collect();
        let mut language = ConstantLanguage::default();
        for (index, definition) in self.definitions.locals() {
            if definition.kind == super::Kind::Trait
                && let Some(item) = definition.site.and_then(|site| sites.get(&site))
            {
                let slot = match item {
                    Role::ConstParamTy => &mut language.parameter,
                    Role::PointeeSized => &mut language.pointee_sized,
                    Role::MetaSized => &mut language.meta_sized,
                    Role::Sized => &mut language.sized,
                    _ => unreachable!(),
                };
                slot.get_or_insert(DefId::new(index));
            }
        }
        language
    }

    fn expanded_root_node(&self) -> FactResult<NodeId> {
        self.modules
            .files
            .first()
            .and_then(|file| file.expansion.as_ref())
            .map(|expansion| expansion.root)
            .ok_or(Missing("expanded crate root"))
    }

    fn crate_features(&self, root_node: NodeId) -> CrateFeatures {
        let root = &self.modules.files[0];
        let mut features = CrateFeatures::default();
        if root.configuration.is_active(root_node) {
            for &(owner, attr) in &root.configuration.name_attributes {
                if owner == root_node
                    && let crate::syntax::configuration::NameAttribute::CrateFeatures {
                        wide_float,
                        rustc_attrs,
                        inherent_associated_types,
                        auto_traits,
                        trait_alias,
                        aggregate_const,
                        callable_abis,
                        ..
                    } = attr
                {
                    features.wide_float |= wide_float;
                    features.rustc_attrs |= rustc_attrs;
                    features.traits.inherent_associated_types |= inherent_associated_types;
                    features.traits.auto_traits |= auto_traits;
                    features.traits.trait_alias |= trait_alias;
                    features.aggregate_const |= aggregate_const;
                    features.callable_abis |= callable_abis;
                }
            }
        }
        features
    }
}

impl TypedCrate {
    fn can_eval_function(&self, graph: &Graph, def: DefId, source: Site) -> bool {
        self.const_methods
            .as_ref()
            .is_some_and(|methods| methods.contains(&def))
            || self.is_const_closure(def)
            || graph.can_eval_function(def, source)
    }

    fn is_const_closure(&self, def: DefId) -> bool {
        self.const_closures
            .as_ref()
            .is_some_and(|closures| closures.contains_key(&def))
    }

    fn const_call_scope(&self, def: DefId) -> Option<DefId> {
        self.const_closures
            .as_deref()
            .and_then(|closures| closures.get(&def).copied())
            .unwrap_or(Some(def))
    }

    fn closure_body(&self, def: DefId) -> Option<&Function> {
        let id = ClosureId::from_symbol(def, self.closure_count)?;
        self.closures.get(id.0 as usize)
    }

    fn function_body(&self, def: DefId) -> Option<&Function> {
        if def.index() >= ClosureId::FIRST_SYMBOL {
            return self.closure_body(def);
        }
        let index = self
            .functions
            .binary_search_by_key(&def, |function| function.def)
            .ok()?;
        Some(&self.functions[index])
    }

    fn executable_main(&self, graph: &Graph, main: Option<DefId>) -> Result<(DefId, TypeId, Site)> {
        use store::{NEVER, Shape, UNIT};

        let Some((def, signature, source)) = main.and_then(|def| {
            let ty = self.definitions[def.index()]?;
            let Shape::Item(_, signature, ..) = self.types.get(ty) else {
                return None;
            };
            let definition = graph.def(def);
            (definition.kind == super::Kind::Function
                && (self.function_body(def).is_some() || self.imported_symbols.contains_key(&def)))
            .then_some((def, signature, definition.site))
        }) else {
            return Err(graph.project_type_diagnostic(
                FileId::new(0),
                0,
                "an executable requires a root main function",
            ));
        };
        let Shape::Function {
            binders,
            parameters,
            result,
            unsafe_,
            abi,
            variadic,
        } = self.types.get(signature)
        else {
            unreachable!()
        };
        let error = |message| {
            source.map_or_else(
                || graph.project_type_diagnostic(FileId::new(0), 0, message),
                |source| graph.type_diagnostic(source, message),
            )
        };
        if self.tracks_caller(def) {
            return Err(error("main cannot use track_caller"));
        }
        let standard_entry = graph.start_role().is_some();
        if self
            .templates
            .get(&def)
            .is_some_and(|template| !standard_entry || template.has_parameters())
        {
            return Err(error("main cannot have type or const parameters"));
        }
        if standard_entry
            && let Some(site) = source
            && let Syntax::Item(item, _) = graph.modules.file(site.file).arena.node(site.node).kind
            && !graph.modules.file(site.file).arena.items.records[item.0 as usize]
                .where_clause
                .is_empty()
        {
            return Err(error("main cannot have a where clause"));
        }
        if unsafe_
            || variadic
            || abi != store::Abi::Rust
            || binders != 0
            || !self.types.lists.get(parameters).is_empty()
            || !standard_entry && !matches!(result, UNIT | NEVER)
        {
            let message = if standard_entry {
                "main must be a safe, parameterless Rust function"
            } else {
                "main must be safe, parameterless and return () or !"
            };
            return Err(error(message));
        }
        let source = if let Some(site) = source {
            site
        } else {
            Site {
                file: FileId::new(0),
                node: graph.modules.files[0]
                    .expansion
                    .as_ref()
                    .ok_or(Missing("expanded root module"))?
                    .root,
            }
        };
        Ok((def, result, source))
    }
}

impl Site {
    fn child(self, node: NodeId) -> Self {
        Self { node, ..self }
    }
}

impl Checker<'_> {
    fn inspect_source_types(&self) -> bool {
        self.listing.types && self.graph.source_provider()
    }

    fn inspect_source_resumables(&self) -> bool {
        use super::source_bindings::Role;
        self.inspect_source_types()
            && [Role::FuturePoll, Role::CoroutineResume]
                .into_iter()
                .any(|role| self.graph.role(role).is_some())
    }

    fn complete_crate_types(&mut self, mode: TypeMode) -> Result<()> {
        self.collect_target_features()?;
        self.import_metadata()?;
        self.collect_intrinsic_imports();
        let mut constructors = Vec::new();
        let drop_impls = self.declarations(&mut constructors)?;
        self.validate_legacy_frames()?;
        if self.flow.regions {
            self.complete_nominal_regions()?;
            self.apply_field_equalities()?;
        }
        drop_impls.complete(self)?;
        let applications = self.prepare_application_range(self.listing.semantics)?;
        self.complete_aggregate_properties(
            matches!(
                mode,
                TypeMode::LowIr | TypeMode::Constants { .. } | TypeMode::Layouts
            ),
            true,
        )?;
        self.check_foreign_simd_signatures()?;
        self.applications
            .properties(self.graph, &mut self.typed, &self.generics, applications)?;
        self.status.aggregate_properties_ready = true;
        // Trait contracts can consume the capabilities of lifetime-only
        // nominals whose storage becomes concrete after projection.
        self.prepare_projected_fields(matches!(
            mode,
            TypeMode::LowIr | TypeMode::Constants { .. } | TypeMode::Layouts
        ))?;
        self.validate_completed_sizes()?;
        self.complete_caller_location()?;
        self.validate_early_const_arguments()?;
        self.validate_const_parameter_markers()?;
        self.validate_default_capabilities()?;
        self.validate_closed_capabilities()?;
        self.complete_opaque_outlives()?;
        self.validate_call_result_bounds(true)?;
        if self.inspect_source_resumables() || self.inspect_legacy_receivers() {
            aggregates::AggregateDeclarations::finish_constructors(
                self,
                std::mem::take(&mut constructors),
            )?;
            self.check_source_resumable_receivers()?;
        }
        let mut quantified_supertraits = Vec::new();
        let callable_receiver_methods = self.validate_trait_headers(&mut quantified_supertraits)?;
        self.validate_source_value_operators()?;
        self.typed.inherit_caller_tracking();
        if self.typed.traits.constants.is_some() {
            let mut formation = declarations::traits::constants::ConstantFormation::default();
            formation.check(self)?;
            formation.conformance(self)?;
        }
        self.validate_closed_projections()?;
        self.validate_scoped_projections()?;
        self.validate_inherent_type_definitions()?;
        self.validate_deferred_inherent_overlaps()?;
        if let Some(attributes) = &mut self.attributes {
            attributes.inherit_trait_marks(self.graph, &self.typed.traits);
        }
        self.validate_closed_traits()?;
        if self.listing.types || self.typed.traits.results.is_some() {
            self.check_transparent_declarations()?;
        }
        {
            let mut field_witness_ends = HashMap::default();
            self.check_nominal_field_traits(&mut field_witness_ends)?;
            self.validate_default_traits(&field_witness_ends)?;
        }
        self.validate_trait_applications()?;
        for clause in quantified_supertraits {
            self.typed.intern_quantified(clause);
        }
        aggregates::AggregateDeclarations::finish_constructors(self, constructors)?;
        self.validate_call_result_bounds(false)?;
        self.validate_callable_receiver_methods(callable_receiver_methods)?;
        self.trait_visibility = declarations::trait_visibility::TraitVisibility::collect(self);
        self.check_static_field_bounds()?;
        self.check_signature_nominals()?;
        self.check_alias_storage_arguments()?;
        drop_impls.validate_trait_coverage(self)?;
        self.check_equality_derives()?;
        self.record_private_nominals();
        self.check_public_type_stability()?;
        if let Some(attributes) = &mut self.attributes {
            attributes.public_items(self.graph, &self.typed)?;
        }
        self.lint_multiple_supertrait_upcastable()?;
        self.check_self_constructor_captures()?;
        if self
            .graph
            .role(crate::names::source_bindings::Role::Copy)
            .is_some()
        {
            self.source_copy_next = Some(0);
            self.publish_source_copy()?;
            if self.for_lowir {
                self.validate_union_fields()?;
            }
        }
        self.start_auto_trait_cache();
        self.check_shared_statics()?;
        if self.constants.inspect && self.typed.traits.constants.is_some() {
            self.typed.constant_publication = Some(Box::new(
                constants::publication::Arguments::declarations(&self.typed, self.graph),
            ));
        }
        self.bodies()?;
        if let Some(attributes) = &mut self.attributes {
            attributes.dead_code(self.graph, &self.typed, self.library)?;
        }
        if self.inspect_source_types() {
            self.typed
                .inspected_receivers
                .sort_unstable_by_key(|row| site_key(row.0));
        }
        if let Some(attributes) = &mut self.attributes {
            attributes.complete_expectations(self.graph)?;
        }
        self.check_opaque_template_cycles()?;
        self.release_auto_trait_cache();
        self.typed.traits.inferred_impl_parameters = None;
        if self.inspect_traits {
            if let Some(results) = &mut self.typed.traits.results {
                results.release_normalization_work();
            }
        } else if let Some(mut results) = self.typed.traits.results.take()
            && let Some(plan) = &mut self.typed.metadata_plan
        {
            plan.retain_result_records(&mut results);
        }
        if self.listing.semantics {
            self.retain_semantic_parameters()?;
        }
        if let Some(site) = self.ungated_wide_type {
            return Err(self.error(site, declarations::WIDE_FLOAT));
        }
        Ok(())
    }

    fn syntax(&self, site: Site) -> Syntax {
        self.graph.syntax(site)
    }

    fn span(&self, site: Site) -> Span {
        self.graph.modules.file(site.file).span(site.node)
    }

    fn site_contains(&self, outer: Site, inner: Site) -> bool {
        if outer.file != inner.file {
            return false;
        }
        let (outer, inner) = (self.span(outer), self.span(inner));
        outer.start <= inner.start && inner.end <= outer.end
    }

    fn name(&self, site: Site) -> &str {
        let file = self.graph.modules.file(site.file);
        self.graph.names.get(file.name(site.node))
    }

    fn children(
        &self,
        site: Site,
        list: Children,
    ) -> impl ExactSizeIterator<Item = Site> + DoubleEndedIterator + '_ {
        self.graph
            .modules
            .file(site.file)
            .arena
            .children(list)
            .map(move |node| site.child(node))
    }

    fn active(&self, site: Site) -> bool {
        let file = self.graph.modules.file(site.file);
        file.configuration.is_active_syntax(&file.arena, site.node)
    }

    /// Consult the producer only after ordinary value selection failed.
    fn unresolved_value(&self, site: Site, fallback: &'static str) -> ExpansionError {
        if let Some(&owner) = self.associated_values.get(&site)
            && let Some(metadata) = &self.graph.metadata
            && let Syntax::Path(_, segments) = self.syntax(site)
            && let Some(member) = self.children(site, segments).next_back()
            && matches!(self.syntax(member), Syntax::Name)
            && let Some(ty) = self.typed.definitions[owner.index()]
            && let store::Shape::Aggregate(head, ..) = self.typed.types.get(ty)
            && metadata.hidden_constant(head, self.name(member))
        {
            return self.error(site, "inherent method is private");
        }
        self.error(site, fallback)
    }

    fn error(&self, site: Site, message: impl Into<String>) -> ExpansionError {
        self.error_at(site, self.span(site).start, message)
    }

    fn missing(&self, site: Site, fact: &'static str) -> ExpansionError {
        self.graph.missing_fact(site, fact)
    }

    fn error_at(&self, site: Site, offset: Offset, message: impl Into<String>) -> ExpansionError {
        self.graph
            .project_type_diagnostic(site.file, offset, message)
    }

    fn literal<T>(
        &self,
        site: Site,
        id: u32,
        f: impl FnOnce(&crate::literal::Literal<'_>) -> T,
    ) -> T {
        let file = self.graph.modules.file(site.file);
        file.arena.literals.with(&file.source, id, f)
    }

    fn record(&mut self, site: Site, ty: TypeId, binding: Option<DefId>) {
        self.typed.record(site, ty);
        if let Some(binding) = binding {
            self.typed.links.push((site, NodeLink::Binding(binding)));
        }
    }
}

impl TypedCrate {
    fn fact_offsets(&self) -> FactResult<FactOffsets> {
        FactOffsets::checked(
            self.links.len(),
            self.scalars.len(),
            self.operations.len(),
            self.adjustments.len(),
        )
    }

    fn push_primitive_scalar(&mut self, site: Site, ty: TypeId, bits: [u8; 16]) -> FactResult<u32> {
        let kind = ScalarKind::of_type(&self.types, ty).ok_or(Missing("primitive scalar type"))?;
        let index = output_index(self.scalars.len())?;
        self.scalars.push(Scalar { site, kind, bits });
        Ok(index)
    }

    fn record(&mut self, site: Site, ty: TypeId) {
        let slot = &mut self.facts[site.file.index()][site.node.index()];
        self.fact_count += usize::from(slot.replace(ty).is_none());
    }
}

fn site_key(site: Site) -> (usize, usize) {
    (site.file.index(), site.node.index())
}

#[cfg(test)]
mod handle_tests {
    use super::table_slot;

    #[test]
    fn nonzero_table_slots_check_the_upper_boundary() {
        assert!(table_slot(0).is_ok_and(|slot| slot.get() == 1));
        assert!(table_slot(u32::MAX - 1).is_ok_and(|slot| slot.get() == u32::MAX));
        assert!(table_slot(u32::MAX).is_err_and(|error| error.is_internal()));
    }
}
