use crate::names::types::FactResult;
use crate::source::output_index;
mod arguments;
mod associated;
pub(super) use arguments::ArgumentValues;
mod callable;
mod const_traits;
mod control;
mod destruction;
mod enum_readiness;
pub(super) mod image;
pub(super) mod inline;
mod intrinsic;
mod lifetime;
mod metadata;
pub(super) mod object_tables;
mod pattern_ranges;
mod simd;
mod tuple_clone;
mod value_layout;
pub(super) use inline::InlineSource;
mod adjustment;
mod output;
mod places;
mod pointer_parts;
mod pointers;
mod products;
mod promotion;
pub(super) mod publication;
mod query;
mod reflection;
mod retained;
mod statements;
mod type_info;
mod type_name;

pub(super) use associated::{ConstantCallable, RuntimeConstants};

pub(super) use places::{LocationRoot, Place as ConstantPlace, StorageProjection};
pub(super) use pointers::{ConstantPointer, PointerAddress};
pub(super) use products::Sequence;
pub(super) use products::Storage as ProductStorage;
pub(super) use promotion::PromotionSource;
pub(super) use query::{Queries, QueryKind};
pub(super) use retained::{Data, NamedValue, PromotionOwner, Reference, TypedValue};

use crate::fasthash::{HashMap, HashSet};
use std::ops::Range;

use crate::numeric::{FloatType, IntType};
use crate::syntax::BlockFlavor;

use super::patterns::ranks;
use super::store::{Primitive, Shape};
use super::{
    Adjustment, AggregateOp, BinaryOp, Cast, Checker, Children, ClosureId, DefId, DerefStep, Error,
    ExpansionError, FactOffsets, FileId, Function, Graph, Initializer, InitializerKind, MethodCall,
    Missing, Namespace, NodeId, NodeLink, NonZeroU32, Operation, ReborrowKind, Region, RegionFact,
    RegionOrigin, RegionUnit, Result, Scalar, Site, Syntax, TypeId, TypedCrate, Types, UnaryOp,
    caller, declarations, instances, regions, site_key, store, table_slot,
};

type EnumImageTags = HashMap<u32, Box<[(u128, u32)]>>;

const POINTER_COMPARISON: &str = "pointers cannot be compared during const eval";
// Comparing `str` needs a const `PartialEq`, which is unstable.
const TEXT_COMPARISON: &str = "constant text pattern execution is not implemented";

type ConstantPatterns = (
    Vec<(u32, ranks::Ranks)>,
    Vec<(super::patterns::PatternId, Value)>,
);

#[derive(Default)]
pub(super) struct ConstantFacts {
    initializers: Vec<ConstantRange>,
    pub(super) functions: HashMap<DefId, usize>,
    pub(super) callable_premises: Option<Box<HashMap<Site, declarations::traits::Application>>>,
    function_ranges: HashMap<DefId, ConstantRange>,
    discriminants: HashMap<u32, ConstantRange>,
}

#[derive(Clone)]
struct ConstantRange {
    scalars: Range<u32>,
    operations: Range<u32>,
    adjustments: Range<u32>,
}

impl ConstantRange {
    fn new(start: FactOffsets, end: FactOffsets) -> Self {
        Self {
            scalars: start.scalars..end.scalars,
            operations: start.operations..end.operations,
            adjustments: start.adjustments..end.adjustments,
        }
    }
}

impl ConstantFacts {
    pub(super) fn record_initializer(
        &mut self,
        start: FactOffsets,
        typed: &TypedCrate,
    ) -> FactResult<()> {
        self.initializers
            .push(ConstantRange::new(start, typed.fact_offsets()?));
        Ok(())
    }

    pub(super) fn record_function(&mut self, def: DefId, start: FactOffsets, end: FactOffsets) {
        if self.functions.contains_key(&def) {
            self.function_ranges
                .insert(def, ConstantRange::new(start, end));
        }
    }

    pub(super) fn record_discriminant(
        &mut self,
        id: u32,
        start: FactOffsets,
        typed: &TypedCrate,
    ) -> FactResult<()> {
        self.discriminants
            .insert(id, ConstantRange::new(start, typed.fact_offsets()?));
        Ok(())
    }

    fn get(&self, key: Key) -> Option<&ConstantRange> {
        match key {
            Key::Initializer(index) => self.initializers.get(index),
            Key::Variant(id) => self.discriminants.get(&id),
            Key::Function(def) => self.function_ranges.get(&def),
            Key::Argument(_) | Key::Inline(_) | Key::Body { .. } | Key::Associated(_) => None,
        }
    }
}

#[derive(Clone, Copy, Eq, Hash, PartialEq)]
enum Key {
    Variant(u32),
    Initializer(usize),
    Associated(u32),
    Argument(Site),
    Inline(inline::InlineKey),
    Function(DefId),
    Body { index: u32, context: BodyEvaluation },
}

#[derive(Clone, Copy, Eq, Hash, PartialEq)]
enum BodyEvaluation {
    RuntimePromotion,
    ConstPromotion,
    StaticPromotion,
    ExtendedInitializer,
    ConstFunction,
    Inline,
}

#[derive(Clone, Copy, Eq, Hash, PartialEq)]
pub(super) enum Value {
    Scalar([u8; 16]),
    Variant(u32),
    Constructor(u32, DefId),
    Function(DefId),
    SpecializedFunction(TypeId),
    Product(u32),
    Image(u32),
    Reference(u32),
    Pointer(u32),
    Text(u32),
    Unfilled,
}

impl Value {
    fn scalar(bits: u128) -> Self {
        Self::Scalar(bits.to_ne_bytes())
    }

    pub(super) fn bits(self) -> u128 {
        match self {
            Self::Scalar(bits) => u128::from_ne_bytes(bits),
            _ => unreachable!("typed operation expects a scalar"),
        }
    }
}

