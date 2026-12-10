//! Declaration and node facts shared by type checking and later body construction.
pub use super::bodies::SourceCallUse;
pub use super::safety::Work as SafetyWork;
use crate::{
    lex::token::Punctuation,
    literal::value::FloatBits,
    resolve::{
        expansion::Report,
        model::{DefId, DefKind, Namespace, Target},
        package::Error,
        unit::NodeKey,
    },
    syntax::ast::{Kind, List, NodeId, Unary},
    types::{RegionId, Store, TypeId},
};
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Scalar {
    Integer(u128),
    Float(FloatBits),
    Boolean(bool),
    Character(char),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cast {
    FunctionPointer,
    Pointer,
    PointerThin,
    PointerToInteger,
    IntegerToPointer,
    IntegerToInteger,
    IntegerToFloat,
    FloatToInteger,
    FloatToFloat,
    BoolToInteger,
    CharToInteger,
    U8ToChar,
    Identity,
    EnumToInteger,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operation {
    /// Actual final ellipsis binding; declaration data alone cannot initialize it.
    Variadic,
    Borrow,
    Address,
    AddressDereference,
    PointerAddress {
        operand: NodeId,
    },
    Dereference,
    IndexSlice,
    IndexSubslice(SubsliceWindowId),
    Construct {
        variant: super::members::VariantId,
    },
    FieldInit {
        field: super::members::FieldId,
    },
    Field {
        field: super::members::Selection,
        plan: Option<super::bodies::ProtocolPlanId>,
    },
    MethodReceiver {
        plan: super::bodies::ProtocolPlanId,
    },
    Index {
        length: u64,
    },
    IndexParameter {
        length: crate::types::arguments::ConstId,
    },
    AssignPlace {
        operator: Option<Punctuation>,
        left: TypeId,
        right: TypeId,
    },
    /// `assignee = value` with a tuple, array or `_` assignee: the value is
    /// stored to each place leaf from left to right (`crate::syntax::assignee`).
    Destructure,
    /// A break or continue target is in the same source unit as the transfer.
    Transfer {
        target: NodeId,
        continuing: bool,
    },
    Unary {
        operator: Unary,
        operand: TypeId,
        literal: bool,
    },
    Binary {
        operator: Punctuation,
        left: TypeId,
        right: TypeId,
    },
    Cast {
        kind: Cast,
        source: TypeId,
        target: TypeId,
    },
    /// The operand's checked nominal unsizing already produces this target.
    CoercionCast {
        source: TypeId,
        target: TypeId,
    },
    Assign {
        target: DefId,
        operator: Option<Punctuation>,
        left: TypeId,
        right: TypeId,
    },
    Try {
        plan: super::bodies::ProtocolPlanId,
    },
    Await {
        plan: super::bodies::ProtocolPlanId,
    },
    Iteration {
        plan: super::bodies::ProtocolPlanId,
    },
    OffsetOf {
        plan: super::bodies::OffsetPlanId,
    },
    Call {
        signature: TypeId,
        source_use: Option<SourceCallUse>,
    },
}
/// Index into the cold table of checked literal array windows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SubsliceWindowId(u32);

#[derive(Default)]
struct SubsliceWindows(Vec<(u64, u64)>);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AdjustmentKind {
    Never,
    FunctionPointer,
    ArrayToSlice,
    Unsize,
    Reborrow,
    /// Exclusive borrowing copies a checked wrapper without granting ordinary `Copy`.
    GenericReborrow,
    /// A real `CoerceShared` implementation retains a shared loan of the source.
    CoerceShared,
    Pointer,
    PointerReborrow,
    /// The same type shape, with a directed lifetime relation retained separately.
    Equality,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Adjustment {
    pub kind: AdjustmentKind,
    pub target: TypeId,
}
/// Selected built-in reference conversion; kept sparse outside ordinary node facts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReferenceConversion {
    pub dereferences: u32,
    pub unsize: bool,
    pub two_phase: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReferenceAdjustment {
    pub conversion: ReferenceConversion,
    pub borrow: TypeId,
    /// Actual source dereference calls precede the final built-in reborrow.
    pub plan: Option<super::bodies::ProtocolPlanId>,
}
#[derive(Clone, Copy, Default)]
pub struct NodeFacts {
    pub ty: Option<TypeId>,
    pub scalar: Option<Scalar>,
    pub operation: Option<Operation>,
    pub adjustment: Option<Adjustment>,
    pub reference: Option<Target>,
    pub binding: Option<DefId>,
}
#[derive(Clone, Copy)]
pub struct Function {
    pub definition: DefId,
    pub node: NodeKey,
    pub signature: TypeId,
    pub parameters: List,
    pub body: Option<NodeKey>,
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum InitializerKind {
    Const,
    Static { mutable: bool },
}
#[derive(Clone, Copy)]
pub struct Initializer {
    pub(super) typing: InitializerTyping,
    pub(super) body: NodeKey,
    pub definition: DefId,
    pub node: NodeKey,
    pub value: NodeKey,
    pub ty: TypeId,
    pub kind: InitializerKind,
}
#[derive(Clone, Copy)]
pub(super) enum InitializerTyping {
    Unseen,
    Active,
    Complete,
}
impl Initializer {
    /// Semantic fact ownership is separate from the syntax root evaluated by this initializer.
    #[must_use]
    pub const fn semantic_source(&self) -> NodeKey {
        self.body
    }

    pub(crate) fn type_checked(&self) -> bool {
        matches!(self.typing, InitializerTyping::Complete)
    }
}
/// The statics whose accesses differ from shared immutable storage. Checked
/// bodies and their instances share one copy with their declarations.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StaticPermissions {
    /// `static mut` items: an access needs unsafe, and constant evaluation
    /// never reads them.
    pub mutable: crate::support::hash::HashSet<DefId>,
    /// `#[thread_local]` statics: one instance per thread, never accessed
    /// during constant evaluation and never borrowed beyond the borrowing
    /// function (rustc's E0625 and E0712).
    pub thread_local: crate::support::hash::HashSet<DefId>,
}
impl StaticPermissions {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.mutable.is_empty() && self.thread_local.is_empty()
    }
}
#[derive(Clone, Copy)]
pub struct RegionEquality {
    pub body: NodeKey,
    pub left: RegionId,
    pub right: RegionId,
}
#[derive(Clone, Copy)]
pub struct Outlives {
    pub body: NodeKey,
    pub source: NodeKey,
    pub longer: RegionId,
    pub shorter: RegionId,
}
/// Shared proof scopes keep diagnostic origins separate from lifetime authority.
#[derive(Clone)]
pub struct LifetimeProof {
    pub source: NodeKey,
    pub sources: Vec<NodeKey>,
    pub proof: crate::types::lifetime_proof::Obligations,
}
impl LifetimeProof {
    #[must_use]
    pub fn new(source: NodeKey, proof: crate::types::lifetime_proof::Obligations) -> Self {
        Self {
            source,
            sources: Vec::new(),
            proof,
        }
    }
}
pub struct QuantifiedProof {
    pub body: NodeKey,
    pub evidence: LifetimeProof,
}
#[derive(Clone, Copy)]
pub struct TypeOutlives {
    pub body: NodeKey,
    pub source: NodeKey,
    pub ty: TypeId,
    pub shorter: RegionId,
}
/// A selected conversion awaiting variance-aware region checking. Keep all
/// coercion sites: one syntax node can constrain several inferred targets.
#[derive(Clone, Copy)]
pub struct Coercion {
    pub body: NodeKey,
    pub source: NodeKey,
    pub actual: TypeId,
    pub expected: TypeId,
    pub kind: AdjustmentKind,
    pub reference: Option<ReferenceConversion>,
}
/// Types used in a body must satisfy their well-formedness bounds. Function
/// inputs/outputs supply assumptions; local types never add assumptions.
#[derive(Clone, Copy)]
pub struct WellFormed {
    pub body: NodeKey,
    pub source: NodeKey,
    pub ty: TypeId,
}
/// Declaration elaboration resolves binders even when a local type has holes.
/// Only the unresolved shape is completed by the owning body's inference graph.
#[derive(Clone, Copy)]
pub enum PartialAnnotation {
    Hole,
    Shape,
    Reference(RegionId),
    Function { bound_regions: u32 },
}
#[derive(Clone, Copy)]
pub enum BodyRegionOrigin {
    QuantifiedProof,
    Annotation,
    Inference,
    ItemArgument,
    CallArgument,
    UniversalAlias,
    ExpressionBorrow,
    PatternBorrow,
    PatternInput,
}
/// Existential region identity `1 + ordinal` within the numbering unit of its
/// body (see [`super::body_regions`]); these are obligations, not proofs.
#[derive(Clone, Copy)]
pub struct BodyRegion {
    pub body: NodeKey,
    pub source: NodeKey,
    pub origin: BodyRegionOrigin,
}
/// Deferred builtin uses retain their source and exact caller environment until
/// the body's lifetime graph can establish identity of inferred arguments.
#[derive(Clone)]
pub struct SourceCopyRequirements {
    /// Unpaid identity only; None is genuine catalog absence, not pending
    /// validation or bootstrap mode. Decisions require completed role/proof data.
    pub(crate) declaration: Option<crate::resolve::model::DefId>,
    pub(crate) goals: Vec<crate::types::parameters::predicates::Predicate>,
}
#[derive(Clone)]
pub struct BuiltinRequirements {
    pub(crate) environment:
        Option<std::sync::Arc<crate::types::parameters::environment::Environment>>,
    pub(crate) predicates: Vec<(NodeKey, crate::types::parameters::predicates::Predicate)>,
    pub(crate) source_copy: Option<std::sync::Arc<SourceCopyRequirements>>,
}
#[derive(Clone, Copy)]
pub struct ReferenceAlignment {
    pub source: NodeKey,
    pub ty: TypeId,
    pub packed: u32,
    pub guard: bool,
}
/// Work observations are not language facts and are never part of a text oracle.
#[derive(Default)]
pub struct BodyWork {
    /// Actual successful function CFG constructions, before specialization copies.
    pub cfg_functions: std::cell::Cell<usize>,
    /// Actual anonymous CFG constructions, including demanded inline bodies.
    pub cfg_expressions: std::cell::Cell<usize>,
    pub cfg_inline_expressions: std::cell::Cell<usize>,
    /// Exact one-time wrapper visits retained as Binary operand source facts.
    pub cfg_operand_visits: std::cell::Cell<usize>,
    /// Actual typed unsizing DAG inputs and reuse, separate from eligibility queries.
    pub unsizing_inputs: usize,
    pub unsizing_fields: usize,
    pub inference_steps: usize,
    /// Completed canonical inference and selection work, including suspended searches.
    pub canonical_steps: usize,
    /// Actual ordinary trait goal attempts, including resumed retained candidates.
    pub trait_selections: usize,
    /// Field storage preparation uses its own cursor after consuming inference.
    pub storage_waits: usize,
    pub storage_definition_waits: usize,
    pub storage_selections: usize,
    pub storage_steps: usize,
    /// Exact definition dependencies yielded by owned body projection queries.
    pub projection_waits: usize,
    /// Cursor resolver requests and isolated partial-input selection attempts.
    pub projection_selections: usize,
    /// Type-fold work reported by owned body normalization cursors.
    pub projection_steps: usize,
    pub steps: usize,
    pub suspensions: usize,
    pub suspended_slots: usize,
    pub peak_suspended_slots: usize,
}
/// Actual dispatch operations, excluding selection elsewhere in the frontend.
/// These observations are never serialized into course text oracles.
#[derive(Default)]
pub struct DispatchWork {
    pub selections: usize,
    pub shared_selections: usize,
    pub closed_proofs: usize,
    pub dependency_expansions: usize,
    /// Typed initializer edges visited to demand checked constant members.
    pub member_dependencies: usize,
}
/// Shared field-graph work is independent of each caller's proof traversal.
#[derive(Default)]
pub struct StoredFieldWork {
    pub steps: usize,
    pub recipes: usize,
    /// Charged recipe storage budget, not a measurement of allocator overhead.
    pub retained_bytes: usize,
}
/// Actual union declaration checks, separate from body and layout observations.
#[derive(Default)]
pub struct UnionWork {
    pub fields: usize,
    pub steps: usize,
    pub unique_types: usize,
}
/// The size every layout test pins for [`Declarations`], so that growing it is
/// one reviewed edit here. The terms are:
/// - the measured 7,048-byte base;
/// - the compilation-wide owner's interned-policy `Vec`;
/// - six words: its cold request, SIMD and coherence pointers, source member
///   identity and the cold async destructor family;
/// - two words for the once-per-crate header input bound;
/// - one word for the pending Copy selection a declaration-time constant awaits;
/// - one pointer for the boxed explicit nominal bound index of demanded outlives
///   contracts;
/// - one pointer for the cold set of anonymous bodies folded into const
///   arguments;
/// - one pointer for the cold lexical unsafe contexts of a source provider's
///   inline assembly;
/// - one pointer for the cold names of inherent methods declared with smart
///   receivers;
/// - one cold relation for source-only named opaque defining bodies;
/// - one pointer for declaration locations of reified tracked functions;
/// - one word including alignment for the crate's panic strategy.
///
/// The operand plans of index expressions that take source Deref calls share
/// the existing cold comparison operand box.
///
/// The ABI layout cache replaces its inline state vector with one cold pointer.
///
/// Imported closure declarations live out of line in one cold `Option<Box<...>>`.
/// Constant shared-reference views use one cold pointer to their intern table.
#[cfg(test)]
pub(crate) const DECLARATIONS_SIZE: usize = 7048 - size_of::<Vec<()>>()
    + size_of::<Option<Box<()>>>()
    + size_of::<Vec<()>>()
    + 6 * size_of::<usize>()
    + 2 * size_of::<usize>()
    + 2 * size_of::<usize>()
    + 10 * size_of::<Option<Box<()>>>()
    + size_of::<Option<crate::types::ItemId>>();
pub struct Declarations {
    pub(crate) panic_strategy: crate::support::runtime_checks::PanicStrategy,
    pub(super) must_use_contracts: Option<Box<super::must_use::Contracts>>,
    /// Snapshotted before any header charge from this crate's input graph.
    pub(super) header_bound: super::header_attributes::InputBound,
    /// Attribute collection can finish before a body first needs the optional ledger.
    pub(super) local_comptime_collected: bool,
    pub(crate) source_bindings: Option<Box<super::compiler_items::Catalog>>,
    pub(super) local_call_contexts: Option<Box<super::bodies::CallContexts>>,
    pub(super) source_computations: Option<Box<super::constants::Computations>>,
    pub crates: Option<Box<super::crates::Linkage>>,
    pub foreign: Option<Box<super::foreign::Registry>>,
    pub intrinsics: crate::resolve::model::Intrinsics,
    pub union_work: UnionWork,
    pub(super) safety_policies: super::safety::Policies,
    /// Immutable declaration permissions, shared by checked bodies and instances.
    pub static_permissions: Option<std::sync::Arc<StaticPermissions>>,
    pub constant_work: super::values::execution::Work,
    pub(crate) constant_executor: Option<Box<dyn super::values::execution::Executor>>,
    /// The one queued declaration fact the latest failed source Copy decision
    /// awaited. Constant execution clears it before each attempt and turns only
    /// that decision's own failure into a wait.
    pub(crate) pending_copy_selection: Option<super::traits::selection::Dependency>,
    pub(crate) function_indices: crate::support::hash::HashMap<DefId, usize>,
    pub(crate) typed_function_bodies: crate::support::hash::HashSet<DefId>,
    pub(crate) array_lengths: crate::support::hash::HashMap<NodeKey, u64>,
    subslice_windows: Option<Box<SubsliceWindows>>,
    /// Const permission belongs to a selected declaration, not its callable type.
    pub(crate) constant_functions: crate::support::hash::HashSet<DefId>,
    pub(super) target_feature_functions: super::target_features::Functions,
    pub closures: super::closures::Bodies,
    pub opaques: super::opaque::Opaques,
    pub body_work: BodyWork,
    pub alias_requirements: super::alias_requirements::Requirements,
    pub unreduced: super::unreduced::Types,
    pub inline_constants: Option<Box<super::inline_constants::Registry>>,
    pub nested_outputs: Option<Box<super::nested_outputs::Registry>>,
    pub(super) anonymous_constants: crate::support::hash::HashMap<NodeKey, TypeId>,
    /// Retained anonymous proof bodies whose evaluated values travel in crate metadata.
    pub(crate) folded_anonymous_constants: Option<Box<crate::support::hash::HashSet<NodeKey>>>,
    /// Checked source assembly sites and naked function declarations.
    pub(crate) assembly_facts: Option<Box<super::bodies::assembly_values::Facts>>,
    pub(super) constant_annotation_bodies: crate::support::hash::HashSet<NodeKey>,
    pub generics: super::generics::Generics,
    /// Repeat operands selected as constant paths before runtime coercion wrappers.
    pub constant_repeats: crate::support::hash::HashSet<NodeKey>,
    /// Each field a functional update moves out of its base, at the
    /// constructed struct's own field type.
    pub(crate) update_fields:
        Option<Box<crate::support::hash::HashMap<(NodeKey, super::members::FieldId), TypeId>>>,
    pub(crate) constant_targets:
        crate::support::hash::HashMap<super::values::Instance, super::values::Instance>,
    pub(crate) dispatch_dependencies: super::dispatch::Dependencies,
    pub(crate) objects: super::vtable_plans::Objects,
    pub(crate) constant_dependencies:
        crate::support::hash::HashMap<DefId, Vec<super::values::Dependency>>,
    pub constant_uses: crate::support::hash::HashMap<NodeKey, super::values::Instance>,
    pub(super) constant_instances:
        crate::support::hash::HashMap<super::values::Instance, super::values::Completed>,
    pub associated: super::associated::Inventory,
    pub(crate) stored_fields: Option<Box<super::stored_fields::Registry>>,
    pub methods: super::methods::Methods,
    pub(crate) invocations: crate::support::hash::HashMap<NodeKey, super::invocations::Invocation>,
    pub receivers: crate::support::hash::HashMap<NodeKey, super::associated::Receiver>,
    pub destructors: super::destructors::Destructors,
    /// Packed source places remain checked even when their CFG is unreachable.
    pub reference_alignment: Vec<ReferenceAlignment>,
    pub reference_adjustments: crate::support::hash::HashMap<NodeKey, ReferenceAdjustment>,
    pub(crate) unsizing_rules: Option<Box<crate::types::unsizing::Rules>>,
    /// Selected terminal conversion; lowering consumes its retained proof inputs.
    pub unsizing_adjustments:
        crate::support::hash::HashMap<NodeKey, crate::types::unsizing::Conversion<TypeId>>,
    /// Raw pointer type before a separately selected storage-tail unsizing.
    pub pointer_adjustments: crate::support::hash::HashMap<NodeKey, TypeId>,
    pub partial_annotations: crate::support::hash::HashMap<NodeKey, PartialAnnotation>,
    pub well_formed: Vec<WellFormed>,
    pub coercions: Vec<Coercion>,
    pub outlives: Vec<Outlives>,
    pub type_outlives: Vec<TypeOutlives>,
    pub quantified_proofs: Vec<QuantifiedProof>,
    pub lifetimes: super::lifetimes::Lifetimes,
    pub(super) constant_values: crate::support::hash::HashMap<DefId, super::constants::Value>,
    pub(super) constant_products: super::constants::products::Products,
    pub(super) constant_images: Option<Box<super::constants::images::Images>>,
    pub(super) constant_references: super::constants::references::References,
    pub autoderefs: crate::support::hash::HashMap<NodeKey, u32>,
    pub texts: super::text::Texts,
    pub text_literals: crate::support::hash::HashMap<NodeKey, super::text::Id>,
    pub patterns: super::patterns::Patterns,
    pub enum_casts: crate::support::hash::HashSet<crate::types::ItemId>,
    pub derives:
        crate::support::hash::HashMap<crate::types::ItemId, crate::types::copy::Declaration>,
    pub equality_derives:
        crate::support::hash::HashMap<crate::types::ItemId, crate::types::equality::Properties>,
    pub equality: crate::types::equality::Equality,
    pub copies: crate::types::copy::Copies,
    pub aggregates: crate::types::aggregate::Definitions,
    pub members: super::members::Members,
    pub(crate) primitive_constants: Option<Box<super::primitive_constants::Uses>>,
    pub(crate) iteration: Option<Box<super::iteration::Registry>>,
    pub(crate) cloning: Option<Box<super::cloning::Registry>>,
    pub(crate) primitive_methods: Option<Box<super::primitive_methods::Registry>>,
    pub layouts: crate::abi::layout::Layouts,
    pub region_equalities: Vec<RegionEquality>,
    pub body_regions: super::numbered_regions::BodyRegions,
    initializer_indices: Option<Box<[Option<std::num::NonZeroU32>]>>,
    pub initializers: Vec<Initializer>,
    pub types: Store,
    pub definitions: Vec<Option<TypeId>>,
    pub nodes: Vec<Vec<NodeFacts>>,
    pub functions: Vec<Function>,
}
impl Declarations {
    pub(in crate::sema) fn register_subslice_window(
        &mut self,
        prefix: u64,
        suffix: u64,
    ) -> Result<SubsliceWindowId, &'static str> {
        let windows = &mut self
            .subslice_windows
            .get_or_insert_with(|| Box::new(SubsliceWindows::default()))
            .0;
        let index = u32::try_from(windows.len()).map_err(|_| "too many checked array windows")?;
        windows
            .try_reserve(1)
            .map_err(|_| "checked array window allocation failed")?;
        windows.push((prefix, suffix));
        Ok(SubsliceWindowId(index))
    }

    pub(crate) fn subslice_window(&self, id: SubsliceWindowId) -> Option<(u64, u64)> {
        self.subslice_windows
            .as_deref()?
            .0
            .get(id.0 as usize)
            .copied()
    }

    /// Whether the active proof or dispatch step is running inside an imported
    /// original body whose defining crate already validated its unstable features.
    pub(in crate::sema) fn in_imported_body_scope(&self) -> bool {
        self.crates
            .as_deref()
            .is_some_and(|crates| crates.imported_body_features)
    }
    /// Run a proof or dispatch step inside an imported original body whose
    /// defining crate already validated its own crate-level unstable features.
    pub(crate) fn in_imported_body<R>(
        &mut self,
        imported: bool,
        run: impl FnOnce(&mut Self) -> R,
    ) -> R {
        let previous = self
            .crates
            .as_deref()
            .is_some_and(|crates| crates.imported_body_features);
        if imported && let Some(crates) = self.crates.as_deref_mut() {
            crates.imported_body_features = true;
        }
        let result = run(self);
        if let Some(crates) = self.crates.as_deref_mut() {
            crates.imported_body_features = previous;
        }
        result
    }
    /// Borrow checking must require body-local source Copy evidence in this mode.
    /// This policy is not itself evidence that any type implements Copy.
    #[must_use]
    pub fn uses_source_copy(&self) -> bool {
        self.source_bindings.is_some()
    }
    pub(super) fn push_initializer(
        &mut self,
        initializer: Initializer,
    ) -> Result<(), &'static str> {
        let count = self.definitions.len();
        let owner = initializer.definition.0 as usize;
        if owner >= count || count > 1_000_000 {
            return Err("initializer index exceeds declaration budget");
        }
        let index = u32::try_from(self.initializers.len())
            .ok()
            .and_then(|index| index.checked_add(1))
            .and_then(std::num::NonZeroU32::new)
            .ok_or("initializer index exceeds 32 bits")?;
        let indices = self
            .initializer_indices
            .get_or_insert_with(|| vec![None; count].into_boxed_slice());
        if indices[owner].is_some() {
            return Err("initializer is already indexed");
        }
        indices[owner] = Some(index);
        self.initializers.push(initializer);
        self.constant_work.initializer_indexed += 1;
        Ok(())
    }
    pub(crate) fn initializer_index(&self, definition: DefId) -> Option<usize> {
        let lookups = &self.constant_work.initializer_lookups;
        lookups.set(lookups.get().saturating_add(1));
        self.initializer_indices
            .as_ref()?
            .get(definition.0 as usize)?
            .map(|index| (index.get() - 1) as usize)
    }
    /// Owned dense index payload; ordinary crates without initializers allocate none.
    #[must_use]
    pub fn initializer_index_bytes(&self) -> usize {
        self.initializer_indices
            .as_ref()
            .map_or(0, |indices| std::mem::size_of_val(indices.as_ref()))
    }
    /// Install the outer checked-body execution service for demanded constants.
    pub fn set_constant_executor(&mut self, executor: Box<dyn super::values::execution::Executor>) {
        self.constant_executor = Some(executor);
    }
    #[must_use]
    pub fn safety_work(&self) -> SafetyWork {
        self.safety_policies.work()
    }
    /// Whether a static is `#[thread_local]`.
    #[must_use]
    pub fn thread_local_static(&self, definition: DefId) -> bool {
        self.static_permissions
            .as_deref()
            .is_some_and(|statics| statics.thread_local.contains(&definition))
    }
    pub(crate) fn mutable_static(&self, definition: DefId) -> bool {
        self.static_permissions
            .as_deref()
            .is_some_and(|statics| statics.mutable.contains(&definition))
    }
    pub(crate) fn static_permissions_mut(&mut self) -> &mut StaticPermissions {
        std::sync::Arc::make_mut(self.static_permissions.get_or_insert_default())
    }
    #[must_use]
    pub fn is_const_function(&self, definition: DefId) -> bool {
        self.constant_functions.contains(&definition)
    }
    pub(crate) fn constant_body_type(&self, source: NodeKey) -> Option<TypeId> {
        self.anonymous_constants.get(&source).copied()
    }
    pub(super) fn record_folded_anonymous(&mut self, source: NodeKey) {
        if self.anonymous_constants.contains_key(&source) {
            self.folded_anonymous_constants
                .get_or_insert_default()
                .insert(source);
        }
    }
    /// Constant expressions with lifetime obligations retain their own proof body.
    /// Sorting is confined to consumers that publish a deterministic body order.
    #[must_use]
    pub fn constant_bodies(&self) -> Vec<(NodeKey, TypeId)> {
        let mut bodies: Vec<_> = self
            .anonymous_constants
            .iter()
            .map(|(&key, &ty)| (key, ty))
            .collect();
        bodies.sort_unstable_by_key(|(key, _)| (key.file.0, key.node.get()));
        bodies
    }
    pub(super) fn lifetime_fact_count(&self) -> usize {
        self.body_regions.log().len()
            + self.region_equalities.len()
            + self.coercions.len()
            + self.outlives.len()
            + self.type_outlives.len()
            + self.quantified_proofs.len()
            + self.well_formed.len()
    }
    /// Retain the directed lifetime relation independently of runtime adjustment
    /// selection. In particular an explicit cast must not reify its operand twice.
    pub(super) fn retain_coercion(&mut self, coercion: Coercion) {
        if coercion.actual != coercion.expected
            && coercion.kind != AdjustmentKind::Never
            && (self.types.contains_regions(coercion.actual) == Some(true)
                || self.types.contains_regions(coercion.expected) == Some(true))
        {
            self.coercions.push(coercion);
        }
    }
    /// Read-only counters for dispatch selection and dependency traversal.
    #[must_use]
    pub fn dispatch_work(&self) -> &DispatchWork {
        &self.dispatch_dependencies.work
    }
    /// Read-only, nonserialized structural storage observations.
    #[must_use]
    pub fn stored_field_work(&self) -> StoredFieldWork {
        self.stored_fields.as_deref().map_or_else(
            StoredFieldWork::default,
            super::stored_fields::Registry::work,
        )
    }
    fn collect_declaration_attributes(&mut self, report: &Report) -> Result<(), Error> {
        for (key, warning) in report.unused_visibility_warnings()? {
            self.retain_source_warning(key, warning)?;
        }
        for (key, warning) in report.pre_expansion_warnings()? {
            self.retain_source_warning(key, warning)?;
        }
        for (key, warning) in report.macro_deprecation_warnings()? {
            self.retain_source_warning(key, warning)?;
        }
        super::must_use::collect(report, self)?;
        super::deprecation::imports(report, self)?;
        super::glob_shadowing::collect(report, self)?;
        super::ineffective_impls::collect(report, self)?;
        super::inlining::collect(report, self)?;
        super::parentheses::collect(report, self)?;
        super::diagnostic_contracts::collect(report, self)?;
        super::header_attributes::finish(report, self)
    }
    pub(super) fn new(report: &Report) -> Result<Self, Error> {
        let catalog = super::compiler_items::Catalog::reserve(report)?;
        let policies = super::safety::Policies::analyze(report, None)?;
        let associated = super::associated::collect(report)?;
        let mut value = Self::initialize(report, catalog, policies, associated);
        value
            .prepare_resolution(report)
            .map_err(|error| value.retain_error_warnings(error))?;
        Ok(value)
    }
    pub(super) fn new_staged(
        report: &Report,
        work: &mut crate::resolve::crates::ReservationWork,
    ) -> Result<Self, Error> {
        work.charge(report.package.units.len().saturating_add(1))?;
        let nodes = report
            .package
            .units
            .iter()
            .try_fold(0_usize, |count, unit| {
                work.charge(1)?;
                Ok::<_, Error>(count.saturating_add(if unit.include_context.is_none() {
                    unit.configured.ast.nodes.len()
                } else {
                    0
                }))
            })?;
        work.charge(nodes.saturating_add(report.resolution.definitions.len()))?;
        let bound = size_of::<Self>()
            .saturating_add(super::crates::staged_linkage_allocation())
            .saturating_add(Store::initialization_allocation_bound())
            .saturating_add(nodes.saturating_mul(4 * size_of::<NodeFacts>()))
            .saturating_add(
                report
                    .package
                    .units
                    .len()
                    .saturating_mul(4 * size_of::<Vec<NodeFacts>>()),
            )
            .saturating_add(
                report
                    .resolution
                    .definitions
                    .len()
                    .saturating_mul(4 * size_of::<Option<TypeId>>()),
            );
        work.reserve(bound)?;
        let catalog = super::compiler_items::Catalog::reserve_staged(report, work)?;
        let mut value = Self::initialize(
            report,
            Some(catalog),
            super::safety::Policies::default(),
            super::associated::Inventory::default(),
        );
        super::crates::reserve_staged(report, &mut value)?;
        work.charge(value.nodes.len().saturating_add(4))?;
        let mut actual = value.types.node_table_allocation();
        actual.vector(&value.definitions);
        actual.vector(&value.nodes);
        for nodes in &value.nodes {
            actual.vector(nodes);
        }
        if actual
            .bytes
            .saturating_add(size_of::<Self>())
            .saturating_add(super::crates::staged_linkage_allocation())
            > bound
        {
            return Err(Error::unlocated(
                "private consumer initialization exceeded its actual allocation prepayment",
            ));
        }
        Ok(value)
    }
    fn initialize(
        report: &Report,
        catalog: Option<Box<super::compiler_items::Catalog>>,
        policies: super::safety::Policies,
        associated: super::associated::Inventory,
    ) -> Self {
        Self {
            panic_strategy: report.package.panic_strategy(),
            must_use_contracts: None,
            header_bound: super::header_attributes::InputBound::of(report),
            local_comptime_collected: false,
            source_bindings: catalog,
            local_call_contexts: None,
            source_computations: None,
            crates: None,
            foreign: None,
            intrinsics: report.resolution.intrinsics,
            union_work: UnionWork::default(),
            safety_policies: policies,
            static_permissions: None,
            constant_functions: crate::support::hash::HashSet::default(),
            target_feature_functions: super::target_features::Functions::default(),
            closures: super::closures::Bodies::default(),
            opaques: super::opaque::Opaques::default(),
            body_work: BodyWork::default(),
            constant_executor: None,
            pending_copy_selection: None,
            constant_work: super::values::execution::Work::default(),
            function_indices: crate::support::hash::HashMap::default(),
            typed_function_bodies: crate::support::hash::HashSet::default(),
            array_lengths: crate::support::hash::HashMap::default(),
            subslice_windows: None,
            alias_requirements: super::alias_requirements::Requirements::default(),
            unreduced: super::unreduced::Types::default(),
            inline_constants: None,
            nested_outputs: None,
            anonymous_constants: crate::support::hash::HashMap::default(),
            folded_anonymous_constants: None,
            assembly_facts: None,
            constant_annotation_bodies: crate::support::hash::HashSet::default(),
            generics: super::generics::Generics::default(),
            constant_repeats: crate::support::hash::HashSet::default(),
            update_fields: None,
            constant_targets: crate::support::hash::HashMap::default(),
            dispatch_dependencies: super::dispatch::Dependencies::default(),
            objects: super::vtable_plans::Objects::default(),
            constant_dependencies: crate::support::hash::HashMap::default(),
            constant_uses: crate::support::hash::HashMap::default(),
            constant_instances: crate::support::hash::HashMap::default(),
            associated,
            stored_fields: None,
            methods: super::methods::Methods::default(),
            invocations: crate::support::hash::HashMap::default(),
            receivers: crate::support::hash::HashMap::default(),
            destructors: super::destructors::Destructors::default(),
            reference_alignment: Vec::new(),
            reference_adjustments: crate::support::hash::HashMap::default(),
            unsizing_rules: None,
            unsizing_adjustments: crate::support::hash::HashMap::default(),
            pointer_adjustments: crate::support::hash::HashMap::default(),
            partial_annotations: crate::support::hash::HashMap::default(),
            well_formed: Vec::new(),
            type_outlives: Vec::new(),
            quantified_proofs: Vec::new(),
            coercions: Vec::new(),
            outlives: Vec::new(),
            lifetimes: super::lifetimes::Lifetimes::default(),
            constant_values: crate::support::hash::HashMap::default(),
            constant_references: super::constants::references::References::default(),
            autoderefs: crate::support::hash::HashMap::default(),
            constant_products: super::constants::products::Products::default(),
            constant_images: None,
            texts: super::text::Texts::default(),
            text_literals: crate::support::hash::HashMap::default(),
            patterns: super::patterns::Patterns::default(),
            enum_casts: crate::support::hash::HashSet::default(),
            derives: crate::support::hash::HashMap::default(),
            equality_derives: crate::support::hash::HashMap::default(),
            equality: crate::types::equality::Equality::default(),
            copies: crate::types::copy::Copies::default(),
            aggregates: crate::types::aggregate::Definitions::default(),
            members: super::members::Members::default(),
            primitive_constants: None,
            iteration: None,
            cloning: None,
            primitive_methods: None,
            layouts: crate::abi::layout::Layouts::default(),
            region_equalities: Vec::new(),
            body_regions: super::numbered_regions::BodyRegions::default(),
            initializer_indices: None,
            initializers: Vec::new(),
            types: Store::default(),
            definitions: vec![None; report.resolution.definitions.len()],
            nodes: Self::node_tables(report),
            functions: Vec::new(),
        }
    }
    /// One fact slot per configured node of each unit; a unit with an include
    /// context keeps an empty table.
    fn node_tables(report: &Report) -> Vec<Vec<NodeFacts>> {
        report
            .package
            .units
            .iter()
            .map(|unit| {
                let nodes = if unit.include_context.is_none() {
                    unit.configured.ast.nodes.len()
                } else {
                    0
                };
                vec![NodeFacts::default(); nodes]
            })
            .collect()
    }
    /// Complete current-consumer source facts, retaining its already reserved
    /// imported catalog/semantic arena and all unrequested imported declarations.
    pub(in crate::sema) fn complete_staged_sources(
        &mut self,
        report: &Report,
        work: &mut crate::resolve::crates::ReservationWork,
    ) -> Result<(), Error> {
        report
            .package
            .staged_consumer()
            .ok_or_else(|| {
                Error::unlocated("selected source completion lacks its actual consumer policy")
            })?
            .require_package(&report.package)
            .map_err(Error::unlocated)?;
        if self.foreign.is_some()
            || self.must_use_contracts.is_some()
            || self.static_permissions.is_some()
            || !self.functions.is_empty()
        {
            return Err(Error::unlocated(
                "selected current source facts were already completed",
            ));
        }
        work.charge(
            report
                .resolution
                .references
                .len()
                .saturating_add(report.resolution.definitions.len())
                .saturating_add(report.resolution.pattern_aliases.len()),
        )?;
        // Static membership is the only collection grown by import_resolution.
        // This one initialization bound is over the actual current definition
        // inventory, never the Store or a repeated imported lookup.
        work.reserve(
            crate::support::retained::new_map::<DefId, ()>(report.resolution.definitions.len())
                .saturating_add(
                    size_of::<crate::support::hash::HashSet<DefId>>() + 2 * size_of::<usize>(),
                ),
        )?;
        let progress = std::mem::take(&mut self.safety_policies.progress);
        self.safety_policies = super::safety::Policies::analyze(report, progress)?;
        self.import_resolution(report)?;
        self.collect_declaration_attributes(report)
    }
    fn prepare_resolution(&mut self, report: &Report) -> Result<(), Error> {
        self.import_resolution(report)?;
        super::crates::import(report, self)?;
        self.collect_declaration_attributes(report)
    }
    fn import_resolution(&mut self, report: &Report) -> Result<(), Error> {
        let mut required_features = super::declarations::RequiredFeatures::new(report)?;
        for reference in &report.resolution.references {
            if reference.namespace != Namespace::Macro {
                let facts = self.node_mut(reference.node).ok_or_else(|| {
                    Self::error(
                        report,
                        reference.node,
                        "invalid resolved reference identity",
                    )
                })?;
                facts.reference = Some(reference.target);
            }
        }
        for (index, definition) in report.resolution.definitions.iter().enumerate() {
            if let Some(key) = definition.node
                && required_features.has_pending()
            {
                let owner =
                    DefId(u32::try_from(index).map_err(|_| {
                        Error::unlocated("too many feature declaration identities")
                    })?);
                required_features.declaration(report, self, owner, key)?;
            }
            if definition.kind == DefKind::Static
                && let Some(key) = definition.node
                && let Kind::Item(item) = Self::kind(report, key)
                && matches!(
                    report.package.unit(key.file).configured.ast.items[item as usize].kind,
                    crate::syntax::item::ItemKind::Static { mutable: true, .. }
                )
            {
                let id = DefId(
                    u32::try_from(index)
                        .map_err(|_| Self::error(report, key, "too many static declarations"))?,
                );
                self.static_permissions_mut().mutable.insert(id);
            }
            if (matches!(
                definition.kind,
                DefKind::Local | DefKind::Parameter | DefKind::Label | DefKind::Generic
            ) || definition.namespace == Namespace::Lifetime)
                && let Some(key) = definition.node
            {
                let id = DefId(
                    u32::try_from(index)
                        .map_err(|_| Self::error(report, key, "too many definitions"))?,
                );
                self.node_mut(key)
                    .ok_or_else(|| Self::error(report, key, "invalid binding node"))?
                    .binding = Some(id);
            }
        }
        for &(key, definition) in &report.resolution.pattern_aliases {
            self.node_mut(key)
                .ok_or_else(|| Self::error(report, key, "invalid pattern binding alias"))?
                .binding = Some(definition);
        }
        required_features.finish()
    }
    /// The checked type of a field that the functional update at `key` moves
    /// out of its base.
    #[must_use]
    pub(crate) fn update_field(
        &self,
        key: NodeKey,
        field: super::members::FieldId,
    ) -> Option<TypeId> {
        self.update_fields.as_ref()?.get(&(key, field)).copied()
    }
    #[must_use]
    pub fn node(&self, key: NodeKey) -> Option<&NodeFacts> {
        self.nodes
            .get(key.file.0 as usize)?
            .get(key.node.get() as usize)
    }
    /// Selected constructor formation keeps block values distinct from transparent wrappers.
    pub(crate) fn direct_variant(
        &self,
        report: &Report,
        mut key: NodeKey,
    ) -> Option<super::members::VariantId> {
        while let Kind::Group(inner) | Kind::Attributed { value: inner, .. } =
            Self::kind(report, key)
        {
            key.node = inner;
        }
        match self.node(key)?.operation {
            Some(Operation::Construct { variant }) => Some(variant),
            _ => None,
        }
    }
    pub(super) fn node_mut(&mut self, key: NodeKey) -> Option<&mut NodeFacts> {
        self.nodes
            .get_mut(key.file.0 as usize)?
            .get_mut(key.node.get() as usize)
    }
    pub(crate) fn error(report: &Report, key: NodeKey, message: impl Into<String>) -> Error {
        Error::at(
            key.file,
            report
                .package
                .unit(key.file)
                .configured
                .ast
                .node(key.node)
                .span
                .start,
            message,
        )
    }
    pub(super) fn kind(report: &Report, key: NodeKey) -> Kind {
        report
            .package
            .unit(key.file)
            .configured
            .ast
            .node(key.node)
            .kind
    }
}