enum Task {
    Need(Key),
    Complete(Key),
    Associated(u32, Option<DefId>, Option<associated::ReplayScope>),
    CompleteAssociated(u32),
    CompleteInline(inline::InlineKey),
    ValidateInline(Site),
    CompleteEnumRequirements(Key),
    RestoreStaticReads(bool),
    RestoreMemorySource(Option<Site>),
    Layout(TypeId, Site),
    LayoutComplete(TypeId),
    Discard,
    Eval(Site),
    EvalUnadjusted(Site),
    Unary(Site),
    Binary(Site),
    Select(Site, NodeId, Option<NodeId>, usize),
    Logical(Site, BinaryOp, NodeId),
    Implicit(IntType, Site),
    Cast(Site),
    ConvertPointer(TypeId, TypeId),
    UnsizeValue(Site, TypeId, store::List),
    InvokeConst(control::Call),
    InvokeConstValue(callable::Call),
    TupleClone(tuple_clone::TupleClone),
    SliceLength(Site),
    Control(statements::Task),
    MatchConst(Site),
    EnumCast(IntType, IntType),
    Product(products::Task),
    Place(places::Task),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Use {
    Value,
    Place,
    Guard,
}

impl Use {
    fn at(self, syntax: Syntax) -> Self {
        match syntax {
            Syntax::Group(..)
            | Syntax::Attributed(..)
            | Syntax::Expansion(..)
            | Syntax::LetCondition(..) => self,
            Syntax::Binary(op, ..) if op.kind == BinaryOp::And => self,
            _ if self == Self::Guard => Self::Value,
            _ => self,
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct ImportedStatic {
    pub(super) ty: TypeId,
    pub(super) mutable: bool,
    pub(super) unsafe_: bool,
    pub(super) weak: bool,
    pub(super) value: ImportedStaticValue,
}

#[derive(Clone, Copy)]
pub(super) enum ImportedStaticValue {
    Foreign,
    Defined,
    Scalar([u8; 16]),
}

#[derive(Default)]
struct EvaluationOutcome {
    deferred: bool,
    symbolic: bool,
    runtime_fault: bool,
}

#[derive(Default)]
struct LifetimeChecks {
    has_destructors: bool,
    has_transient_borrows: bool,
    drop_free_scrutinees: HashSet<Site>,
}

pub(in crate::names::types) struct Evaluation<'a, 'g> {
    checker: query::Access<'a, 'g>,
    instance: Option<&'a instances::Instance>,
    outcome: EvaluationOutcome,
    static_reads: bool,
    memory_source: Option<Site>,
    scalars: HashMap<Site, Scalar>,
    operations: HashMap<Site, Operation<TypeId>>,
    deref_coercions: HashMap<Site, u32>,
    value_adjustments: Option<Box<HashMap<Site, adjustment::AdjustmentRange>>>,
    pointer_coercions: HashMap<Site, TypeId>,
    control: Option<Box<control::Control>>,
    caller_values: Option<Box<HashMap<super::caller::CallSite, Value>>>,
    indexed_functions: HashSet<DefId>,
    enum_requirements: Option<Box<enum_readiness::Requirements>>,
    active_discriminants: u32,
    variants: HashMap<u32, [u8; 16]>,
    initializers: HashMap<usize, Value>,
    // Only keyed queries cache their results. An unkeyed promotion may
    // temporarily enter a keyed query to load a named constant.
    active: HashSet<Key>,
    tasks: Vec<Task>,
    values: Vec<Value>,
    syntax: Vec<(Site, Use)>,
    inline_validation_base: Option<usize>,
    eligibility: Vec<(Key, Site)>,
    pattern_index: Option<Box<control::PatternIndex>>,
    pattern_ranges: Option<Box<pattern_ranges::Ranges>>,
    pattern_borrows: Option<Box<HashMap<u32, Site>>>,
    pattern_replay: associated::patterns::PatternReplay,
    checked_roots: HashSet<Site>,
    products: products::Products,
    place_stack: Vec<places::Place>,
    storage_projections: Vec<StorageProjection>,
    packed_borrows: Vec<(Site, TypeId, u32, bool)>,
    packed_layouts: HashMap<Key, Vec<(Site, TypeId)>>,
    active_layouts: HashSet<TypeId>,
    complete_layouts: HashSet<TypeId>,
    alignments: super::layout::Alignments,
    memory_layout: Option<Box<super::layout::LayoutWork>>,
    enum_image_tags: Option<Box<EnumImageTags>>,
    interior_mutability: Option<Box<super::aggregates::InteriorMutability>>,
    record_fields: Vec<u32>,
    noncopy_fields: HashMap<(TypeId, u32), usize>,
    loan_promotion_checks: Vec<promotion::RuntimeCheck>,
    retaining_promotion: bool,
    lifetimes: LifetimeChecks,
    const_drop_steps: u32,
    turns: u64,
    extending_destructor_borrows: HashSet<Site>,
    extension_work: Vec<Site>,
    associated_values: Option<Box<associated::Values>>,
    initializer_calls: HashSet<usize>,
    argument_cache: HashMap<u32, Value>,
    runtime_promotion: bool,
    inline: Option<Box<inline::InlineEvaluation>>,
}

impl Checker<'_> {
    pub(super) fn complete_constants(&mut self) -> Result<()> {
        if self.for_lowir {
            self.typed.checked_const_argument_bodies = self.checked_argument_bodies();
        }
        let cache = self.take_const_cache();
        let aggregates = &self.typed.aggregates;
        let retain = self.for_lowir
            && (!self.typed.initializers.is_empty()
                || self.typed.argument_values.is_some()
                || self.typed.inline_constants.is_some()
                || !self.typed.imported_value_graphs.is_empty());
        let check_initializers = self.listing.types && !self.typed.initializers.is_empty();
        for nominal in &aggregates.nominals {
            let kind = nominal.repr.integer.unwrap_or(IntType::Isize);
            if !nominal.discriminants.explicit
                && nominal.variants.len() as u128 > int_max(kind).saturating_add(1)
            {
                let overflow = nominal.variants.start + u32::try_from(int_max(kind) + 1)?;
                return Err(self.error(
                    aggregates.variants[overflow as usize].source,
                    "implicit enum discriminant overflows its representation",
                ));
            }
        }
        if self.const_facts.discriminants.is_empty()
            && self.typed.patterns.deferred_ranges.is_empty()
            && self.typed.patterns.pending_products.is_empty()
            && !(retain || check_initializers)
            && self.const_facts.functions.is_empty()
            && self.typed.traits.constants.is_none()
        {
            return Ok(());
        }
        let graph = self.graph;
        let mut functions: Vec<_> = self.const_facts.functions.keys().copied().collect();
        let mut evaluation = Evaluation::with_access(query::Access::Complete(self));
        evaluation.use_cache(cache);
        evaluation.prepare_inline_constants();
        functions.sort_unstable();
        for def in functions {
            let function = *evaluation
                .checker
                .typed
                .function_body(def)
                .ok_or(Missing("checked function body"))?;
            evaluation.validate(Key::Function(def), function.body)?;
        }
        let mut seen = HashSet::default();
        let mut local_discriminants = Vec::new();
        let mut starts = Vec::new();
        for id in 0..evaluation.checker.typed.aggregates.nominals.len() {
            let nominal = &evaluation.checker.typed.aggregates.nominals[id];
            if !nominal.discriminants.explicit || nominal.discriminants.discr_start.is_some() {
                continue;
            }
            seen.clear();
            starts.push((id, local_discriminants.len()));
            for index in nominal.variants.clone() {
                let source = evaluation.checker.typed.aggregates.variants[index as usize].source;
                let bits = evaluation
                    .evaluate(Key::Variant(index), source)?
                    .bits()
                    .to_le_bytes();
                if !seen.insert(bits) {
                    return Err(graph.type_diagnostic(source, "duplicate enum discriminant"));
                }
                local_discriminants.push(bits);
            }
        }
        let (ranges, expansions) = evaluation.complete_constant_patterns()?;
        evaluation.check_source_constant_premises()?;
        let named = evaluation.complete_initializers(retain, check_initializers)?;
        let (inline, inline_body_count) = evaluation.complete_inline_constants()?;
        evaluation.complete_source_associated()?;
        evaluation.check_packed_borrows()?;
        let folded_definitions = evaluation.folded_definitions(&named);
        let products = std::mem::take(&mut evaluation.products);
        let associated = evaluation.associated_values.take();
        let constant_wildcards = evaluation.take_constant_wildcards();
        let drop_free = std::mem::take(&mut evaluation.lifetimes.drop_free_scrutinees);
        drop(evaluation);
        self.typed.contracts.drop_free_scrutinees.extend(drop_free);
        products.expand(self, expansions, &constant_wildcards)?;
        self.typed.patterns.pending_products = Vec::new();
        for (id, range) in ranges {
            self.typed.patterns.ranges[id as usize] = range;
        }
        self.typed.patterns.deferred_ranges = Vec::new();
        // Initializers can demand more imported enums. Retain their entries
        // and place the local discriminants after the final imported range.
        let base = self.typed.aggregates.discriminants.len();
        for (id, offset) in starts {
            let start = table_slot(u32::try_from(base + offset)?)?;
            self.typed.aggregates.nominals[id].discriminants.discr_start = Some(start);
        }
        self.typed
            .aggregates
            .discriminants
            .extend(local_discriminants);
        self.complete_ordering_intrinsic()?;
        if retain {
            let mut data = Data::new(named, products, associated);
            data.folded_definitions = folded_definitions;
            data.inline = inline;
            data.inline_body_count = inline_body_count;
            if let Some(arguments) = &self.typed.argument_values {
                data.arguments = arguments.publish(&mut data.products);
            }
            self.typed.data = Some(Box::new(data));
        }
        Ok(())
    }
}

fn pop_value(values: &mut Vec<Value>) -> std::result::Result<Value, Missing> {
    values.pop().ok_or(Missing("constant evaluation operand"))
}

impl Evaluation<'_, '_> {
    fn pop_place(&mut self) -> std::result::Result<places::Place, Missing> {
        self.place_stack
            .pop()
            .ok_or(Missing("constant evaluation place"))
    }

    fn complete_constant_patterns(&mut self) -> Result<ConstantPatterns> {
        let deferred_ranges = self.checker.typed.patterns.deferred_ranges.len();
        let mut ranges = Vec::with_capacity(deferred_ranges);
        for index in 0..deferred_ranges {
            let pending = self.checker.typed.patterns.deferred_ranges[index];
            let range = self.resolve_pattern_range(pending.range)?;
            ranges.push((pending.range, range));
        }
        let pending_products = self.checker.typed.patterns.pending_products.len();
        let mut expansions = Vec::with_capacity(pending_products);
        if pending_products != 0 {
            self.pattern_borrows = Some(Box::default());
        }
        for index in 0..pending_products {
            let (root, def) = self.checker.typed.patterns.pending_products[index];
            let site = self.checker.typed.patterns.nodes[root.index()].source;
            let (value, source) = self.pattern_constant(site, def)?;
            self.pattern_referents(source, value)?;
            expansions.push((root, value));
        }
        self.pattern_borrows = None;
        Ok((ranges, expansions))
    }
}

impl Checker<'_> {
    pub(super) fn prepare_capture_constant_patterns(&mut self) -> Result<()> {
        if self.typed.patterns.deferred_ranges.is_empty()
            && self.typed.patterns.pending_products.is_empty()
        {
            return Ok(());
        }
        let mut evaluation = Evaluation::with_access(query::Access::Query(self));
        evaluation.load_query_cache();
        let (ranges, expansions) = evaluation.complete_constant_patterns()?;
        evaluation.check_packed_borrows()?;
        let products = std::mem::take(&mut evaluation.products);
        evaluation.save_query_cache();
        drop(evaluation);
        // Const bodies are validated later, against the expanded patterns.
        products.expand(self, expansions, &[])?;
        self.restore_capture_products(products);
        self.typed.patterns.pending_products.clear();
        self.typed.patterns.deferred_ranges.clear();
        for (id, range) in ranges {
            self.typed.patterns.ranges[id as usize] = range;
        }
        Ok(())
    }
}

impl<'a, 'g> Evaluation<'a, 'g> {
    fn new(checker: &'a Checker<'g>) -> Self {
        Self::with_access(query::Access::Read(checker))
    }

    fn with_access(checker: query::Access<'a, 'g>) -> Self {
        let has_destructors = !checker.typed.aggregates.destructors.is_empty();
        Self {
            checker,
            instance: None,
            outcome: EvaluationOutcome::default(),
            static_reads: false,
            memory_source: None,
            scalars: HashMap::default(),
            operations: HashMap::default(),
            deref_coercions: HashMap::default(),
            value_adjustments: None,
            pointer_coercions: HashMap::default(),
            control: None,
            caller_values: None,
            indexed_functions: HashSet::default(),
            enum_requirements: None,
            active_discriminants: 0,
            variants: HashMap::default(),
            initializers: HashMap::default(),
            active: HashSet::default(),
            tasks: Vec::new(),
            values: Vec::new(),
            syntax: Vec::new(),
            inline_validation_base: None,
            eligibility: Vec::new(),
            pattern_index: None,
            pattern_ranges: None,
            pattern_borrows: None,
            pattern_replay: associated::patterns::PatternReplay::default(),
            checked_roots: HashSet::default(),
            products: products::Products::default(),
            place_stack: Vec::new(),
            storage_projections: Vec::new(),
            packed_borrows: Vec::new(),
            packed_layouts: HashMap::default(),
            active_layouts: HashSet::default(),
            complete_layouts: HashSet::default(),
            alignments: super::layout::Alignments::default(),
            memory_layout: None,
            enum_image_tags: None,
            interior_mutability: None,
            record_fields: Vec::new(),
            noncopy_fields: HashMap::default(),
            loan_promotion_checks: Vec::new(),
            retaining_promotion: false,
            lifetimes: LifetimeChecks {
                has_destructors,
                ..LifetimeChecks::default()
            },
            const_drop_steps: 0,
            turns: 0,
            extending_destructor_borrows: HashSet::default(),
            extension_work: Vec::new(),
            associated_values: None,
            initializer_calls: HashSet::default(),
            argument_cache: HashMap::default(),
            runtime_promotion: false,
            inline: None,
        }
    }

    fn evaluate(&mut self, key: Key, source: Site) -> Result<Value> {
        self.tasks.push(Task::Need(key));
        self.evaluate_tasks(source, matches!(key, Key::Variant(_)))
    }

    fn evaluate_tasks(&mut self, source: Site, discriminant: bool) -> Result<Value> {
        self.const_drop_steps = 0;
        self.turns = 0;
        self.evaluate_tasks_above(source, discriminant, 0)
    }

    fn evaluate_tasks_above(
        &mut self,
        source: Site,
        discriminant: bool,
        floor: usize,
    ) -> Result<Value> {
        // Preserve the course interpreter's fixed budget. A hosted unit
        // counts calls and loop backedges for long_running_const_eval,
        // with a separate runaway guard even for an allowed lint.
        let limit = if self.checker.graph.has_source_sysroot() {
            256_000_000
        } else {
            16_000_000
        };
        let mut steps = 0_u32;
        while self.tasks.len() > floor {
            let task = self.tasks.pop().ok_or(Missing("evaluation task"))?;
            steps += 1;
            if steps > limit {
                return Err(self
                    .checker
                    .error(source, "constant execution step limit exceeded"));
            }
            if steps.is_multiple_of(256)
                && self.retained_storage_bytes() > self.products.storage_limit()
            {
                return Err(self
                    .checker
                    .error(source, "constant execution storage limit exceeded"));
            }
            let turn = match &task {
                Task::InvokeConst(call) => Some(call.source),
                Task::InvokeConstValue(call) => Some(call.source),
                Task::Control(
                    statements::Task::LoopBody(site, ..)
                    | statements::Task::Transfer(site, statements::Transfer::Continue),
                ) => Some(*site),
                _ => None,
            };
            if let Some(turn) = turn {
                self.turns += 1;
                if self.turns == 2_000_000
                    && self.checker.graph.has_source_sysroot()
                    && let query::Access::Query(checker) | query::Access::Complete(checker) =
                        &mut self.checker
                    && let Some(attributes) = &mut checker.attributes
                {
                    attributes.long_running_const_eval(checker.graph, source, turn)?;
                }
            }
            match task {
                Task::Associated(id, body, scope) => {
                    self.start_associated(id, source, body, scope)?;
                }
                Task::CompleteAssociated(id) => self.finish_associated(id)?,
                Task::CompleteInline(key) => self.finish_inline(key)?,
                Task::ValidateInline(site) => self.validate_inline_storage(site)?,
                Task::CompleteEnumRequirements(key) => self.finish_enum_requirements(key)?,
                Task::RestoreStaticReads(previous) => self.static_reads = previous,
                Task::RestoreMemorySource(previous) => self.memory_source = previous,
                Task::Need(key) => {
                    if let Some(value) = self.value(key) {
                        self.values.push(value);
                        continue;
                    }
                    if !self.active.insert(key) {
                        let cycle = match key {
                            Key::Variant(index) => {
                                self.checker.typed.aggregates.variants[index as usize].source
                            }
                            Key::Initializer(index) if self.resolving_pattern_range() => {
                                self.checker.typed.initializers[index].value
                            }
                            Key::Initializer(_) => source,
                            Key::Argument(_)
                            | Key::Inline(_)
                            | Key::Function(_)
                            | Key::Body { .. }
                            | Key::Associated(_) => {
                                unreachable!()
                            }
                        };
                        return Err(self
                            .checker
                            .error(cycle, "cycle in enum discriminant or constant dependencies"));
                    }
                    self.tasks.push(Task::Complete(key));
                    match key {
                        Key::Variant(index) => {
                            self.active_discriminants += 1;
                            let variant = &self.checker.typed.aggregates.variants[index as usize];
                            if let Some(expression) = variant.expression {
                                self.root(key, variant.source.child(expression))?;
                            } else {
                                let nominal =
                                    &self.checker.typed.aggregates.nominals[variant.owner as usize];
                                let first = nominal.variants.start;
                                if index == first {
                                    self.values.push(Value::scalar(0));
                                } else {
                                    self.tasks.push(Task::Implicit(
                                        nominal.repr.integer.unwrap_or(IntType::Isize),
                                        variant.source,
                                    ));
                                    self.tasks.push(Task::Need(Key::Variant(index - 1)));
                                }
                            }
                        }
                        Key::Initializer(index) => {
                            self.root(key, self.checker.typed.initializers[index].value)?;
                        }
                        Key::Argument(_)
                        | Key::Inline(_)
                        | Key::Function(_)
                        | Key::Body { .. }
                        | Key::Associated(_) => unreachable!(),
                    }
                }
                Task::Complete(key) => {
                    self.active.remove(&key);
                    let value = *self.values.last().ok_or(Missing("operand"))?;
                    match key {
                        Key::Variant(index) => {
                            self.active_discriminants -= 1;
                            self.variants.insert(index, value.bits().to_le_bytes());
                        }
                        Key::Initializer(index) => {
                            let init = self.checker.typed.initializers[index];
                            self.validate_retained_storage(init.value, init.ty, value)?;
                            self.products.share(value);
                            self.initializers.insert(index, value);
                        }
                        Key::Argument(_)
                        | Key::Inline(_)
                        | Key::Function(_)
                        | Key::Body { .. }
                        | Key::Associated(_) => unreachable!(),
                    }
                }
                Task::Layout(ty, site) => self.require_layout(ty, site)?,
                Task::LayoutComplete(ty) => {
                    self.active_layouts.remove(&ty);
                    self.complete_layouts.insert(ty);
                }
                Task::Discard => {
                    pop_value(&mut self.values)?;
                }
                Task::Eval(site) => {
                    if let Some(&target) = self.pointer_coercions.get(&site) {
                        let source = self.constant_type(site);
                        let target = self.instance.map_or(target, |instance| instance.ty(target));
                        self.tasks.push(Task::ConvertPointer(source, target));
                    }
                    if let Some(&count) = self.deref_coercions.get(&site) {
                        for _ in 0..count {
                            self.tasks.extend([
                                Task::Place(places::Task::Read(site)),
                                Task::Place(places::Task::Dereference(site)),
                            ]);
                        }
                    }
                    self.queue_value_adjustments(site)?;
                    if let Some((mutable, target)) = self.initial_reborrow(site)? {
                        self.tasks
                            .push(Task::Place(places::Task::Reborrow(site, mutable, target)));
                        self.place_expression(site, false)?;
                    } else {
                        self.eval(site)?;
                    }
                }
                Task::EvalUnadjusted(site) => self.eval(site)?,
                Task::Product(task) => self.product_task(&task)?,
                Task::Place(task) => self.place_task(&task, source)?,
                Task::Unary(site) => self.unary(site)?,
                Task::Binary(site) => self.binary(site, discriminant)?,
                Task::Cast(site) => self.cast(site)?,
                Task::ConvertPointer(source, target) => {
                    self.coerce_pointer(source, target)?;
                }
                Task::UnsizeValue(site, target, path) => {
                    self.unsize_wrapper_value(site, target, path)?;
                }
                Task::InvokeConst(call) => self.invoke_const(call, source)?,
                Task::InvokeConstValue(call) => self.invoke_const_value(call)?,
                Task::TupleClone(task) => self.clone_tuple_field(task)?,
                Task::SliceLength(site) => self.loaded_slice_length(site)?,
                Task::Control(task) => self.control_task(&task, source)?,
                Task::MatchConst(site) => self.match_const(site)?,
                Task::Select(site, yes, no, mark) => {
                    self.select_const_branch(site, yes, no, mark)?;
                }
                Task::Logical(site, op, rhs) => {
                    let lhs = pop_value(&mut self.values)?.bits();
                    if (lhs != 0) == (op == BinaryOp::And) {
                        self.tasks.push(Task::Eval(site.child(rhs)));
                    } else {
                        self.values.push(Value::scalar(lhs));
                    }
                }
                Task::Implicit(kind, site) => {
                    let previous = pop_value(&mut self.values)?.bits();
                    if previous == int_max(kind) {
                        return Err(self.checker.error(
                            site,
                            "implicit enum discriminant overflows its representation",
                        ));
                    }
                    self.values
                        .push(Value::scalar(previous.wrapping_add(1) & mask(kind)));
                }
                Task::EnumCast(from, to) => {
                    let discr = pop_value(&mut self.values)?.bits();
                    self.values
                        .push(Value::scalar(extend(discr, from) & mask(to)));
                }
            }
        }
        Ok(pop_value(&mut self.values)?)
    }

    fn retained_storage_bytes(&self) -> usize {
        self.products.storage_bytes()
            + self
                .pattern_borrows
                .as_ref()
                .map_or(0, |origins| origins.capacity() * size_of::<(u32, Site)>())
    }

    fn value(&self, key: Key) -> Option<Value> {
        match key {
            Key::Variant(index) => {
                let aggregates = &self.checker.typed.aggregates;
                let nominal =
                    &aggregates.nominals[aggregates.variants[index as usize].owner as usize];
                if nominal.discriminants.discr_start.is_some() {
                    Some(Value::scalar(aggregates.discriminant(index)))
                } else if nominal.discriminants.explicit {
                    self.variants
                        .get(&index)
                        .map(|&bytes| Value::scalar(u128::from_le_bytes(bytes)))
                } else {
                    Some(Value::scalar(u128::from(index - nominal.variants.start)))
                }
            }
            Key::Initializer(index) => self.initializers.get(&index).copied(),
            Key::Argument(_)
            | Key::Inline(_)
            | Key::Function(_)
            | Key::Body { .. }
            | Key::Associated(_) => unreachable!(),
        }
    }

    fn root(&mut self, key: Key, root: Site) -> Result<()> {
        self.require_facts(key)?;
        self.index_facts(key)?;
        let first_borrow = self.packed_borrows.len();
        self.validate(key, root)?;
        let static_reads = match key {
            Key::Initializer(index) => !matches!(
                self.checker.typed.initializers[index].kind,
                InitializerKind::Const,
            ),
            _ => false,
        };
        self.enter_static_read_context(static_reads);
        self.enter_memory_source(root);
        self.tasks.push(Task::Eval(root));
        self.queue_enum_requirements(key);
        if matches!(self.checker, query::Access::Query(_)) {
            self.tasks.extend(
                self.packed_borrows[first_borrow..]
                    .iter()
                    .rev()
                    .map(|&(site, ty, ..)| Task::Layout(ty, site)),
            );
        } else if let Some(layouts) = self.packed_layouts.get(&key) {
            self.tasks.extend(
                layouts
                    .iter()
                    .rev()
                    .map(|&(site, ty)| Task::Layout(ty, site)),
            );
        }
        Ok(())
    }

    fn enter_static_read_context(&mut self, allowed: bool) {
        if self.static_reads != allowed {
            self.tasks.push(Task::RestoreStaticReads(self.static_reads));
            self.static_reads = allowed;
        }
    }

    fn enter_memory_source(&mut self, source: Site) {
        if self.memory_source != Some(source) {
            self.tasks.push(Task::RestoreMemorySource(
                self.memory_source.replace(source),
            ));
        }
    }

    fn index_facts(&mut self, key: Key) -> FactResult<()> {
        if let Key::Function(def) = key
            && !self.indexed_functions.insert(def)
        {
            return Ok(());
        }
        if let Key::Body {
            index,
            context: BodyEvaluation::Inline,
        } = key
            && let Some(inline) = &mut self.inline
            && !inline.indexed_bodies.insert(index)
        {
            return Ok(());
        }
        let (range, early) = self.index_operations(key)?;
        let (scalars, adjustments) = if early {
            let facts = &self
                .checker
                .const_queries
                .as_ref()
                .ok_or(Missing("constant queries"))?
                .facts;
            (&facts.scalars, &facts.adjustments)
        } else {
            let typed = &self.checker.typed;
            (&typed.scalars, &typed.adjustments)
        };
        Self::index_scalars(&mut self.scalars, range.scalars, scalars);
        let mut offset = range.adjustments.start;
        for group in adjustments[range.adjustments.start as usize..range.adjustments.end as usize]
            .chunk_by(|a, b| a.0 == b.0)
        {
            let end = offset + output_index(group.len())?;
            let (count, typed) = group.iter().fold((0, false), |(count, typed), entry| {
                (
                    count + usize::from(matches!(entry.1, Adjustment::Dereference)),
                    typed || matches!(entry.1, Adjustment::DerefCall(_) | Adjustment::Unsize(_)),
                )
            });
            if typed || self.reborrows_mutable_reference(group[0].0, group[0].1) {
                self.value_adjustments
                    .get_or_insert_with(Box::default)
                    .insert(
                        group[0].0,
                        adjustment::AdjustmentRange {
                            start: offset,
                            end,
                            early,
                        },
                    );
            } else if count != 0 {
                self.deref_coercions
                    .insert(group[0].0, output_index(count)?);
            }
            offset = end;
            if let Some(&(site, _, target)) = group
                .iter()
                .find(|entry| matches!(entry.1, Adjustment::RawPointer))
            {
                self.pointer_coercions.insert(site, target);
            } else if let (site, Adjustment::Reborrow(_, ReborrowKind::Unsize), target) = group[0]
                && !self.mutable_reference_operand(site)
            {
                self.pointer_coercions.insert(site, target);
            }
        }
        Ok(())
    }

    fn index_scalars(index: &mut HashMap<Site, Scalar>, range: Range<u32>, scalars: &[Scalar]) {
        let scalars = &scalars[range.start as usize..range.end as usize];
        if scalars
            .first()
            .is_some_and(|scalar| !index.contains_key(&scalar.site))
        {
            index.extend(scalars.iter().map(|scalar| (scalar.site, *scalar)));
        }
    }

    fn has_path_scalar(&mut self, key: Key, site: Site) -> FactResult<bool> {
        if self.scalars.contains_key(&site) {
            return Ok(true);
        }
        if self
            .checker
            .references
            .get(&site)
            .is_some_and(|&def| self.checker.typed.traits.constant_owner(def).is_none())
        {
            return Ok(false);
        }
        let (range, early) = self.range(key)?;
        let scalars = if early {
            &self
                .checker
                .const_queries
                .as_ref()
                .ok_or(Missing("constant queries"))?
                .facts
                .scalars
        } else {
            &self.checker.typed.scalars
        };
        Self::index_scalars(&mut self.scalars, range.scalars, scalars);
        Ok(self.scalars.contains_key(&site))
    }

    fn body_range(&self, index: u32) -> ConstantRange {
        let offsets = &self.checker.typed.body_facts;
        ConstantRange::new(offsets[index as usize], offsets[index as usize + 1])
    }

    fn range(&self, key: Key) -> FactResult<(ConstantRange, bool)> {
        if let Key::Body { index, .. } = key {
            return Ok((self.body_range(index), false));
        }
        if let Some(range) = self.checker.const_facts.get(key) {
            return Ok((range.clone(), false));
        }
        self.query_range(key)
    }

    fn index_operations(&mut self, key: Key) -> FactResult<(ConstantRange, bool)> {
        let (facts, early) = self.range(key)?;
        let range = &facts.operations;
        let operations = if early {
            &self
                .checker
                .const_queries
                .as_ref()
                .ok_or(Missing("constant queries"))?
                .facts
                .operations
        } else {
            &self.checker.typed.operations
        };
        let operations = &operations[range.start as usize..range.end as usize];
        if let Some(&(first, _)) = operations.first()
            && !self.operations.contains_key(&first)
        {
            self.operations.extend(operations.iter().copied());
        }
        Ok((facts, early))
    }

    fn non_const_call(&self, source: Site, context: Option<BodyEvaluation>) -> ExpansionError {
        let message = if context == Some(BodyEvaluation::ConstFunction) {
            "non-const calls are not allowed in const functions"
        } else {
            "non-const calls are not allowed in constant initializers"
        };
        self.checker.error(source, message)
    }

    fn prepare_validation_root(&mut self, key: Key, root: Site) -> Result<bool> {
        if let Key::Function(def) = key
            && self.const_panic_hook(def)
        {
            // Constant calls execute the language hook. The checked source
            // body implements the runtime panic path.
            return Ok(false);
        }
        let repeated = matches!(
            key,
            Key::Initializer(_) | Key::Variant(_) | Key::Function(_)
        ) && !self.checked_roots.insert(root);
        if !repeated {
            self.require_facts(key)?;
        }
        if matches!(key, Key::Function(_)) {
            self.index_facts(key)?;
        } else if !repeated {
            self.index_operations(key)?;
        }
        Ok(!repeated)
    }

    fn validation_syntax(&mut self, site: Site, usage: Use) -> Result<(Syntax, Use)> {
        let syntax = self.checker.syntax(site);
        // The worklist is depth first. An inline constant owns all
        // children pushed above its pending siblings, including any
        // nested constants, but never a sibling or a later callee.
        let pending = self.syntax.len();
        if self
            .inline_validation_base
            .is_some_and(|base| pending < base)
        {
            self.inline_validation_base = None;
        }
        if matches!(syntax, Syntax::Block(BlockFlavor::Const, ..)) {
            self.inline_validation_base.get_or_insert(pending);
        }
        let usage = if usage == Use::Value && self.initial_reborrow(site)?.is_some() {
            Use::Place
        } else {
            usage.at(syntax)
        };
        Ok((syntax, usage))
    }

    fn validate(&mut self, key: Key, root: Site) -> Result<()> {
        let mut promotion_no_drop = HashSet::default();
        self.eligibility.push((key, root));
        while let Some((key, root)) = self.eligibility.pop() {
            if !self.prepare_validation_root(key, root)? {
                continue;
            }
            let context = match key {
                Key::Body { context, .. } => Some(context),
                Key::Function(_) => Some(BodyEvaluation::ConstFunction),
                _ => None,
            };
            let promotion = matches!(
                context,
                Some(
                    BodyEvaluation::RuntimePromotion
                        | BodyEvaluation::ConstPromotion
                        | BodyEvaluation::StaticPromotion
                )
            );
            let runtime = context == Some(BodyEvaluation::RuntimePromotion);
            let loan_runtime = runtime && self.checker.flow.loans;
            let mut indexed_extensions = false;
            self.inline_validation_base = None;
            self.syntax.push((root, Use::Value));
            while let Some((site, usage)) = self.syntax.pop() {
                let child = |node| (site.child(node), Use::Value);
                let place = |node| (site.child(node), Use::Place);
                let (syntax, usage) = self.validation_syntax(site, usage)?;
                self.validate_deref_coercion_calls(site, root, key, promotion, context)?;
                if promotion
                    && self.lifetimes.has_destructors
                    && self.promotion_may_drop(site, &mut promotion_no_drop)
                {
                    return Err(self.destruction_error(site));
                }
                if !promotion
                    && self.checker.for_lowir
                    && self.validate_statement(root, site, usage, syntax)?
                {
                    continue;
                }
                match syntax {
                    Syntax::Literal(_) | Syntax::LayoutOffset(..) => {}
                    Syntax::Path(..) | Syntax::Qualified(..)
                        if self.has_path_scalar(key, site)? => {}
                    Syntax::ConstClosure(inner) if !promotion => self.syntax.push(child(inner)),
                    Syntax::Closure { .. } if self.eligible_closure_formation(site, promotion) => {
                        self.outcome.symbolic |= self.outcome.deferred
                            && self
                                .checker
                                .typed
                                .types
                                .has_parameters(self.constant_type(site));
                    }
                    Syntax::Name | Syntax::Path(..) | Syntax::Qualified(..) => {
                        self.validate_path_use(
                            key,
                            root,
                            site,
                            usage,
                            syntax,
                            (context, promotion, loan_runtime),
                        )?;
                    }
                    Syntax::Group(inner) | Syntax::Attributed(_, _, inner) => {
                        self.syntax.push((site.child(inner), usage));
                    }
                    Syntax::Cast(inner, _) => {
                        if !promotion {
                            self.record_enum_cast(key, site, site.child(inner));
                        }
                        if matches!(
                            self.operations.get(&site),
                            Some(Operation::Cast(
                                Cast::PointerToInteger | Cast::FunctionToInteger,
                                ..
                            ))
                        ) {
                            return Err(self.checker.error(
                                if matches!(key, Key::Function(_)) {
                                    root
                                } else {
                                    site
                                },
                                "pointers cannot be cast to integers during const eval",
                            ));
                        }
                        self.syntax.push(child(inner));
                    }
                    Syntax::Unary(UnaryOp::Negate | UnaryOp::Not, operand)
                        if self.operator_call_kind(site).is_some() =>
                    {
                        self.validate_const_operator(
                            site,
                            &[operand],
                            (key, root),
                            (promotion, context),
                        )?;
                    }
                    Syntax::Binary(op, left, right)
                        if op.kind.precedence() != crate::syntax::ASSIGNMENT
                            && self.operator_call_kind(site).is_some() =>
                    {
                        self.validate_const_operator(
                            site,
                            &[left, right],
                            (key, root),
                            (promotion, context),
                        )?;
                    }
                    Syntax::Index(base, index)
                        if let Some(&Operation::IndexCall(item, ..)) =
                            self.operations.get(&site) =>
                    {
                        self.validate_const_index(
                            site,
                            (base, index, item),
                            (root, key),
                            (promotion, context),
                        )?;
                    }
                    Syntax::Index(..)
                        if !runtime
                            && matches!(
                                self.operations.get(&site),
                                Some(Operation::IndexRange(..))
                            ) =>
                    {
                        return Err(self.non_const_call(root, context));
                    }
                    Syntax::Unary(..) | Syntax::Binary(..)
                        if matches!(
                            self.operations.get(&site),
                            Some(Operation::OperatorCall(..))
                        ) =>
                    {
                        return Err(self.non_const_call(root, context));
                    }
                    Syntax::Unary(UnaryOp::Not | UnaryOp::Negate, inner) => {
                        self.syntax.push(child(inner));
                    }
                    Syntax::Unary(UnaryOp::RawConst | UnaryOp::RawMut, inner) => {
                        if let Some(pointer) = self.readdressed_pointer(site, site.child(inner)) {
                            self.syntax.push((pointer, Use::Value));
                        } else {
                            self.syntax.push(place(inner));
                        }
                    }
                    Syntax::Unary(UnaryOp::Borrow, inner) => {
                        let operand = site.child(inner);
                        if let Some(base) = self.owned_drop_base(key, operand)? {
                            if !indexed_extensions {
                                self.extending_destructor_borrows.clear();
                                let mut extending =
                                    std::mem::take(&mut self.extending_destructor_borrows);
                                let mut work = std::mem::take(&mut self.extension_work);
                                self.extended_initializer_borrows(root, &mut extending, &mut work);
                                self.extending_destructor_borrows = extending;
                                self.extension_work = work;
                                indexed_extensions = true;
                            }
                            let extended = (matches!(key, Key::Initializer(_))
                                || context == Some(BodyEvaluation::ExtendedInitializer))
                                && self.extending_destructor_borrows.contains(&operand);
                            // A temporary passed by reference can have a
                            // drop type with no active destructor, just as
                            // when the same constructor is promoted.
                            if !extended && self.promotion_may_drop(base, &mut HashSet::default()) {
                                return Err(self.destruction_error(base));
                            }
                        }
                        self.validate_const_borrow(key, site, operand)?;
                        self.syntax.push(place(inner));
                    }
                    Syntax::Unary(UnaryOp::Deref, inner)
                        if !promotion || loan_runtime && usage == Use::Place =>
                    {
                        if usage == Use::Value {
                            self.validate_const_read(key, places::Access::Borrowed, site)?;
                        }
                        let overloaded =
                            self.validate_projection_calls(site, root, key, promotion, context)?;
                        self.syntax.push(
                            if overloaded || self.mutable_reference_operand(site.child(inner)) {
                                place(inner)
                            } else {
                                child(inner)
                            },
                        );
                    }
                    Syntax::Unary(UnaryOp::BorrowMut, inner)
                        if !promotion && self.checker.for_lowir =>
                    {
                        self.validate_const_borrow(key, site, site.child(inner))?;
                        self.syntax.push(place(inner));
                    }
                    Syntax::Unary(UnaryOp::BorrowMut, _) => {
                        return Err(self.checker.error(
                            site,
                            "mutable constant references require constant memory semantics",
                        ));
                    }
                    Syntax::Binary(op, left, right)
                        if op.kind.precedence() != crate::syntax::ASSIGNMENT
                            && !(promotion && matches!(op.kind, BinaryOp::And | BinaryOp::Or)) =>
                    {
                        if matches!(self.operations.get(&site), Some(Operation::Binary(_, ty, _))
                            if matches!(self.checker.typed.types.get(*ty), Shape::Pointer(..)))
                        {
                            return Err(self.checker.error(
                                if matches!(key, Key::Function(_)) {
                                    root
                                } else {
                                    site
                                },
                                POINTER_COMPARISON,
                            ));
                        }
                        if loan_runtime
                            && matches!(op.kind, BinaryOp::Div | BinaryOp::Rem)
                            && let Shape::Primitive(Primitive::Integer(kind)) =
                                self.checker.typed.types.get(self.constant_type(site))
                        {
                            self.loan_promotion_checks
                                .push(promotion::RuntimeCheck::Divisor {
                                    kind,
                                    left: site.child(left),
                                    right: site.child(right),
                                });
                        }
                        self.queue_binary_validation(site, op.kind, left, right, usage);
                    }
                    Syntax::Block(
                        BlockFlavor::Plain | BlockFlavor::Unsafe | BlockFlavor::Const,
                        statements,
                        Some(tail),
                    )
                    | Syntax::Expansion(statements, Some(tail))
                        if runtime
                            || self
                                .checker
                                .children(site, statements)
                                .all(|child| !self.checker.active(child)) =>
                    {
                        let usage = if matches!(syntax, Syntax::Expansion(..)) {
                            usage
                        } else {
                            Use::Value
                        };
                        self.syntax.push((site.child(tail), usage));
                    }
                    Syntax::If(condition, yes, no) if !promotion => {
                        self.syntax.extend(no.map(child));
                        self.syntax
                            .extend([child(yes), (site.child(condition), Use::Guard)]);
                    }
                    Syntax::Match(..) | Syntax::LetCondition(..)
                        if !promotion
                            && self.checker.for_lowir
                            && self.validate_const_pattern_expression(
                                key, root, site, syntax, usage,
                            )? => {}
                    Syntax::Range(inclusive, start, end) if self.checker.for_lowir => {
                        if inclusive && start.is_some() && end.is_some() {
                            self.validate_const_range(key, root, site, promotion, context)?;
                        }
                        self.syntax
                            .extend([end, start].into_iter().flatten().map(child));
                    }
                    Syntax::Call(..) | Syntax::MethodCall(..) | Syntax::GenericMethodCall(..) => {
                        self.validate_invocation(site, syntax, (key, root), (promotion, context))?;
                    }
                    Syntax::For(..) => return Err(self.non_const_call(root, context)),
                    Syntax::Struct(_, fields, rest) => {
                        let rest = self.update_base(key, site, fields, rest, loan_runtime)?;
                        self.syntax.extend(
                            self.checker
                                .children(site, fields)
                                .filter_map(|site| self.checker.graph.unwrapped(site))
                                .map(|field| {
                                    let Syntax::FieldInit(_, value) = self.checker.syntax(field)
                                    else {
                                        unreachable!()
                                    };
                                    (field.child(value), Use::Value)
                                }),
                        );
                        self.syntax.extend(rest.map(place));
                    }
                    Syntax::Tuple(children) | Syntax::Array(children) => {
                        self.syntax.extend(
                            self.checker
                                .children(site, children)
                                .filter_map(|site| self.checker.graph.unwrapped(site))
                                .map(|site| (site, Use::Value)),
                        );
                    }
                    Syntax::Repeat(value, _) => {
                        self.validate_repeat_operand(key, root, site, value, loan_runtime)?;
                    }
                    Syntax::Field(base, _) | Syntax::Index(base, _)
                        if !promotion || !self.checker.typed.autoderefs.contains_key(&site) =>
                    {
                        if self.checker.typed.autoderefs.contains_key(&site) {
                            self.validate_projection_calls(site, root, key, promotion, context)?;
                        }
                        if usage == Use::Value {
                            if let Some(base) = self.owned_drop_base(key, site)?
                                && !self.moves_all_drop_fields(site, base)
                            {
                                return Err(self.destruction_error(base));
                            }
                            self.validate_const_read(key, self.const_access(site), site)?;
                        }
                        if let Syntax::Index(_, index) = syntax {
                            if loan_runtime
                                && !matches!(
                                    self.operations.get(&site),
                                    Some(Operation::IndexRange(..))
                                )
                                && let Shape::Array(_, length) = self
                                    .checker
                                    .typed
                                    .types
                                    .get(self.constant_type(site.child(base)))
                            {
                                self.loan_promotion_checks
                                    .push(promotion::RuntimeCheck::Index {
                                        index: site.child(index),
                                        length: super::store::array_length(length),
                                    });
                            }
                            self.syntax.push(child(index));
                        }
                        self.syntax.push(place(base));
                    }
                    Syntax::Block(BlockFlavor::Plain, statements, None)
                        if runtime
                            || self
                                .checker
                                .children(site, statements)
                                .all(|site| !self.checker.active(site)) => {}

                    _ => {
                        return Err(self
                            .checker
                            .error(site, "constant expression requires a later assignment"));
                    }
                }
            }
        }
        Ok(())
    }

    fn validate_path_use(
        &mut self,
        key: Key,
        root: Site,
        site: Site,
        usage: Use,
        syntax: Syntax,
        (context, promotion, loan_runtime): (Option<BodyEvaluation>, bool, bool),
    ) -> Result<()> {
        match syntax {
            Syntax::Name | Syntax::Path(..) | Syntax::Qualified(..)
                if (loan_runtime || context == Some(BodyEvaluation::ExtendedInitializer))
                    && self.outcome.deferred
                    && self.const_parameter_at(site).is_some() =>
            {
                self.outcome.symbolic = true;
            }
            Syntax::Name | Syntax::Path(..) | Syntax::Qualified(..)
                if self.function_item(site) || self.imported_constant(site).is_some() =>
            {
                // A function named with a template's parameters is a
                // different function in each instance. A value that holds
                // it, even as a pointer whose type has no parameters, belongs
                // to the instance's evaluation.
                self.outcome.symbolic |= self.outcome.deferred
                    && self.function_item(site)
                    && self
                        .checker
                        .typed
                        .types
                        .has_parameters(self.constant_type(site));
            }
            Syntax::Name | Syntax::Path(..) | Syntax::Qualified(..)
                if !promotion && let Some(def) = self.const_local_definition(site) =>
            {
                if context == Some(BodyEvaluation::Inline) {
                    self.validate_inline_local(root, site, def)?;
                }
            }
            Syntax::Name | Syntax::Path(..) | Syntax::Qualified(..)
                if matches!(
                    context,
                    Some(BodyEvaluation::ConstFunction | BodyEvaluation::Inline)
                ) && self.const_parameter_at(site).is_some() => {}
            Syntax::Name | Syntax::Path(..) | Syntax::Qualified(..)
                if self.symbolic_associated_path(key, site) => {}
            Syntax::Name | Syntax::Path(..) | Syntax::Qualified(..)
                if let Some((_, info)) = self.imported_static(site) =>
            {
                if matches!(
                    context,
                    Some(BodyEvaluation::RuntimePromotion | BodyEvaluation::ConstPromotion)
                ) {
                    return Err(self
                        .checker
                        .error(site, "promotion cannot access static storage here"));
                }
                if usage == Use::Value {
                    self.check_read(places::Access::Static, info.ty, site)?;
                }
            }
            Syntax::Name | Syntax::Path(..) | Syntax::Qualified(..) => {
                if let Err(initializer) = self.path(site)? {
                    let init = self.checker.typed.initializers[initializer];
                    if matches!(init.kind, InitializerKind::Static) {
                        if matches!(
                            context,
                            Some(BodyEvaluation::RuntimePromotion | BodyEvaluation::ConstPromotion)
                        ) {
                            return Err(self
                                .checker
                                .error(site, "promotion cannot access static storage here"));
                        }
                        if usage == Use::Value {
                            self.check_read(places::Access::Static, init.ty, init.value)?;
                        }
                    }
                    self.eligibility
                        .push((Key::Initializer(initializer), init.value));
                }
            }
            _ => unreachable!(),
        }
        Ok(())
    }

    fn validate_repeat_operand(
        &mut self,
        key: Key,
        root: Site,
        site: Site,
        value: NodeId,
        loan_runtime: bool,
    ) -> Result<()> {
        let empty = matches!(
            self.checker.typed.types.get(self.constant_type(site)),
            Shape::Array(_, [0, 0])
        );
        // A runtime empty repeat can promote its backing
        // storage. Its operand and cleanup still run in the body.
        if empty && loan_runtime {
            return Ok(());
        }
        if empty
            && self
                .checker
                .typed
                .types
                .needs_drop(self.constant_type(site.child(value)))
        {
            self.index_operations(key)?;
            if !matches!(self.operations.get(&site), Some(Operation::ConstantRepeat)) {
                return Err(if matches!(key, Key::Function(_)) {
                    self.checker
                        .error(root, "constant evaluation cannot run destructors")
                } else {
                    self.destruction_error(site.child(value))
                });
            }
            return Ok(());
        }
        self.syntax.push((site.child(value), Use::Value));
        Ok(())
    }

    fn effectful_callee(&self, mut callee: Site) -> bool {
        loop {
            match self.checker.syntax(callee) {
                Syntax::Group(inner) | Syntax::Attributed(_, _, inner) => {
                    callee = callee.child(inner);
                }
                Syntax::Block(BlockFlavor::Plain, statements, tail)
                | Syntax::Expansion(statements, tail) => {
                    if self
                        .checker
                        .children(callee, statements)
                        .any(|site| self.checker.active(site))
                    {
                        return true;
                    }
                    let Some(tail) = tail else {
                        return false;
                    };
                    callee = callee.child(tail);
                }
                _ => return false,
            }
        }
    }

    fn validate_product_call(&mut self, callee: Site, site: Site, args: Children) -> Result<()> {
        if self.effectful_callee(callee) {
            return Err(self.checker.error(
                callee,
                "non-const calls are not allowed in constant initializers",
            ));
        }
        if self.library_record_call(callee).is_none() {
            self.syntax.push((callee, Use::Value));
        }
        self.syntax.extend(
            self.checker
                .children(site, args)
                .filter_map(|site| self.checker.graph.unwrapped(site))
                .map(|site| (site, Use::Value)),
        );
        Ok(())
    }

    fn imported_constant(&self, site: Site) -> Option<DefId> {
        let &def = self.checker.references.get(&site)?;
        self.checker.typed.has_imported_constant(def).then_some(def)
    }

    fn imported_static(&self, site: Site) -> Option<(DefId, ImportedStatic)> {
        let &def = self.checker.references.get(&site)?;
        Some((def, *self.checker.typed.imported_statics.get(&def)?))
    }

    fn read_imported_static(&mut self, def: DefId, site: Site) -> Result<Value> {
        let info = self.checker.typed.imported_statics[&def];
        if matches!(info.value, ImportedStaticValue::Foreign) {
            return Err(self.checker.error(
                site,
                "foreign static value is unavailable during constant evaluation",
            ));
        }
        if info.mutable && !self.static_reads {
            return Err(self.checker.error(
                site,
                "constant execution cannot read mutable static storage",
            ));
        }
        if info.ty == store::UNIT {
            return Ok(self.products.storage(false).pack(None, std::iter::empty()));
        }
        if let ImportedStaticValue::Scalar(bits) = info.value {
            return Ok(Value::Scalar(bits));
        }
        if self.checker.typed.imported_value_graphs.contains_key(&def) {
            return self.metadata_constant(site, def);
        }
        Err(self
            .checker
            .error(site, "imported static has no retained constant value"))
    }

    fn imported_constant_value(&mut self, value: TypedValue) -> Value {
        if value.ty == store::UNIT {
            // Constant patterns consume the retained product arena.
            self.products.storage(false).pack(None, std::iter::empty())
        } else {
            value.value
        }
    }

    fn path(&self, site: Site) -> Result<std::result::Result<u32, usize>> {
        let Some(&def) = self.checker.references.get(&site) else {
            return Err(self
                .checker
                .error(site, "constant expression requires a constant or variant"));
        };
        let typed = &self.checker.typed;
        if let Some(&(_, variant)) = typed.aggregates.constructors.get(&def) {
            use crate::syntax::items::Shape as Form;
            if matches!(
                typed.aggregates.variants[variant as usize].form,
                Form::Unit | Form::Tuple
            ) {
                return Ok(Ok(variant));
            }
        }
        if let Ok(index) = typed
            .initializers
            .binary_search_by_key(&def, |initializer| initializer.def)
            && (self.checker.for_lowir
                || !matches!(typed.initializers[index].kind, InitializerKind::StaticMut))
        {
            return Ok(Err(index));
        }
        Err(self.checker.error(
            site,
            "constant expression requires a constant or eligible immutable static",
        ))
    }

    fn const_parameter_at(&self, site: Site) -> Option<DefId> {
        let &def = self.checker.references.get(&site)?;
        let definition = self.checker.graph.def(def);
        (definition.kind == crate::names::Kind::Generic && definition.namespace == Namespace::Value)
            .then_some(def)
    }

    fn const_instance_value(&mut self, site: Site) -> Option<Value> {
        let def = self.const_parameter_at(site)?;
        if let Some(argument) = self.associated_parameter(def) {
            return self.bound_const_argument(argument);
        }
        if self.active_associated() {
            return None;
        }
        let instance = self.instance?;
        Some(match instance.constant(def).ok()? {
            instances::InstanceConstant::Scalar(id) => {
                Value::Scalar(self.checker.typed.scalars[id as usize].bits)
            }
            instances::InstanceConstant::Variant(variant) => Value::Variant(variant),
            instances::InstanceConstant::Aggregate(id) => self.argument_value(id)?,
        })
    }

    fn bound_const_argument(
        &mut self,
        argument: declarations::generics::ConstArgument,
    ) -> Option<Value> {
        use declarations::generics::ConstArgument;
        Some(match argument {
            ConstArgument::Scalar { bits, .. } => Value::Scalar(bits),
            ConstArgument::Variant { ty, ordinal } => {
                Value::Variant(self.checker.typed.const_unit_variant(ty, ordinal)?)
            }
            ConstArgument::Aggregate { value, .. } => self.argument_value(value)?,
            ConstArgument::Parameter(_) | ConstArgument::Infer(_) => unreachable!(),
        })
    }

    fn function_item(&self, site: Site) -> bool {
        self.checker
            .references
            .get(&site)
            .is_some_and(|&def| self.checker.graph.def(def).kind == crate::names::Kind::Function)
    }

    fn eval(&mut self, site: Site) -> Result<()> {
        let child = |node| Task::Eval(site.child(node));
        if self.push_const_capture_place(site)? {
            self.tasks.push(Task::Place(places::Task::Read(site)));
            return Ok(());
        }
        match self.checker.syntax(site) {
            Syntax::ConstClosure(closure) => self.tasks.push(child(closure)),
            Syntax::Closure { .. } => {
                let ty = self.specialized_constant_type(site)?;
                self.evaluate_closure_formation(site, ty)?;
            }
            Syntax::Literal(literal) => {
                let value = if let Some(scalar) = self.scalars.get(&site) {
                    Value::Scalar(scalar.bits)
                } else {
                    let referent = match self.checker.typed.types.get(self.constant_type(site)) {
                        Shape::Reference(_, _, ty) => Some(ty),
                        _ => None,
                    };
                    self.checker.literal(site, literal, |literal| {
                        let Some((bytes, is_c_string)) = literal.text_bytes() else {
                            return Err(self
                                .checker
                                .error(site, "constant scalar literal has no checked value"));
                        };
                        let backing = if is_c_string {
                            Some(
                                referent
                                    .and_then(|ty| {
                                        self.checker.typed.byte_slice_backing(ty, bytes.len())
                                    })
                                    .and_then(|shape| self.checker.typed.types.find_shape(shape))
                                    .ok_or_else(|| {
                                        self.checker
                                            .error(site, "C string has no checked byte storage")
                                    })?,
                            )
                        } else {
                            referent
                        };
                        Ok(self
                            .products
                            .storage(self.active.is_empty() && !self.retaining_promotion)
                            .text_literal(&bytes, backing))
                    })?
                };
                self.values.push(value);
            }
            Syntax::Name | Syntax::Path(..) | Syntax::Qualified(..)
                if let Some(value) = self.local_constant(site) =>
            {
                if matches!(value, Value::Unfilled) {
                    return Err(self.checker.error(
                        self.const_callable_body().unwrap_or(site),
                        "local may be uninitialized at this read",
                    ));
                }
                let value = if let Value::Image(id) = value {
                    let ty = self.specialized_constant_type(site)?;
                    self.demand_image_value(id, ty, site)?
                } else {
                    value
                };
                self.products.share(value);
                if self.const_value_moves(site, self.constant_type(site))? {
                    let slot = self.local_slot(site).ok_or(Missing("local slot"))?;
                    self.metadata_store_slot(slot, Value::Unfilled)?;
                }
                self.values.push(value);
            }
            Syntax::Name | Syntax::Path(..) | Syntax::Qualified(..)
                if let Some(value) = self.const_instance_value(site) =>
            {
                self.values.push(value);
            }
            Syntax::Path(..) | Syntax::Qualified(..)
                if let Some(scalar) = self.scalars.get(&site) =>
            {
                self.values.push(Value::Scalar(scalar.bits));
            }
            Syntax::Name | Syntax::Path(..) | Syntax::Qualified(..) if self.function_item(site) => {
                let ty = self.specialized_constant_type(site)?;
                let Shape::Item(def, _, arguments, ..) = self.checker.typed.types.get(ty) else {
                    unreachable!();
                };
                self.values.push(
                    if arguments == store::List::EMPTY
                        && self.checker.graph.atomic_op(def).is_none()
                    {
                        Value::Function(def)
                    } else {
                        Value::SpecializedFunction(ty)
                    },
                );
            }
            Syntax::Name | Syntax::Path(..) | Syntax::Qualified(..)
                if self.queue_associated_use(site)? => {}
            Syntax::Name | Syntax::Path(..) | Syntax::Qualified(..)
                if self.const_parameter_at(site).is_some() =>
            {
                return Err(self
                    .checker
                    .error(site, "constant value retains an unresolved const parameter"));
            }
            Syntax::Name | Syntax::Path(..) | Syntax::Qualified(..)
                if let Some(def) = self.imported_constant(site) =>
            {
                let value = self.metadata_constant(site, def)?;
                self.values.push(value);
            }
            Syntax::Name | Syntax::Path(..) | Syntax::Qualified(..)
                if let Some((def, _)) = self.imported_static(site) =>
            {
                let value = self.read_imported_static(def, site)?;
                self.values.push(value);
            }
            Syntax::Name | Syntax::Path(..) | Syntax::Qualified(..) => match self.path(site)? {
                Ok(variant) => {
                    let value = if matches!(
                        self.checker.typed.aggregates.variants[variant as usize].form,
                        crate::syntax::items::Shape::Tuple
                    ) {
                        let ty = self.specialized_constant_type(site)?;
                        let Shape::Item(def, _, arguments, ..) = self.checker.typed.types.get(ty)
                        else {
                            unreachable!()
                        };
                        if arguments == store::List::EMPTY {
                            Value::Constructor(variant, def)
                        } else {
                            Value::SpecializedFunction(ty)
                        }
                    } else {
                        Value::Variant(variant)
                    };
                    self.values.push(value);
                }
                Err(initializer) => {
                    let typed = &self.checker.typed;
                    let init = typed.initializers[initializer];
                    self.check_static_read(site, init, false)?;
                    if matches!(
                        init.kind,
                        InitializerKind::Static | InitializerKind::StaticMut
                    ) {
                        self.check_read(places::Access::Static, init.ty, init.value)?;
                    }
                    self.tasks.push(Task::Need(Key::Initializer(initializer)));
                }
            },
            Syntax::Call(receiver, args)
            | Syntax::MethodCall(receiver, _, args)
            | Syntax::GenericMethodCall(receiver, _, args)
                if let Some(call) = self.const_call(site, site.child(receiver)) =>
            {
                self.queue_const_call(site.child(receiver), call, args)?;
            }
            Syntax::Call(callee, args)
                if let Some(call) = self.const_value_call(site, site.child(callee)) =>
            {
                self.queue_const_value_call(call, args);
            }
            Syntax::Unary(UnaryOp::Negate | UnaryOp::Not, operand)
                if let Some(kind) = self.operator_call_kind(site) =>
            {
                self.queue_const_operator(site, kind, &[operand])?;
            }
            Syntax::Binary(op, left, right)
                if op.kind.precedence() != crate::syntax::ASSIGNMENT
                    && let Some(kind) = self.operator_call_kind(site) =>
            {
                self.queue_const_operator(site, kind, &[left, right])?;
            }
            Syntax::Range(true, Some(start), Some(end))
                if let Some(call) = self.const_range_call(site) =>
            {
                self.tasks.extend([
                    Task::InvokeConst(call),
                    Task::Eval(site.child(end)),
                    Task::Eval(site.child(start)),
                ]);
            }
            Syntax::Match(input, _) => self.tasks.extend([
                Task::MatchConst(site),
                Task::Place(places::Task::Eval(site.child(input))),
            ]),
            Syntax::Call(..)
            | Syntax::Struct(..)
            | Syntax::Range(..)
            | Syntax::Tuple(_)
            | Syntax::Array(_)
            | Syntax::Repeat(..) => self.product_expression(site)?,
            Syntax::Field(..) | Syntax::Index(..) | Syntax::Unary(UnaryOp::Deref, _) => {
                self.tasks.extend([
                    Task::Place(places::Task::Read(site)),
                    Task::Place(places::Task::Eval(site)),
                ]);
            }
            Syntax::Unary(UnaryOp::RawConst | UnaryOp::RawMut, inner)
                if let Some(pointer) = self.readdressed_pointer(site, site.child(inner)) =>
            {
                self.tasks.push(Task::Eval(pointer));
            }
            Syntax::Unary(
                op @ (UnaryOp::Borrow | UnaryOp::BorrowMut | UnaryOp::RawConst | UnaryOp::RawMut),
                inner,
            ) => {
                let mutable = matches!(op, UnaryOp::BorrowMut | UnaryOp::RawMut);
                self.tasks.extend([
                    Task::Place(places::Task::Borrow {
                        source: site,
                        operand: site.child(inner),
                        mutable,
                    }),
                    Task::Place(places::Task::Eval(site.child(inner))),
                ]);
            }
            Syntax::Group(inner) | Syntax::Attributed(_, _, inner) => self.tasks.push(child(inner)),
            Syntax::LayoutOffset(owner, _) => self.syntax_offset(site, site.child(owner))?,
            Syntax::Block(_, _, tail) | Syntax::Expansion(_, tail)
                if self.runtime_promotion && self.active.is_empty() =>
            {
                if let Some(tail) = tail {
                    self.tasks.push(child(tail));
                } else {
                    self.push_const_unit();
                }
            }
            Syntax::Block(flavor, statements, tail) => {
                if matches!(flavor, BlockFlavor::Const) {
                    self.enter_static_read_context(false);
                    self.enter_memory_source(site);
                    if self.inline_block(site)? {
                        return Ok(());
                    }
                }
                self.queue_block(site, statements, tail);
            }
            Syntax::Expansion(statements, tail) => self.queue_block(site, statements, tail),
            Syntax::Unary(_, inner) => self.tasks.extend([Task::Unary(site), child(inner)]),
            Syntax::Cast(inner, _) => self.tasks.extend([Task::Cast(site), child(inner)]),
            Syntax::Binary(op, lhs, rhs) => {
                if op.kind.precedence() == crate::syntax::ASSIGNMENT {
                    self.queue_assignment(site, site.child(lhs), site.child(rhs));
                } else if matches!(op.kind, BinaryOp::And | BinaryOp::Or) {
                    self.tasks
                        .extend([Task::Logical(site, op.kind, rhs), child(lhs)]);
                } else {
                    self.tasks
                        .extend([Task::Binary(site), child(rhs), child(lhs)]);
                }
            }
            Syntax::If(condition, yes, no) => self.tasks.extend([
                Task::Select(site, yes, no, self.pattern_binding_mark()),
                child(condition),
            ]),
            Syntax::LetCondition(_, input) => {
                let pattern = self.const_condition(site).ok_or_else(|| {
                    self.checker
                        .error(site, "constant condition requires a checked pattern")
                })?;
                self.tasks.extend([
                    Task::Control(statements::Task::LetCondition(pattern, site)),
                    Task::Place(places::Task::Eval(site.child(input))),
                ]);
            }
            _ => self.eval_control(site)?,
        }
        Ok(())
    }

    fn variant_kind(&self, variant: u32) -> IntType {
        let aggregates = &self.checker.typed.aggregates;
        aggregates.nominals[aggregates.variants[variant as usize].owner as usize]
            .repr
            .integer
            .unwrap_or(IntType::Isize)
    }

    fn primitive(&self, ty: TypeId) -> Primitive {
        let Shape::Primitive(primitive) = self.checker.typed.types.get(ty) else {
            unreachable!()
        };
        primitive
    }

    fn unary(&mut self, site: Site) -> Result<()> {
        let Operation::Unary(op, ty, literal) = self.operations[&site] else {
            unreachable!()
        };
        let value = pop_value(&mut self.values)?.bits();
        let result = self.scalar_unary(site, (op, ty, literal), value)?;
        self.values.push(Value::scalar(result));
        Ok(())
    }

    fn scalar_unary(
        &self,
        site: Site,
        (op, ty, literal): (UnaryOp, TypeId, bool),
        value: u128,
    ) -> Result<u128> {
        Ok(match self.primitive(ty) {
            Primitive::Bool => value ^ 1,
            Primitive::Float(kind) => value ^ (1 << (float_width(kind) - 1)),
            Primitive::Integer(kind) => integer_unary(
                op,
                kind,
                value,
                literal || self.retaining_promotion && self.instance.is_some(),
            )
            .ok_or_else(|| {
                self.checker.error(
                    site,
                    "constant integer arithmetic overflows or divides by zero",
                )
            })?,
            _ => unreachable!(),
        })
    }

    fn binary(&mut self, site: Site, discriminant: bool) -> Result<()> {
        let Operation::Binary(op, left, right) = self.operations[&site] else {
            unreachable!()
        };
        let b = pop_value(&mut self.values)?.bits();
        let a = pop_value(&mut self.values)?.bits();
        let value = self.scalar_binary(site, (op, left, right), (a, b), discriminant)?;
        self.values.push(Value::scalar(value));
        Ok(())
    }

    fn scalar_binary(
        &mut self,
        site: Site,
        (op, left, right): (BinaryOp, TypeId, TypeId),
        (a, b): (u128, u128),
        discriminant: bool,
    ) -> Result<u128> {
        let value = match self.primitive(left) {
            Primitive::Integer(kind) if self.retaining_promotion && op == BinaryOp::Add => {
                a.wrapping_add(b) & mask(kind)
            }
            Primitive::Integer(kind) if self.retaining_promotion && op == BinaryOp::Sub => {
                a.wrapping_sub(b) & mask(kind)
            }
            Primitive::Integer(kind) if self.retaining_promotion && op == BinaryOp::Mul => {
                a.wrapping_mul(b) & mask(kind)
            }
            Primitive::Integer(kind) => {
                let Primitive::Integer(rhs) = self.primitive(right) else {
                    unreachable!()
                };
                integer_binary(op, kind, rhs, a, b, discriminant).map_err(|message| {
                    self.outcome.runtime_fault = true;
                    self.checker
                        .error(self.execution_diagnostic_site(site), message)
                })?
            }
            Primitive::Float(kind) => float_binary(op, kind, a, b),
            _ => match op {
                BinaryOp::BitAnd => a & b,
                BinaryOp::BitOr => a | b,
                BinaryOp::BitXor => a ^ b,
                _ => compare(op, a, b),
            },
        };
        Ok(value)
    }

    fn cast(&mut self, site: Site) -> Result<()> {
        let Operation::Cast(kind, from, to) = self.operations[&site] else {
            unreachable!()
        };
        let (from, to) = self
            .instance
            .map_or((from, to), |instance| (instance.ty(from), instance.ty(to)));
        if matches!(kind, Cast::RawPointer | Cast::ReferenceUnsize) {
            self.coerce_pointer(from, to)?;
            return Ok(());
        }
        if matches!(
            kind,
            Cast::FunctionPointer | Cast::FunctionToPointer | Cast::Identity
        ) {
            return Ok(());
        }
        let value = pop_value(&mut self.values)?;
        if matches!(kind, Cast::IntegerToPointer) {
            let Primitive::Integer(kind) = self.primitive(from) else {
                unreachable!()
            };
            self.absolute_pointer(crate::numeric::low_word(extend(value.bits(), kind)));
            return Ok(());
        }
        if matches!(kind, Cast::EnumToInteger) {
            let Value::Variant(variant) = value else {
                unreachable!()
            };
            let Primitive::Integer(to) = self.primitive(to) else {
                unreachable!()
            };
            self.tasks.extend([
                Task::EnumCast(self.variant_kind(variant), to),
                Task::Need(Key::Variant(variant)),
            ]);
            return Ok(());
        }
        let value = cast(self.primitive(from), self.primitive(to), value.bits());
        self.values.push(Value::scalar(value));
        Ok(())
    }
}

pub(super) fn mask(kind: IntType) -> u128 {
    u128::MAX >> (128 - kind.width())
}

pub(super) fn integer_unary(
    op: UnaryOp,
    kind: IntType,
    value: u128,
    literal: bool,
) -> Option<u128> {
    match op {
        UnaryOp::Not => Some(!value & mask(kind)),
        UnaryOp::Negate if literal || value != 1 << (kind.width() - 1) => {
            Some(value.wrapping_neg() & mask(kind))
        }
        UnaryOp::Negate => None,
        _ => unreachable!("non-integer unary operation"),
    }
}

fn int_max(kind: IntType) -> u128 {
    mask(kind) >> u32::from(kind.is_signed())
}

// Interpret the target-width bit pattern as a signed value before arithmetic.
fn signed_value(value: u128, kind: IntType) -> i128 {
    let shift = 128 - kind.width();
    i128::from_ne_bytes((value << shift).to_ne_bytes()) >> shift
}

fn extend(value: u128, kind: IntType) -> u128 {
    if kind.is_signed() {
        u128::from_ne_bytes(signed_value(value, kind).to_ne_bytes())
    } else {
        value
    }
}

fn compare<T: PartialOrd + Copy>(op: BinaryOp, a: T, b: T) -> u128 {
    u128::from(match op {
        BinaryOp::Eq => a == b,
        BinaryOp::Ne => a != b,
        BinaryOp::Lt => a < b,
        BinaryOp::Le => a <= b,
        BinaryOp::Gt => a > b,
        BinaryOp::Ge => a >= b,
        _ => unreachable!(),
    })
}

pub(super) fn integer_binary(
    op: BinaryOp,
    kind: IntType,
    rhs: IntType,
    a: u128,
    b: u128,
    discriminant: bool,
) -> std::result::Result<u128, &'static str> {
    use BinaryOp::{Add, BitAnd, BitOr, BitXor, Div, Mul, Rem, Shl, Shr, Sub};
    const OVERFLOW: &str = "constant integer arithmetic overflows or divides by zero";
    match op {
        BitAnd => return Ok(a & b),
        BitOr => return Ok(a | b),
        BitXor => return Ok(a ^ b),
        Shl | Shr => {
            let b = extend(b, rhs);
            if b >= u128::from(kind.width()) {
                return Err("constant shift amount is out of range");
            }
            return Ok(match op {
                Shl => a << b & mask(kind),
                _ if kind.is_signed() => {
                    u128::from_ne_bytes((signed_value(a, kind) >> b).to_ne_bytes()) & mask(kind)
                }
                _ => a >> b,
            });
        }
        _ => {}
    }
    if kind.is_signed() {
        let max = signed_value(int_max(kind), kind);
        let min = !max;
        let (a, b) = (signed_value(a, kind), signed_value(b, kind));
        let result = match op {
            Add => a.checked_add(b),
            Sub => a.checked_sub(b),
            Mul => a.checked_mul(b),
            Div | Rem if a == min && b == -1 => {
                return Err(if discriminant {
                    "constant signed division overflows"
                } else {
                    OVERFLOW
                });
            }
            Div => a.checked_div(b),
            Rem => a.checked_rem(b),
            _ => return Ok(compare(op, a, b)),
        };
        result
            .filter(|&value| value >= min && value <= max)
            .map(|value| u128::from_ne_bytes(value.to_ne_bytes()) & mask(kind))
            .ok_or(OVERFLOW)
    } else {
        let result = match op {
            Add => a.checked_add(b),
            Sub => a.checked_sub(b),
            Mul => a.checked_mul(b),
            Div => a.checked_div(b),
            Rem => a.checked_rem(b),
            _ => return Ok(compare(op, a, b)),
        };
        result
            .filter(|&value| value <= int_max(kind))
            .ok_or(OVERFLOW)
    }
}

fn float_width(kind: FloatType) -> u32 {
    match kind {
        FloatType::F16 => 16,
        FloatType::F32 => 32,
        FloatType::F64 => 64,
        FloatType::F128 => 128,
    }
}

fn float_binary(op: BinaryOp, kind: FloatType, a: u128, b: u128) -> u128 {
    use BinaryOp::{Add, Div, Mul, Rem, Sub};
    macro_rules! apply {
        ($float:ty, $decode:ident) => {{
            let (a, b) = (
                crate::numeric::float::$decode(a),
                crate::numeric::float::$decode(b),
            );
            let value = match op {
                Add => a + b,
                Sub => a - b,
                Mul => a * b,
                Div => a / b,
                Rem => a % b,
                _ => return compare(op, a, b),
            };
            u128::from(if value.is_nan() {
                <$float>::NAN.to_bits()
            } else {
                value.to_bits()
            })
        }};
    }
    match kind {
        FloatType::F32 => apply!(f32, single),
        FloatType::F64 => apply!(f64, double),
        _ => crate::numeric::float::binary(op, kind, a, b),
    }
}

pub(super) fn cast(from: Primitive, to: Primitive, bits: u128) -> u128 {
    use crate::numeric::float;
    use Primitive::{Bool, Char, Float, Integer};
    match (from, to) {
        (Integer(from), Integer(to)) => extend(bits, from) & mask(to),
        (Bool | Char, Integer(to)) => bits & mask(to),
        (Integer(IntType::U8), Char) => bits,
        (Integer(from), Float(to)) => {
            let (negative, magnitude) = if from.is_signed() {
                let signed = signed_value(bits, from);
                (signed < 0, signed.unsigned_abs())
            } else {
                (false, bits)
            };
            float::from_integer(to, negative, magnitude)
        }
        (Float(from), Integer(to)) => {
            let (negative, magnitude) = float::truncate(from, bits);
            let max = int_max(to);
            if negative {
                if to.is_signed() {
                    magnitude.min(max + 1).wrapping_neg() & mask(to)
                } else {
                    0
                }
            } else {
                magnitude.min(max)
            }
        }
        (Float(from), Float(to)) if from == to => bits,
        (Float(from), Float(to)) => match (from, to) {
            (FloatType::F32, FloatType::F64) if float::single(bits).is_nan() => {
                f64::NAN.to_bits().into()
            }
            (FloatType::F64, FloatType::F32) if float::double(bits).is_nan() => {
                f32::NAN.to_bits().into()
            }
            _ => float::convert(from, to, bits),
        },
        _ => unreachable!("typed constant cast"),
    }
}
