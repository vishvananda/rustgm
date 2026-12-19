use crate::fasthash::{HashMap, HashSet};
use std::collections::BTreeMap;

use super::super::inhabitation::Inhabitation;
use super::super::store::{Primitive, Shape, Types, array_length};
use super::{
    Checker, DefId, Edges, Field, Kind, Member, Missing, PatternId, Patterns, Result, Syntax,
    TypeId, ranks,
};

const LIMIT: u32 = 1_000_000;
const EMPTY: u32 = 0;
const FULL: u32 = 1;

#[derive(Default)]
struct DomainFacts {
    inhabited: Inhabitation,
    ranked_products: HashMap<TypeId, bool>,
    enums: HashMap<(Option<super::super::super::ModuleId>, TypeId), VariantRanks>,
    filtered_variants: Vec<u32>,
}

#[derive(Clone, Copy)]
enum VariantRanks {
    All,
    Filtered(Edges),
}

#[derive(Default)]
struct Budget {
    work: u32,
    saved_work: u32,
}

impl Budget {
    fn charge(&mut self) -> Query<()> {
        self.charge_many(1)
    }

    fn charge_many(&mut self, work: usize) -> Query<()> {
        let work = table_index(work)?;
        if work > LIMIT - self.work {
            return Err(QueryError::Limit);
        }
        self.work += work;
        Ok(())
    }

    fn account_ordered_repeat(&mut self, count: u32, bits: u32) {
        // The ordered conjunction appends each rank to the growing prefix.
        // Compared with prepending each rank once, that traverses a
        // triangular number of extra prefixes, with four operations per bit.
        let extra = (2 * bits)
            .saturating_mul(count - 1)
            .saturating_mul(count - 2);
        self.account_saved_work(extra);
    }

    fn account_saved_work(&mut self, extra: u32) {
        self.saved_work = self.saved_work.saturating_add(extra);
    }

    fn expanded_work(&self) -> u32 {
        self.work.saturating_add(self.saved_work)
    }

    fn reported_work(&self) -> u32 {
        let expanded = self.expanded_work();
        // Keep the expanded plan's count when it fits. The work limit
        // applies to the compact plan that the query actually executes.
        if expanded <= LIMIT {
            expanded
        } else {
            self.work
        }
    }
}

// Only the explicit work ceiling is a source diagnostic. Broken
// decision tables and missing type facts are compiler failures.
enum QueryError {
    Limit,
    Invalid(Missing),
}

type Query<T> = std::result::Result<T, QueryError>;

impl From<Missing> for QueryError {
    fn from(missing: Missing) -> Self {
        Self::Invalid(missing)
    }
}

impl QueryError {
    fn report(self, checker: &Checker<'_>, site: super::Site) -> crate::names::ExpansionError {
        match self {
            Self::Limit => checker.error(site, "pattern coverage work budget exceeded"),
            Self::Invalid(missing) => missing.into(),
        }
    }
}

fn table_index(value: usize) -> Query<u32> {
    u32::try_from(value).map_err(|_| QueryError::Limit)
}

impl Checker<'_> {
    pub(in crate::names::types) fn check_coverage(&mut self) -> Result<()> {
        let patterns = &self.typed.patterns;
        if patterns.matches.is_empty() && patterns.bindings.is_empty() {
            return Ok(());
        }
        let mut facts = DomainFacts::default();
        let mut graph = Decisions::default();
        let mut useful = Vec::new();
        for index in 0..patterns.bindings.len() {
            let binding = self.typed.patterns.bindings[index];
            if self.typed.patterns.unconditional(binding.pattern) {
                continue;
            }
            let pattern = self.typed.patterns.nodes[binding.pattern.index()];
            let mut query = Coverage::new(self, &mut facts, &mut graph, binding.module);
            let result = query
                .check(
                    pattern.input,
                    binding.invalid,
                    std::iter::once((binding.pattern, false)),
                    None,
                )
                .map_err(|error| error.report(self, binding.source))?;
            if let Some(witness) = result.missing {
                let mut source = binding.source;
                if let Shape::Aggregate(def, ..) = self.typed.types.get(pattern.input)
                    && self
                        .graph
                        .atomic_ordering
                        .as_ref()
                        .is_some_and(|ordering| ordering.definition == def)
                {
                    while let Syntax::Group(inner) = self.syntax(source) {
                        source = source.child(inner);
                    }
                }
                return Err(self.error(source, format!("refutable binding; missing {witness}")));
            }
        }
        for index in 0..self.typed.patterns.matches.len() {
            let m = self.typed.patterns.matches[index];
            if m.checked {
                continue;
            }
            let patterns = &self.typed.patterns;
            let input = if let Some(first) = m.arms.indices().next() {
                patterns.nodes[patterns.arms[first].pattern.index()].input
            } else {
                self.typed.facts[m.input.file.index()][m.input.node.index()]
                    .ok_or(Missing("expression type"))?
            };
            let mut query = Coverage::new(self, &mut facts, &mut graph, m.module);
            let arms = patterns.arms[m.arms.indices()]
                .iter()
                .map(|arm| (arm.pattern, arm.guard.is_some()));
            let result = query
                .check(input, m.invalid, arms, Some(&mut useful))
                .map_err(|error| error.report(self, m.source))?;
            if let Some(witness) = result.missing {
                return Err(
                    self.error(m.source, format!("non-exhaustive match; missing {witness}"))
                );
            }
            self.typed.patterns.matches[index].work = result.work;
            self.typed.patterns.matches[index].uninhabited = result.uninhabited;
            self.typed.patterns.matches[index].checked = true;
            for (index, &useful) in m.arms.indices().zip(&useful) {
                let arm = &mut self.typed.patterns.arms[index];
                arm.useful = useful;
                if !useful && let Some(attributes) = &mut self.attributes {
                    attributes.unreachable_pattern(
                        self.graph,
                        self.typed.patterns.nodes[arm.pattern.index()].source,
                    )?;
                }
            }
        }
        Ok(())
    }
}

struct Coverage<'a, 'g> {
    checker: &'a Checker<'g>,
    facts: &'a mut DomainFacts,
    graph: &'a mut Decisions,
    module: super::super::super::ModuleId,
    budget: Budget,
    variant_domain: VariantCoverage,
    arm_variants: Option<(TypeId, VariantRanks)>,
    recent_tag: Option<([u32; 2], CachedRange)>,
    literal_classes: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum VariantCoverage {
    Inhabited,
    Filtered,
    Declared,
}

struct Checked {
    missing: Option<String>,
    work: u32,
    uninhabited: bool,
}

#[derive(Clone, Copy, Eq, Hash, PartialEq)]
enum Step {
    Root,
    Deref(u32),
    Length,
    Tuple(u32),
    Nominal(u32),
    Index([u32; 2]),
    FromEnd(u32),
}

#[derive(Clone, Copy)]
struct Path {
    parent: u32,
    step: Step,
}

#[derive(Clone, Copy, Eq, Hash, Ord, PartialEq, PartialOrd)]
struct Bit {
    path: u32,
    // Most significant bits sort before less significant bits.
    order: u32,
}

#[derive(Clone, Copy, Eq, Hash, PartialEq)]
struct Decision {
    bit: Bit,
    zero: u32,
    one: u32,
}

#[derive(Default)]
struct Decisions {
    nodes: Vec<Decision>,
    unique: HashMap<Decision, u32>,
    memo: HashMap<(Op, u32, u32), u32>,
    work: Vec<Apply>,
    values: Vec<u32>,
    paths: Vec<Path>,
    path_ids: HashMap<(u32, Step), u32>,
    text_ranks: HashMap<u32, u32>,
    strings: Vec<u32>,
    text_ranges: Vec<CachedRange>,
    literal_slices: LiteralSlices,
    projected_ranks: Option<ProjectedRanks>,
    referent_tags: HashMap<TypeId, u32>,
    lengths: HashMap<TypeId, Edges>,
    alias_lengths: Vec<u64>,
    length_ranges: HashMap<(u64, u64), LengthRange>,
    projected_lengths: HashMap<ProjectedLength, CachedRange>,
    exact_pair: Option<ExactPair>,
    position_ranks: [PositionRank; 2],
    next_position_rank: usize,
    suffix_rank: PositionRank,
    // One recent rank per normalized suffix place in this query. The
    // generic from-end projection still uses the inline slot.
    alias_ranks: HashMap<u32, PositionRank>,
    arm_fields: Option<[Option<ProjectedField>; 2]>,
    positions: HashMap<TypeId, Positions>,
    collect: Vec<PatternId>,
    collected: HashSet<PatternId>,
    compile: Vec<Compile>,
    compiled: Vec<u32>,
    slice_branches: Vec<SliceBranches>,
    decision_tables_underused: bool,
}

#[derive(Clone, Copy)]
struct Fields {
    edges: Edges,
    path: u32,
    length: SliceLength,
    domain: PlaceDomain,
    fold: FieldFold,
}

#[derive(Clone, Copy)]
enum SliceLength {
    Any,
    Exact(u64),
    BeyondAliases(u64),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FieldFold {
    General,
    Repeat,
    DenseAliases,
}

#[derive(Clone, Copy)]
struct PlaceDomain {
    invalid: bool,
    // Text and slices register specialized rank domains separately.
    sized_referent: bool,
    rank_place: RankPlace,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RankPlace {
    Ordinary,
    ProductField,
    RankedProduct,
    Array,
    OpenSlice,
    SlicePrefix,
    ExactSlice,
    SliceSuffix,
    SliceAlias,
}

struct SliceBranches {
    fields: Fields,
    lengths: Edges,
    length_path: u32,
    minimum: u64,
    selected: u32,
    generic: u32,
    generic_work: u32,
}

struct ExactPair {
    key: [u32; 3],
    decision: u32,
}

enum CompiledDecision {
    Built(u32),
    Reused(u32),
}

#[derive(Default)]
struct LengthRange {
    first: CachedRange,
    pair_prefix_accounted: bool,
}

#[derive(Clone, Copy, Eq, Hash, PartialEq)]
struct ProjectedLength {
    path: u32,
    bounds: (u64, u64),
}

#[derive(Clone, Copy, Default)]
struct PositionRank {
    bounds: (u128, u128),
    recent: CachedRange,
    open_prefix: bool,
}

#[derive(Clone, Copy)]
struct ProjectedField {
    parent: u32,
    step: Step,
    path: u32,
    constrained: bool,
}

enum Compile {
    Pattern(PatternId, u32, PlaceDomain),
    Fields(Fields, usize, Option<u32>),
    Alternatives {
        remaining: Edges,
        path: u32,
        domain: PlaceDomain,
        prefix: Option<u32>,
    },
    SliceStart(u32),
    SliceResume(u32),
}

#[derive(Default)]
struct Positions {
    // The common case fits in two masks, regardless of how often arms
    // test those offsets. Keep larger offsets outside the type index.
    start: u64,
    end: u64,
    far: Option<Box<FarPositions>>,
}

#[derive(Default)]
struct FarPositions {
    start: Vec<u64>,
    end: Vec<u64>,
}

impl Positions {
    fn insert(&mut self, offset: u64, from_end: bool) {
        if offset < u64::from(u64::BITS) {
            let positions = if from_end {
                &mut self.end
            } else {
                &mut self.start
            };
            *positions |= 1 << offset;
        } else {
            let far = self.far.get_or_insert_with(Default::default);
            let positions = if from_end {
                &mut far.end
            } else {
                &mut far.start
            };
            if positions.last() != Some(&offset) {
                positions.push(offset);
            }
        }
    }

    fn aliases(&mut self) -> Option<(Offsets<'_>, Offsets<'_>)> {
        let far = self.far.as_deref();
        if (self.start == 0 && far.is_none_or(|far| far.start.is_empty()))
            || (self.end == 0 && far.is_none_or(|far| far.end.is_empty()))
        {
            return None;
        }
        let (start, end): (&[u64], &[u64]) = if let Some(far) = &mut self.far {
            far.start.sort_unstable();
            far.start.dedup();
            far.end.sort_unstable();
            far.end.dedup();
            (&far.start, &far.end)
        } else {
            (&[], &[])
        };
        Some((
            Offsets {
                near: self.start,
                far: start,
            },
            Offsets {
                near: self.end,
                far: end,
            },
        ))
    }
}

struct Offsets<'a> {
    near: u64,
    far: &'a [u64],
}

impl Offsets<'_> {
    fn len(&self) -> usize {
        self.near.count_ones() as usize + self.far.len()
    }

    fn last(&self) -> u64 {
        self.far
            .last()
            .copied()
            .unwrap_or_else(|| u64::from(self.near.ilog2()))
    }

    fn ordered(&self) -> impl Iterator<Item = u64> + '_ {
        let mut bits = self.near;
        std::iter::from_fn(move || {
            if bits == 0 {
                return None;
            }
            let offset = bits.trailing_zeros();
            bits &= bits - 1;
            Some(u64::from(offset))
        })
        .chain(self.far.iter().copied())
    }
}

#[derive(Clone, Copy, Default)]
struct CachedRange {
    path: u32,
    decision: u32,
    work: u32,
}

impl CachedRange {
    fn reuse(self, path: u32, budget: &mut Budget) -> Query<Option<u32>> {
        if self.work == 0 || self.path != path {
            return Ok(None);
        }
        // Reuse visits one cached result. Keep the saved construction work
        // available for reporting alongside the other expanded counts.
        budget.charge()?;
        budget.account_saved_work(self.work - 1);
        Ok(Some(self.decision))
    }
}

// Exact slice patterns whose elements are all integer literals, such as
// byte strings. When every slice pattern of a type in the query is one,
// each distinct literal is a class and all other values of the type form
// one more class, as for text. Matching then tests one rank per place
// instead of a length and a rank for every element.
#[derive(Default)]
struct LiteralSlices {
    enabled: bool,
    candidates: Vec<(TypeId, PatternId, Edges)>,
    mixed: HashSet<TypeId>,
    ranks: HashMap<PatternId, u32>,
    classes: HashMap<TypeId, u32>,
}

impl LiteralSlices {
    fn clear(&mut self) {
        self.candidates.clear();
        self.mixed.clear();
        self.ranks.clear();
        self.classes.clear();
    }

    fn rank(&self, id: PatternId, ty: TypeId) -> Option<(u32, u32)> {
        let &rank = self.ranks.get(&id)?;
        Some((rank, *self.classes.get(&ty)?))
    }
}

struct ProjectedRanks {
    ty: TypeId,
    maximum: u128,
    bounds: (u128, u128),
    recent: CachedRange,
}

#[derive(Clone, Copy, Eq, Hash, PartialEq)]
enum Op {
    Union,
    Intersection,
    Difference,
}

enum Apply {
    Query(Op, u32, u32),
    Join((Op, u32, u32), Bit),
}

// Whether this field of an exact slice pattern selects the element at its
// own position and constrains it to one integer value.
fn literal_element(patterns: &Patterns, types: &Types, position: usize, field: &Field) -> bool {
    let child = &patterns.nodes[field.pattern.index()];
    let Kind::Range(range) = child.kind else {
        return false;
    };
    let value = patterns.ranges[range as usize];
    value.low == value.high
        && matches!(field.member, Member::Index(index) if array_length(index) == position as u64)
        && matches!(
            types.get(child.input),
            Shape::Primitive(Primitive::Integer(_))
        )
}

impl Decisions {
    fn reset(&mut self) -> Query<()> {
        self.reset_decision_tables();
        self.paths.clear();
        self.path_ids.clear();
        self.text_ranks.clear();
        self.strings.clear();
        self.text_ranges.clear();
        self.literal_slices.clear();
        self.projected_ranks = None;
        self.referent_tags.clear();
        self.lengths.clear();
        self.alias_lengths.clear();
        self.length_ranges.clear();
        self.projected_lengths.clear();
        self.exact_pair = None;
        self.position_ranks = Default::default();
        self.next_position_rank = 0;
        self.suffix_rank = PositionRank::default();
        self.alias_ranks.clear();
        self.positions.clear();
        self.collect.clear();
        self.collected.clear();
        self.compile.clear();
        self.compiled.clear();
        self.slice_branches.clear();
        self.path(0, Step::Root)?;
        Ok(())
    }

    fn reset_decision_tables(&mut self) {
        let capacity = self.unique.capacity() + self.memo.capacity();
        let used = self.unique.len() + self.memo.len();
        let underused = capacity >= 16_384 && used < capacity / 8;
        if underused && self.decision_tables_underused {
            // Clearing hash tables touches their allocated buckets. Keep the
            // tables across an isolated small query, then release outlier
            // storage if consecutive queries use only a small fraction.
            self.nodes = Vec::new();
            self.unique = HashMap::default();
            self.memo = HashMap::default();
        } else {
            self.nodes.clear();
            self.unique.clear();
            self.memo.clear();
        }
        self.decision_tables_underused = underused;
    }

    fn specialize(
        &mut self,
        (patterns, types): (&Patterns, &Types),
        roots: impl Iterator<Item = PatternId>,
        arm_count: usize,
        budget: &mut Budget,
    ) -> Query<()> {
        use std::collections::hash_map::Entry;

        let specializes = |id: &PatternId| patterns.nodes[id.index()].specializes;
        budget.charge_many(arm_count)?;
        self.collect.extend(roots);
        let mut repeated_text = false;
        while let Some(root) = self.collect.pop() {
            let node = patterns.nodes[root.index()];
            // Selection marks which subtrees contain a text class or slice.
            // A dereference or binding may still lead to an ordinary node.
            if !node.specializes || !self.collected.insert(root) {
                continue;
            }
            match node.kind {
                Kind::Text(id) => {
                    budget.charge()?;
                    match self.text_ranks.entry(id) {
                        Entry::Occupied(_) => repeated_text = true,
                        Entry::Vacant(entry) => {
                            budget.charge()?;
                            entry.insert(0);
                            self.strings.push(id);
                        }
                    }
                }
                Kind::Bind {
                    subpattern: Some(child),
                    ..
                }
                | Kind::Deref { pattern: child, .. } => {
                    budget.charge()?;
                    self.collect.push(child);
                }
                Kind::Product { variant, fields } => {
                    // Repeated unconditional fields impose no coverage
                    // constraints, even when their runtime operations remain.
                    if variant.is_none()
                        && node.unconditional
                        && patterns.repeat_child(fields).is_some()
                    {
                        continue;
                    }
                    budget.charge_many(fields.indices().len())?;
                    // Text identities and slice positions depend on the
                    // child pattern and type, independent of its array index.
                    if let Some(child) = patterns.repeat_child(fields) {
                        if patterns.nodes[child.index()].specializes {
                            Self::account_text_projections(
                                patterns,
                                child,
                                fields.end - fields.start,
                                budget,
                            );
                            self.collect.push(child);
                        }
                    } else {
                        self.collect.extend(
                            patterns.fields[fields.indices()]
                                .iter()
                                .map(|field| field.pattern)
                                .filter(specializes),
                        );
                    }
                }
                Kind::Slice { exact, fields, .. } => {
                    budget.charge_many(fields.indices().len())?;
                    let positions = self.positions.entry(node.input).or_default();
                    let mut literal = exact;
                    for (position, field) in patterns.fields[fields.indices()].iter().enumerate() {
                        budget.charge()?;
                        let child = &patterns.nodes[field.pattern.index()];
                        literal = literal && literal_element(patterns, types, position, field);
                        if child.specializes {
                            self.collect.push(field.pattern);
                        }
                        if child.unconditional {
                            continue;
                        }
                        match field.member {
                            Member::Index(index) => positions.insert(array_length(index), false),
                            Member::FromEnd(offset) => positions.insert(offset.into(), true),
                            _ => {}
                        }
                    }
                    if literal {
                        self.literal_slices
                            .candidates
                            .push((node.input, root, fields));
                    } else {
                        self.literal_slices.mixed.insert(node.input);
                    }
                }
                Kind::Or(edges) => {
                    budget.charge_many(edges.indices().len())?;
                    self.collect.extend(
                        patterns.alternatives[edges.indices()]
                            .iter()
                            .copied()
                            .filter(specializes),
                    );
                }
                _ => {}
            }
        }
        self.rank_text_classes(patterns, budget)?;
        self.rank_literal_slices(patterns, budget)?;
        let mut distinct = HashSet::default();
        for (ty, mut positions) in self.positions.drain() {
            let Some((start, end)) = positions.aliases() else {
                continue;
            };
            budget.charge_many(
                start
                    .len()
                    .checked_mul(end.len())
                    .ok_or(QueryError::Limit)?,
            )?;
            let first_start = start
                .ordered()
                .next()
                .ok_or(Missing("slice prefix offset"))?;
            let first_end = end.ordered().next().ok_or(Missing("slice suffix offset"))?;
            let last_start = start.last();
            let last_end = end.last();
            let first_length = self.alias_lengths.len();
            if last_start - first_start == start.len() as u64 - 1
                && last_end - first_end == end.len() as u64 - 1
            {
                // The sum of two dense runs is dense. Keep the same pair
                // budget without visiting every pair or hashing its sum.
                self.alias_lengths
                    .extend(first_start + first_end..=last_start + last_end);
            } else if start.len() == 1 {
                self.alias_lengths
                    .extend(end.ordered().map(|offset| first_start + offset));
            } else if end.len() == 1 {
                self.alias_lengths
                    .extend(start.ordered().map(|index| index + first_end));
            } else {
                for index in start.ordered() {
                    for offset in end.ordered() {
                        distinct.insert(index + offset);
                    }
                }
                self.alias_lengths.extend(distinct.drain());
                self.alias_lengths[first_length..].sort_unstable();
            }
            self.lengths
                .insert(ty, Edges::new(first_length, self.alias_lengths.len()));
        }
        if repeated_text || !self.lengths.is_empty() {
            // Slice alias branches can revisit a text pattern at the same
            // path even when there was only one occurrence in the source.
            self.text_ranges
                .resize(self.strings.len(), CachedRange::default());
        }
        Ok(())
    }

    fn account_text_projections(
        patterns: &Patterns,
        mut root: PatternId,
        count: u32,
        budget: &mut Budget,
    ) {
        let mut references = 0u32;
        while let Kind::Deref { pattern, .. } = patterns.nodes[root.index()].kind {
            references += 1;
            root = pattern;
        }
        if matches!(patterns.nodes[root.index()].kind, Kind::Text(_)) {
            // Count each element's text domain and the reference edges and
            // class visit that are shared with the first element.
            let visits = (references + 1).saturating_mul(count - 1);
            budget.account_saved_work(count.saturating_add(visits));
        }
    }

    fn rank_text_classes(&mut self, patterns: &Patterns, budget: &mut Budget) -> Query<()> {
        if self.strings.is_empty() {
            return Ok(());
        }
        if self.strings.len() > 1 {
            budget.charge()?;
            self.strings
                .sort_unstable_by(|&a, &b| patterns.text.get(a).cmp(patterns.text.get(b)));
        }
        // Visit each observed class, assign its rank, and reserve the final
        // class for every byte sequence absent from the query.
        budget.charge_many(2 * self.strings.len() + 1)?;
        for (rank, &id) in self.strings.iter().enumerate() {
            *self
                .text_ranks
                .get_mut(&id)
                .ok_or(Missing("pattern text rank"))? = table_index(rank)?;
        }
        Ok(())
    }

    fn rank_literal_slices(&mut self, patterns: &Patterns, budget: &mut Budget) -> Query<()> {
        let literals = &mut self.literal_slices;
        let mixed = &literals.mixed;
        literals
            .candidates
            .retain(|(ty, ..)| literals.enabled && !mixed.contains(ty));
        if literals.candidates.is_empty() {
            return Ok(());
        }
        // Sort the literals by type and then by element ranks, as text sorts
        // its classes. Each type ranks its distinct literals from zero.
        budget.charge()?;
        let elements = |fields: Edges| {
            patterns.fields[fields.indices()]
                .iter()
                .filter_map(|field| match patterns.nodes[field.pattern.index()].kind {
                    Kind::Range(range) => Some(patterns.ranges[range as usize].low),
                    _ => None,
                })
        };
        literals
            .candidates
            .sort_unstable_by(|&(a_ty, _, a), &(b_ty, _, b)| {
                a_ty.ordinal()
                    .cmp(&b_ty.ordinal())
                    .then_with(|| elements(a).cmp(elements(b)))
            });
        budget.charge_many(2 * literals.candidates.len() + 1)?;
        let mut previous: Option<(TypeId, Edges)> = None;
        for &(ty, id, fields) in &literals.candidates {
            let classes = literals.classes.entry(ty).or_default();
            if let Some((other_ty, other)) = previous
                && other_ty == ty
                && !elements(other).eq(elements(fields))
            {
                *classes += 1;
            }
            literals.ranks.insert(id, *classes);
            previous = Some((ty, fields));
        }
        // Each type's count so far is its last literal's rank. The next
        // rank is the class of every other value.
        for classes in literals.classes.values_mut() {
            *classes += 1;
        }
        Ok(())
    }

    fn text(&mut self, id: u32, path: u32, budget: &mut Budget) -> Query<u32> {
        // Resolve the class, select the query's text domain, and form the
        // singleton range. Reusing that range should not repeat its tree walk.
        budget.charge_many(3)?;
        let classes = self.strings.len();
        let rank = if classes == 1 {
            0
        } else {
            self.text_ranks[&id] as usize
        };
        let max = classes as u128;
        if self.text_ranges.is_empty() {
            return self.range(path, rank as u128, rank as u128, max, budget);
        }
        if let Some(decision) = self.text_ranges[rank].reuse(path, budget)? {
            return Ok(decision);
        }
        let bounds = ranks::Ranks {
            low: rank as u128,
            high: rank as u128,
        };
        let built = self.build_range(path, bounds, max, budget)?;
        self.text_ranges[rank] = built;
        Ok(built.decision)
    }

    fn path(&mut self, parent: u32, step: Step) -> Query<(u32, bool)> {
        use std::collections::hash_map::Entry;

        Ok(match self.path_ids.entry((parent, step)) {
            Entry::Occupied(entry) => (*entry.get(), false),
            Entry::Vacant(entry) => {
                let id = table_index(self.paths.len())?;
                self.paths.push(Path { parent, step });
                entry.insert(id);
                (id, true)
            }
        })
    }

    fn deref_path(&mut self, path: u32, depth: u32) -> Query<(u32, bool)> {
        let Path { parent, step } = self.paths[path as usize];
        let (parent, step, anchor) = match step {
            Step::Deref(previous) => (parent, Step::Deref(previous + depth), false),
            _ => (path, Step::Deref(depth), true),
        };
        let (resolved, inserted) = self.path(parent, step)?;
        Ok((resolved, anchor && inserted))
    }

    fn project_field(
        &mut self,
        fields: Fields,
        field: Field,
        patterns: &Patterns,
        budget: &mut Budget,
    ) -> Query<(u32, PlaceDomain)> {
        let mut domain = fields.domain;
        let step = match field.member {
            Member::Tuple(index) => Step::Tuple(index),
            Member::Nominal(id) => Step::Nominal(id),
            Member::Index(index) => Step::Index(index),
            Member::FromEnd(offset) => {
                if !patterns.unconditional(field.pattern) {
                    // Visit the source and result of selecting the offset,
                    // specializing the length, and resolving the decision place.
                    budget.charge_many(6)?;
                }
                if let SliceLength::Exact(length) = fields.length {
                    domain.rank_place = RankPlace::SliceAlias;
                    Step::Index(super::length_words(length - u64::from(offset)))
                } else {
                    domain.rank_place = RankPlace::SliceSuffix;
                    Step::FromEnd(offset)
                }
            }
            // Rest bindings retain their places in selection and Body IR.
            // They contribute no value constraint to coverage.
            Member::Subarray(..) | Member::Subslice(..) => return Ok((fields.path, domain)),
        };
        let path = if domain.rank_place == RankPlace::RankedProduct {
            self.project_ranked_field(fields.path, step, field.pattern, patterns, budget)?
        } else {
            self.path(fields.path, step)?.0
        };
        Ok((path, domain))
    }

    fn project_ranked_field(
        &mut self,
        parent: u32,
        step: Step,
        pattern: PatternId,
        patterns: &Patterns,
        budget: &mut Budget,
    ) -> Query<u32> {
        if let Some(recent) = &mut self.arm_fields
            && let Some(field) = recent
                .iter_mut()
                .flatten()
                .find(|field| field.parent == parent && field.step == step)
        {
            // Another alternative already selected this place. If it
            // skipped rank tests, the first constraint selects the domain.
            if !field.constrained && !patterns.unconditional(pattern) {
                budget.charge()?;
                field.constrained = true;
            }
            return Ok(field.path);
        }
        let (path, inserted) = self.path(parent, step)?;
        // Select the field and its rank domain. A new place also enters
        // the query's canonical projection table.
        budget.charge_many(2 + usize::from(inserted))?;
        if let Some(recent) = &mut self.arm_fields {
            recent[1] = recent[0];
            recent[0] = Some(ProjectedField {
                parent,
                step,
                path,
                constrained: !patterns.unconditional(pattern),
            });
        }
        Ok(path)
    }

    fn get(&self, id: u32) -> Option<Decision> {
        (id >= 2).then(|| self.nodes[id as usize - 2])
    }

    fn node(&mut self, bit: Bit, zero: u32, one: u32, budget: &mut Budget) -> Query<u32> {
        budget.charge()?;
        if zero == one {
            return Ok(zero);
        }
        self.intern_node(bit, zero, one)
    }

    fn intern_node(&mut self, bit: Bit, zero: u32, one: u32) -> Query<u32> {
        use std::collections::hash_map::Entry;
        let decision = Decision { bit, zero, one };
        match self.unique.entry(decision) {
            Entry::Occupied(entry) => Ok(*entry.get()),
            Entry::Vacant(entry) => {
                // IDs zero and one are the empty and full sets.
                let id = table_index(self.nodes.len())?
                    .checked_add(2)
                    .ok_or(QueryError::Limit)?;
                self.nodes.push(decision);
                entry.insert(id);
                Ok(id)
            }
        }
    }

    fn attach_exact_length(
        &mut self,
        length: u64,
        length_decision: u32,
        tail: u32,
        budget: &mut Budget,
    ) -> Query<(u32, bool)> {
        let path = self
            .get(length_decision)
            .ok_or(Missing("exact length decision"))?
            .bit
            .path;
        if self.get(tail).is_some_and(|first| path < first.bit.path) {
            self.attach_rank(length_decision, tail, length.into(), u64::BITS, budget)
        } else {
            self.combine(Op::Intersection, length_decision, tail, budget)
                .map(|decision| (decision, false))
        }
    }

    fn attach_lower_bound(
        &mut self,
        prefix: u32,
        tail: u32,
        lower: u64,
        budget: &mut Budget,
    ) -> Query<u32> {
        let path = self
            .get(prefix)
            .ok_or(Missing("pattern prefix decision"))?
            .bit
            .path;
        if self.get(tail).is_none_or(|first| first.bit.path <= path) {
            return self.combine(Op::Intersection, prefix, tail, budget);
        }
        budget.charge()?;
        let key = (Op::Intersection, prefix.min(tail), prefix.max(tail));
        if let Some(&decision) = self.memo.get(&key) {
            return Ok(decision);
        }
        let first = lower.trailing_zeros();
        budget.charge_many(4 * (u64::BITS - first) as usize)?;
        // All field variables follow the length variable. Rebuild the
        // comparison with the fields at each accepting branch and keep
        // only the complete application in the memo table.
        let mut decision = tail;
        for shift in first..u64::BITS {
            let bit = Bit {
                path,
                order: u128::BITS - 1 - shift,
            };
            decision = if (lower >> shift) & 1 == 0 {
                self.intern_node(bit, decision, tail)?
            } else {
                self.intern_node(bit, EMPTY, decision)?
            };
        }
        self.memo.insert(key, decision);
        Ok(decision)
    }

    fn attach_rank(
        &mut self,
        prefix: u32,
        tail: u32,
        rank: u128,
        bits: u32,
        budget: &mut Budget,
    ) -> Query<(u32, bool)> {
        budget.charge()?;
        let key = (Op::Intersection, prefix.min(tail), prefix.max(tail));
        if let Some(&decision) = self.memo.get(&key) {
            return Ok((decision, true));
        }
        // A singleton has one accepting successor per bit. Debit the
        // application before allocating nodes and memoize only its root.
        budget.charge_many(4 * bits as usize)?;
        let path = self
            .get(prefix)
            .ok_or(Missing("pattern prefix decision"))?
            .bit
            .path;
        let decision = self.intern_rank_chain(path, rank, bits, tail)?;
        self.memo.insert(key, decision);
        Ok((decision, false))
    }

    fn singleton_rank(&self, mut decision: u32) -> Option<(u128, u32)> {
        let first = self.get(decision)?.bit;
        let mut rank = 0;
        for order in first.order..128 {
            let node = self.get(decision)?;
            if node.bit != (Bit { order, ..first }) {
                return None;
            }
            rank <<= 1;
            decision = match (node.zero, node.one) {
                (EMPTY, one) => {
                    rank |= 1;
                    one
                }
                (zero, EMPTY) => zero,
                _ => return None,
            };
        }
        (decision == FULL).then_some((rank, u128::BITS - first.order))
    }

    fn repeated_ranks(&mut self, first: usize, budget: &mut Budget) -> Query<Option<u32>> {
        let fields = &self.compiled[first..];
        if fields.len() < 2 || fields.iter().any(|&decision| decision < 2) {
            return Ok(None);
        }
        let Some((rank, bits)) = self.singleton_rank(fields[0]) else {
            return Ok(None);
        };
        // All projections use the same selected child and canonical type.
        // Each rank chain constrains a different, ordered element place.
        let count = table_index(fields.len())?;
        let before = budget.work;
        budget.charge()?;
        let mut result = self
            .compiled
            .pop()
            .ok_or(Missing("compiled pattern decision"))?;
        while self.compiled.len() > first {
            let prefix = self
                .compiled
                .pop()
                .ok_or(Missing("compiled pattern decision"))?;
            debug_assert_eq!(self.singleton_rank(prefix), Some((rank, bits)));
            debug_assert!(
                self.get(prefix)
                    .zip(self.get(result))
                    .is_some_and(|(left, right)| left.bit.path < right.bit.path)
            );
            result = self.attach_rank(prefix, result, rank, bits, budget)?.0;
        }
        if budget.work - before == count + 4 * bits * (count - 1) {
            budget.account_ordered_repeat(count, bits);
        }
        Ok(Some(result))
    }

    fn intern_rank_chain(
        &mut self,
        path: u32,
        rank: u128,
        bits: u32,
        mut decision: u32,
    ) -> Query<u32> {
        for shift in 0..bits {
            let bit = Bit {
                path,
                order: u128::BITS - 1 - shift,
            };
            decision = if (rank >> shift) & 1 == 0 {
                self.intern_node(bit, decision, EMPTY)?
            } else {
                self.intern_node(bit, EMPTY, decision)?
            };
        }
        Ok(decision)
    }

    fn combine(&mut self, op: Op, lhs: u32, rhs: u32, budget: &mut Budget) -> Query<u32> {
        self.work.push(Apply::Query(op, lhs, rhs));
        while let Some(work) = self.work.pop() {
            budget.charge()?;
            match work {
                Apply::Query(op, a, b) => {
                    let (a, b) = if op != Op::Difference && a > b {
                        (b, a)
                    } else {
                        (a, b)
                    };
                    let easy = match op {
                        Op::Union if a == EMPTY || a == b => Some(b),
                        Op::Union if a == FULL => Some(FULL),
                        Op::Intersection if a == EMPTY || a == b => Some(a),
                        Op::Intersection if a == FULL => Some(b),
                        Op::Difference if a == EMPTY || b == FULL || a == b => Some(EMPTY),
                        Op::Difference if b == EMPTY => Some(a),
                        _ => None,
                    };
                    if let Some(value) = easy.or_else(|| self.memo.get(&(op, a, b)).copied()) {
                        self.values.push(value);
                        continue;
                    }
                    let left = self.get(a);
                    let right = self.get(b);
                    let bit = left
                        .into_iter()
                        .chain(right)
                        .map(|p| p.bit)
                        .min()
                        .ok_or(Missing("decision to combine"))?;
                    let (a0, a1) = left
                        .filter(|p| p.bit == bit)
                        .map_or((a, a), |p| (p.zero, p.one));
                    let (b0, b1) = right
                        .filter(|p| p.bit == bit)
                        .map_or((b, b), |p| (p.zero, p.one));
                    self.work.extend([
                        Apply::Join((op, a, b), bit),
                        Apply::Query(op, a1, b1),
                        Apply::Query(op, a0, b0),
                    ]);
                }
                Apply::Join(key, bit) => {
                    let one = self
                        .values
                        .pop()
                        .ok_or(Missing("pattern operation result"))?;
                    let zero = self
                        .values
                        .pop()
                        .ok_or(Missing("pattern operation result"))?;
                    let result = self.node(bit, zero, one, budget)?;
                    self.memo.insert(key, result);
                    self.values.push(result);
                }
            }
        }
        Ok(self
            .values
            .pop()
            .ok_or(Missing("pattern operation result"))?)
    }

    fn range(
        &mut self,
        path: u32,
        lower: u128,
        upper: u128,
        max: u128,
        budget: &mut Budget,
    ) -> Query<u32> {
        if lower > upper || lower > max {
            return Ok(EMPTY);
        }
        let unused_bits = max.leading_zeros();
        let mask = u128::MAX.checked_shr(unused_bits).unwrap_or(0);
        // Unused encodings past the last valid rank belong to the last
        // class. This keeps the full domain a terminal, even when the
        // number of valid ranks is not a power of two.
        let upper = if upper >= max { mask } else { upper };
        if lower == upper {
            let bits = u128::BITS - unused_bits;
            // Each level visits its two children, descends once and interns
            // one node. The final accepting terminal adds one visit.
            budget.charge_many(1 + 4 * bits as usize)?;
            return self.intern_rank_chain(path, lower, bits, FULL);
        }
        self.rank_tree(path, lower, upper, 0, mask, budget)
    }

    fn build_range(
        &mut self,
        path: u32,
        bounds: ranks::Ranks,
        max: u128,
        budget: &mut Budget,
    ) -> Query<CachedRange> {
        let before = budget.work;
        let decision = self.range(path, bounds.low, bounds.high, max, budget)?;
        Ok(CachedRange {
            path,
            decision,
            work: budget.work - before,
        })
    }

    fn position_rank(
        &mut self,
        path: u32,
        bounds: ranks::Ranks,
        max: u128,
        place: RankPlace,
        budget: &mut Budget,
    ) -> Query<u32> {
        let key = (bounds.low, bounds.high);
        let slot = self
            .position_ranks
            .iter()
            .position(|rank| rank.recent.path == path)
            .unwrap_or_else(|| {
                let slot = self.next_position_rank;
                self.next_position_rank ^= 1;
                slot
            });
        let rank = &mut self.position_ranks[slot];
        if rank.bounds == key
            && let Some(decision) = rank.recent.reuse(path, budget)?
        {
            if !(place == RankPlace::ExactSlice && rank.open_prefix) {
                budget.charge()?;
            }
            // A start projection normalized for an open slice identifies
            // the same rank under an exact length. Reuse its classification.
            rank.open_prefix |= matches!(place, RankPlace::OpenSlice | RankPlace::SlicePrefix);
            return Ok(decision);
        }
        if place == RankPlace::ExactSlice
            && let Some(&alias) = self.alias_ranks.get(&path)
            && alias.bounds == key
            && let Some(decision) = alias.recent.reuse(path, budget)?
        {
            // A suffix at an alias length already selected this exact
            // element. Its normalized path identifies the same rank domain.
            *rank = alias;
            return Ok(decision);
        }
        budget.charge()?;
        if place == RankPlace::Array {
            // Check the selected index against its array bounds once for
            // this place and rank. Later uses can reuse that projection.
            budget.charge_many(2)?;
        }
        let recent = self.build_range(path, bounds, max, budget)?;
        self.position_ranks[slot] = PositionRank {
            bounds: key,
            recent,
            open_prefix: matches!(place, RankPlace::OpenSlice | RankPlace::SlicePrefix),
        };
        Ok(recent.decision)
    }

    fn suffix_rank(
        &mut self,
        path: u32,
        bounds: ranks::Ranks,
        max: u128,
        place: RankPlace,
        budget: &mut Budget,
    ) -> Query<u32> {
        let key = (bounds.low, bounds.high);
        let cached = if place == RankPlace::SliceAlias {
            self.alias_ranks.get(&path)
        } else {
            Some(&self.suffix_rank)
        };
        if let Some(cached) = cached
            && cached.bounds == key
            && let Some(reused) = cached.recent.reuse(path, budget)?
        {
            return Ok(reused);
        }
        let recent = self.build_range(path, bounds, max, budget)?;
        let rank = PositionRank {
            bounds: key,
            recent,
            open_prefix: false,
        };
        if place == RankPlace::SliceAlias {
            self.alias_ranks.insert(path, rank);
        } else {
            self.suffix_rank = rank;
        }
        Ok(recent.decision)
    }

    fn rank_tree(
        &mut self,
        path: u32,
        lower: u128,
        upper: u128,
        first: u128,
        last: u128,
        budget: &mut Budget,
    ) -> Query<u32> {
        budget.charge()?;
        if upper < first || last < lower {
            return Ok(EMPTY);
        }
        if lower <= first && last <= upper {
            return Ok(FULL);
        }
        budget.charge()?;
        // Both children have one fewer remaining rank bit. Only branches
        // crossing either endpoint descend, to a maximum depth of 128.
        let middle = first + (last - first) / 2;
        let zero = self.rank_tree(path, lower, upper, first, middle, budget)?;
        let one = self.rank_tree(path, lower, upper, middle + 1, last, budget)?;
        let bit = Bit {
            path,
            order: (first ^ last).leading_zeros(),
        };
        self.node(bit, zero, one, budget)
    }
}

impl<'a, 'g> Coverage<'a, 'g> {
    fn new(
        checker: &'a Checker<'g>,
        facts: &'a mut DomainFacts,
        graph: &'a mut Decisions,
        module: super::super::super::ModuleId,
    ) -> Self {
        Self {
            checker,
            facts,
            graph,
            module,
            budget: Budget::default(),
            variant_domain: VariantCoverage::Inhabited,
            arm_variants: None,
            recent_tag: None,
            literal_classes: true,
        }
    }

    fn check(
        &mut self,
        ty: TypeId,
        invalid: bool,
        arms: impl ExactSizeIterator<Item = (PatternId, bool)> + Clone,
        mut useful: Option<&mut Vec<bool>>,
    ) -> Query<Checked> {
        let arm_count = arms.len();
        // Every arm needs at least one visit, even when the input is empty.
        if arm_count > LIMIT as usize {
            return Err(QueryError::Limit);
        }
        if let Some(useful) = &mut useful {
            useful.clear();
            useful.reserve(arm_count);
        }
        let shape = self.checker.typed.types.get(ty);
        if let Shape::Primitive(primitive) = shape
            && let Some(max) = ranks::maximum(primitive)
        {
            return self.scalar(primitive, max, arms, useful);
        }
        self.budget.charge()?;
        let uninhabited = if invalid {
            if let Shape::Aggregate(_, nominal, _, _) = shape {
                let nominal = &self.checker.typed.aggregates.nominals[nominal as usize];
                if nominal.is_enum && !nominal.variants.is_empty() {
                    // Account for selecting the declared tag domain
                    // when inhabitedness cannot filter its variants.
                    self.budget.charge()?;
                }
            }
            self.directly_empty(shape)
        } else {
            !self.inhabited(ty)?
        };
        if uninhabited
            && (arm_count == 0 || !invalid && (useful.is_none() || self.directly_empty(shape)))
        {
            // A directly empty referent is allowed to have no arms even
            // when a wildcard on that same place would be useful. An owned
            // domain also accounts for the final empty-set coverage check.
            if !invalid {
                self.budget.charge_many(1 + arm_count)?;
            }
            if let Some(useful) = useful {
                useful.resize(arm_count, false);
            }
            return Ok(Checked {
                missing: None,
                work: self.budget.reported_work(),
                uninhabited,
            });
        }
        let domain = PlaceDomain {
            invalid,
            sized_referent: false,
            rank_place: RankPlace::Ordinary,
        };
        if uninhabited && !invalid {
            // Empty fields make this product exhaustive, while its declared
            // constructors still participate in whole-arm usefulness.
            self.variant_domain = VariantCoverage::Declared;
        }
        let covered = self.compile_arms(domain, arms.clone(), useful.as_deref_mut())?;
        let missing = if uninhabited {
            None
        } else {
            let mut missing = self.combine(Op::Difference, FULL, covered)?;
            if missing != EMPTY && !self.graph.literal_slices.ranks.is_empty() {
                // Literal classes decide coverage exactly but name no
                // element. Describe the gap with the element encoding.
                self.literal_classes = false;
                let covered = self.compile_arms(domain, arms.clone(), None)?;
                missing = self.combine(Op::Difference, FULL, covered)?;
            }
            (missing != EMPTY)
                .then(|| self.witness(ty, invalid, missing))
                .transpose()?
        };
        if missing.is_none()
            && self.variant_domain == VariantCoverage::Filtered
            && let Some(useful) = useful
            && useful.contains(&false)
        {
            // A covered arm may add a declared constructor that the valid
            // domain omitted. Reuse the work buffers and the query budget.
            useful.clear();
            self.variant_domain = VariantCoverage::Declared;
            self.compile_arms(domain, arms, Some(useful))?;
        }
        Ok(Checked {
            missing,
            work: self.budget.reported_work(),
            uninhabited,
        })
    }

    fn directly_empty(&self, shape: Shape<TypeId>) -> bool {
        match shape {
            Shape::Never => true,
            Shape::Aggregate(_, nominal, _, _) => {
                let info = &self.checker.typed.aggregates.nominals[nominal as usize];
                info.is_enum && info.variants.is_empty() && !info.variants_info.open_enum
            }
            _ => false,
        }
    }

    fn compile_arms(
        &mut self,
        domain: PlaceDomain,
        arms: impl ExactSizeIterator<Item = (PatternId, bool)> + Clone,
        mut useful: Option<&mut Vec<bool>>,
    ) -> Query<u32> {
        let patterns = &self.checker.typed.patterns;
        self.graph.reset()?;
        self.graph.literal_slices.enabled = self.literal_classes;
        self.recent_tag = None;
        if patterns.specialization {
            let arm_count = arms.len();
            let mut roots = arms
                .clone()
                .map(|(root, _)| root)
                .filter(|root| patterns.nodes[root.index()].specializes);
            if let Some(first) = roots.next() {
                self.graph.specialize(
                    (patterns, &self.checker.typed.types),
                    std::iter::once(first).chain(roots),
                    arm_count,
                    &mut self.budget,
                )?;
            }
        }
        let mut covered = EMPTY;
        for (root, guard) in arms {
            let decision = match self.pattern(patterns, root, domain)? {
                CompiledDecision::Reused(decision) if decision == covered => {
                    // The cached whole-arm predicate is already covered.
                    // One identity check answers both difference and union.
                    self.budget.charge()?;
                    if let Some(useful) = &mut useful {
                        useful.push(false);
                    }
                    continue;
                }
                CompiledDecision::Built(decision) | CompiledDecision::Reused(decision) => decision,
            };
            if let Some(useful) = &mut useful {
                useful.push(self.arm_useful(decision, covered)?);
            }
            if !guard {
                covered = self.combine(Op::Union, covered, decision)?;
            }
        }
        Ok(covered)
    }

    fn scalar(
        &mut self,
        ty: Primitive,
        max: u128,
        arms: impl ExactSizeIterator<Item = (PatternId, bool)>,
        mut useful: Option<&mut Vec<bool>>,
    ) -> Query<Checked> {
        let mut covered = Intervals::default();
        let mut work = Vec::new();
        let patterns = &self.checker.typed.patterns;
        for (root, guard) in arms {
            let mut any = false;
            work.push(root);
            while let Some(id) = work.pop() {
                self.budget.charge()?;
                let range = match patterns.nodes[id.index()].kind {
                    Kind::Wildcard
                    | Kind::Bind {
                        subpattern: None, ..
                    } => ranks::Ranks { low: 0, high: max },
                    Kind::Range(range) => patterns.ranges[range as usize],
                    Kind::Bind {
                        subpattern: Some(pattern),
                        ..
                    } => {
                        work.push(pattern);
                        continue;
                    }
                    Kind::Or(edges) => {
                        work.extend(patterns.alternatives[edges.indices()].iter().rev().copied());
                        continue;
                    }
                    _ => unreachable!("scalar query received a structural pattern"),
                };
                if useful.is_some() {
                    any |= !covered.contains(range, &mut self.budget)?;
                }
                if !guard {
                    covered.insert(range, &mut self.budget)?;
                }
            }
            if let Some(useful) = &mut useful {
                useful.push(any);
            }
        }
        let missing = covered
            .0
            .first_key_value()
            .map_or(Some(0), |(&low, &high)| {
                if low > 0 {
                    Some(0)
                } else {
                    high.checked_add(1).filter(|&rank| rank <= max)
                }
            })
            .map(|rank| ranks::describe(ty, rank))
            .transpose()?;
        Ok(Checked {
            missing,
            work: self.budget.reported_work(),
            uninhabited: false,
        })
    }

    fn inhabited(&mut self, ty: TypeId) -> Query<bool> {
        self.facts.inhabited.try_contains(
            self.checker.graph,
            &self.checker.typed,
            self.module,
            ty,
            |visits| self.budget.charge_many(visits),
        )
    }

    fn variants(
        &mut self,
        ty: TypeId,
        variants: std::ops::Range<u32>,
        fieldless: bool,
    ) -> Query<VariantRanks> {
        use std::collections::hash_map::Entry;

        self.budget.charge()?;
        let key = ((!fieldless).then_some(self.module), ty);
        match self.facts.enums.entry(key) {
            Entry::Occupied(entry) => Ok(*entry.get()),
            Entry::Vacant(entry) => {
                if fieldless {
                    // Register the declared domain once. A contiguous domain
                    // needs no rank vector or per-variant traversal.
                    self.budget.charge_many(variants.len())?;
                    entry.insert(VariantRanks::All);
                    return Ok(VariantRanks::All);
                }
                let typed = &self.checker.typed;
                let filtered = &mut self.facts.filtered_variants;
                let start = filtered.len();
                let mut all = true;
                for index in variants.clone() {
                    self.budget.charge()?;
                    let mut inhabited = true;
                    for field in typed.aggregates.variants[index as usize].fields.clone() {
                        let access = typed.aggregates.fields[field as usize].access;
                        if self.checker.graph.allows(access, self.module) {
                            inhabited = self.facts.inhabited.try_contains(
                                self.checker.graph,
                                typed,
                                self.module,
                                typed.aggregates.field_type(ty, field),
                                |visits| self.budget.charge_many(visits),
                            )?;
                            if !inhabited {
                                break;
                            }
                        } else {
                            self.budget.charge()?;
                        }
                    }
                    if all && !inhabited {
                        filtered.extend(variants.start..index);
                        all = false;
                    } else if !all && inhabited {
                        filtered.push(index);
                    }
                }
                let ranks = if all {
                    VariantRanks::All
                } else {
                    VariantRanks::Filtered(Edges::new(start, filtered.len()))
                };
                entry.insert(ranks);
                Ok(ranks)
            }
        }
    }

    fn combine(&mut self, op: Op, a: u32, b: u32) -> Query<u32> {
        self.graph.combine(op, a, b, &mut self.budget)
    }

    fn arm_useful(&mut self, decision: u32, covered: u32) -> Query<bool> {
        if self
            .recent_tag
            .is_some_and(|(_, tag)| tag.decision == decision)
            && let (Some(tag), Some(previous)) = (self.graph.get(decision), self.graph.get(covered))
            && tag.bit == previous.bit
        {
            let payload = match (tag.zero, tag.one) {
                (FULL, EMPTY) => previous.zero,
                (EMPTY, FULL) => previous.one,
                _ => FULL,
            };
            if payload >= 2 {
                // This arm accepts the whole constructor. Look for a gap in
                // its covered payload without rebuilding the shared tag.
                return self
                    .combine(Op::Difference, FULL, payload)
                    .map(|id| id != EMPTY);
            }
        }
        self.combine(Op::Difference, decision, covered)
            .map(|id| id != EMPTY)
    }

    fn pattern(
        &mut self,
        patterns: &Patterns,
        root: PatternId,
        domain: PlaceDomain,
    ) -> Query<CompiledDecision> {
        self.arm_variants = None;
        self.graph.arm_fields = patterns.nodes[root.index()]
            .bindings
            .has_alternatives
            .then_some([None; 2]);
        self.graph.compile.push(Compile::Pattern(root, 0, domain));
        'tasks: while let Some(task) = self.graph.compile.pop() {
            self.budget.charge()?;
            let result = match task {
                Compile::Pattern(root, path, domain) => {
                    self.compile_pattern(patterns, root, path, domain)?;
                    continue;
                }
                Compile::Fields(mut fields, first, domain) => {
                    if self.graph.compiled.len() > first
                        && self.graph.compiled.last() == Some(&FULL)
                    {
                        self.graph.compiled.pop();
                    }
                    while fields.edges.start < fields.edges.end {
                        let field = patterns.fields[fields.edges.start as usize];
                        fields.edges.start += 1;
                        self.budget.charge()?;
                        let (path, child_domain) =
                            self.graph
                                .project_field(fields, field, patterns, &mut self.budget)?;
                        let child = patterns.nodes[field.pattern.index()];
                        // Leaf fields need no worklist continuation. Preserve
                        // place discovery order and account for both visits.
                        let decision = match child.kind {
                            Kind::Wildcard
                            | Kind::Bind {
                                subpattern: None, ..
                            } => {
                                self.budget.charge_many(2)?;
                                self.unconstrained(child.input, child_domain)?
                            }
                            Kind::Range(id) => {
                                self.budget.charge_many(2)?;
                                self.compile_range(
                                    child.input,
                                    path,
                                    self.range_bounds(patterns, id, child.input),
                                    child_domain,
                                )?
                            }
                            _ => {
                                self.graph.compile.extend([
                                    Compile::Fields(fields, first, domain),
                                    Compile::Pattern(field.pattern, path, child_domain),
                                ]);
                                continue 'tasks;
                            }
                        };
                        if decision != FULL {
                            self.graph.compiled.push(decision);
                        }
                    }
                    if self.graph.compiled.len() == first
                        && let Some(domain) = domain
                    {
                        self.budget.charge()?;
                        self.graph.compiled.push(domain);
                        continue;
                    }
                    if first != 0 && domain == Some(FULL) && self.graph.compiled.len() == first + 1
                    {
                        // The surrounding product can consume this sole
                        // predicate directly at its already-selected place.
                        continue;
                    }
                    if let SliceLength::Exact(exact) = fields.length
                        && let Some(length) = domain
                        && let [left, right] = self.graph.compiled[first..]
                        && let Some(pair) = self.exact_pair(exact, length, left, right)?
                    {
                        self.graph.compiled.truncate(first);
                        let decision = match pair {
                            CompiledDecision::Reused(_) if self.graph.compile.is_empty() => {
                                return Ok(pair);
                            }
                            CompiledDecision::Built(decision)
                            | CompiledDecision::Reused(decision) => decision,
                        };
                        self.graph.compiled.push(decision);
                        continue;
                    }
                    let nodes = &self.graph.nodes;
                    let key = |&id: &u32| (id >= 2).then(|| nodes[id as usize - 2].bit);
                    let children = &mut self.graph.compiled[first..];
                    if !children.is_sorted_by_key(key) {
                        // Earlier arms may have discovered these places in a
                        // different order. Conjoin later variables first so
                        // a wide product can reuse its already-built suffix.
                        children.sort_unstable_by_key(key);
                    }
                    if let SliceLength::BeyondAliases(minimum) = fields.length
                        && children.len() > 1
                        && children[0] != EMPTY
                    {
                        self.account_open_slice_prefix(minimum)?;
                    }
                    if fields.fold == FieldFold::Repeat
                        && let Some(result) = self.graph.repeated_ranks(first, &mut self.budget)?
                    {
                        self.graph.compiled.push(result);
                        continue;
                    }
                    let mut result = if fields.fold == FieldFold::DenseAliases
                        && self.graph.compiled.len() > first
                    {
                        self.graph
                            .compiled
                            .pop()
                            .ok_or(Missing("compiled pattern decision"))?
                    } else {
                        FULL
                    };
                    while self.graph.compiled.len() > first {
                        let decision = self
                            .graph
                            .compiled
                            .pop()
                            .ok_or(Missing("compiled pattern decision"))?;
                        result = self.combine(Op::Intersection, decision, result)?;
                    }
                    if let Some(domain) = domain.filter(|&domain| domain != FULL) {
                        if let SliceLength::BeyondAliases(minimum) = fields.length {
                            self.graph.attach_lower_bound(
                                domain,
                                result,
                                minimum,
                                &mut self.budget,
                            )?
                        } else {
                            self.combine(Op::Intersection, domain, result)?
                        }
                    } else {
                        result
                    }
                }
                Compile::Alternatives {
                    mut remaining,
                    path,
                    domain,
                    prefix,
                } => {
                    let result = match prefix {
                        Some(prefix) => {
                            let child = self
                                .graph
                                .compiled
                                .pop()
                                .ok_or(Missing("compiled pattern decision"))?;
                            if prefix == child && child >= 2 {
                                // Compare and reuse the shared nonterminal
                                // result without scheduling an apply task.
                                self.budget.charge_many(2)?;
                                child
                            } else {
                                self.combine(Op::Union, prefix, child)?
                            }
                        }
                        None => EMPTY,
                    };
                    if remaining.start < remaining.end {
                        let child = patterns.alternatives[remaining.start as usize];
                        remaining.start += 1;
                        self.graph.compile.extend([
                            Compile::Alternatives {
                                remaining,
                                path,
                                domain,
                                prefix: Some(result),
                            },
                            Compile::Pattern(child, path, domain),
                        ]);
                        continue;
                    }
                    result
                }
                Compile::SliceStart(before_fields) => {
                    let mut slice = self
                        .graph
                        .slice_branches
                        .pop()
                        .ok_or(Missing("slice coverage branch"))?;
                    slice.generic = self
                        .graph
                        .compiled
                        .pop()
                        .ok_or(Missing("compiled pattern decision"))?;
                    slice.generic_work = self
                        .budget
                        .expanded_work()
                        .saturating_sub(before_fields.saturating_add(1));
                    self.compile_slice_branch(slice, true)?;
                    continue;
                }
                Compile::SliceResume(equal) => {
                    let mut slice = self
                        .graph
                        .slice_branches
                        .pop()
                        .ok_or(Missing("slice coverage branch"))?;
                    let fields = self
                        .graph
                        .compiled
                        .pop()
                        .ok_or(Missing("compiled pattern decision"))?;
                    let (branch, _) = self.graph.attach_exact_length(
                        slice.minimum - 1,
                        equal,
                        fields,
                        &mut self.budget,
                    )?;
                    self.accumulate_slice_branch(&mut slice, branch)?;
                    self.compile_slice_branch(slice, false)?;
                    continue;
                }
            };
            self.graph.compiled.push(result);
        }
        Ok(CompiledDecision::Built(
            self.graph
                .compiled
                .pop()
                .ok_or(Missing("compiled pattern decision"))?,
        ))
    }

    fn compile_pattern(
        &mut self,
        patterns: &Patterns,
        root: PatternId,
        path: u32,
        domain: PlaceDomain,
    ) -> Query<()> {
        let node = patterns.nodes[root.index()];
        let decision = match node.kind {
            Kind::Wildcard
            | Kind::Bind {
                subpattern: None, ..
            } => self.unconstrained(node.input, domain)?,
            Kind::Bind {
                subpattern: Some(child),
                ..
            } => {
                self.graph
                    .compile
                    .push(Compile::Pattern(child, path, domain));
                return Ok(());
            }
            Kind::Deref { pattern, .. } => {
                self.compile_deref(patterns, pattern, path, domain)?;
                return Ok(());
            }
            Kind::Text(id) => self.graph.text(id, path, &mut self.budget)?,
            Kind::Range(id) => {
                let bounds = self.range_bounds(patterns, id, node.input);
                self.compile_range(node.input, path, bounds, domain)?
            }
            Kind::Product {
                variant: None,
                fields,
            } if node.unconditional && patterns.repeat_child(fields).is_some() => FULL,
            Kind::Product { variant, fields } => {
                let tag = self.constructor_domain(node.input, path, variant, domain)?;
                match tag {
                    Some(EMPTY) => EMPTY,
                    Some(tag) if fields.start == fields.end => tag,
                    _ => {
                        let rank_place = self.product_rank_place(node.input, tag, domain);
                        self.compile_fields(
                            Fields {
                                edges: fields,
                                path,
                                length: SliceLength::Any,
                                domain: PlaceDomain {
                                    sized_referent: domain.sized_referent && tag.is_none(),
                                    rank_place,
                                    ..domain
                                },
                                fold: if patterns.repeat_child(fields).is_some() {
                                    FieldFold::Repeat
                                } else {
                                    FieldFold::General
                                },
                            },
                            Some(tag.unwrap_or(FULL)),
                        );
                        return Ok(());
                    }
                }
            }
            Kind::Slice { .. }
                if let Some((rank, classes)) = self.graph.literal_slices.rank(root, node.input) =>
            {
                // Resolve the class, select the type's literal domain and
                // form the singleton range, as for a text class.
                self.budget.charge_many(3)?;
                self.graph.range(
                    path,
                    rank.into(),
                    rank.into(),
                    classes.into(),
                    &mut self.budget,
                )?
            }
            Kind::Slice {
                minimum,
                exact,
                fields,
            } => {
                if self.graph.literal_slices.classes.contains_key(&node.input) {
                    // Specialization ranks every slice pattern of a literal
                    // type. Mixing encodings at one place would be unsound.
                    return Err(Missing("literal slice class").into());
                }
                let minimum = u64::from(minimum);
                self.budget.charge()?;
                let length_path = self.graph.path(path, Step::Length)?.0;
                let mut fields = Fields {
                    edges: fields,
                    path,
                    length: if exact {
                        SliceLength::Exact(minimum)
                    } else {
                        SliceLength::Any
                    },
                    domain: PlaceDomain {
                        sized_referent: false,
                        rank_place: if exact {
                            RankPlace::ExactSlice
                        } else {
                            RankPlace::OpenSlice
                        },
                        ..domain
                    },
                    fold: FieldFold::General,
                };
                // Alias lengths only rewrite constrained suffix positions.
                // Slice selection places all from-end projections last.
                let aliases = self.graph.lengths.get(&node.input).copied();
                let stable = !exact
                    && aliases.is_some()
                    && patterns.fields[fields.edges.indices()]
                        .iter()
                        .rev()
                        .take_while(|field| matches!(field.member, Member::FromEnd(_)))
                        .all(|field| patterns.unconditional(field.pattern));
                if exact {
                    let lengths = self.length_range(length_path, minimum, minimum)?;
                    self.compile_fields(fields, Some(lengths));
                } else if stable {
                    self.budget.charge()?;
                    fields.domain.rank_place = RankPlace::SlicePrefix;
                    let lengths = self.length_range(length_path, minimum, u64::MAX)?;
                    // The single interval can fold directly into the
                    // fields. Share the open-slice schedule's continuation
                    // and union with the empty set.
                    self.budget.account_saved_work(2);
                    self.compile_fields(fields, Some(lengths));
                } else {
                    let mut lengths = aliases.unwrap_or(Edges { start: 0, end: 0 });
                    let skipped = self.graph.alias_lengths[lengths.indices()]
                        .partition_point(|&length| length < minimum);
                    // The sorted alias domain excludes all shorter lengths
                    // in one search. Debit their eligibility checks together.
                    self.budget.charge_many(skipped)?;
                    lengths.start += table_index(skipped)?;
                    let remaining = &self.graph.alias_lengths[lengths.indices()];
                    if skipped != 0 && remaining.is_empty() {
                        // Every alias is shorter than this pattern can match.
                        // Apply its one length predicate during the field fold.
                        let lengths = self.length_range(length_path, minimum, u64::MAX)?;
                        fields.length = SliceLength::BeyondAliases(minimum);
                        self.budget.account_saved_work(2);
                        self.compile_fields(fields, Some(lengths));
                        return Ok(());
                    }
                    if let [first, .., last] = remaining
                        && last - first == remaining.len() as u64 - 1
                    {
                        fields.fold = FieldFold::DenseAliases;
                    }
                    self.graph.slice_branches.push(SliceBranches {
                        fields,
                        lengths,
                        length_path,
                        minimum,
                        selected: EMPTY,
                        generic: EMPTY,
                        generic_work: 0,
                    });
                    self.graph
                        .compile
                        .push(Compile::SliceStart(self.budget.expanded_work()));
                    self.compile_fields(fields, None);
                }
                return Ok(());
            }
            Kind::Or(remaining) => {
                self.graph.compile.push(Compile::Alternatives {
                    remaining,
                    path,
                    domain,
                    prefix: None,
                });
                return Ok(());
            }
        };
        self.graph.compiled.push(decision);
        Ok(())
    }

    fn unconstrained(&mut self, ty: TypeId, domain: PlaceDomain) -> Query<u32> {
        if domain.rank_place == RankPlace::Array
            && let Shape::Primitive(ty) = self.checker.typed.types.get(ty)
            && ranks::maximum(ty).is_some()
        {
            // An explicit scalar wildcard selects an array element with
            // no rank predicate at that place.
            self.budget.charge_many(2)?;
        }
        Ok(FULL)
    }

    fn product_rank_place(
        &mut self,
        ty: TypeId,
        tag: Option<u32>,
        domain: PlaceDomain,
    ) -> RankPlace {
        if domain.invalid || tag.is_some() {
            return if domain.rank_place == RankPlace::ExactSlice {
                RankPlace::ExactSlice
            } else {
                RankPlace::Ordinary
            };
        }
        let typed = &self.checker.typed;
        let shape = typed.types.get(ty);
        if matches!(shape, Shape::Array(..)) {
            return RankPlace::Array;
        }
        if domain.rank_place == RankPlace::ExactSlice {
            return RankPlace::ExactSlice;
        }
        // These fields have independent rank domains, including the class
        // set of a string referent. Classify the canonical shape once.
        let ranked = self.facts.ranked_products.entry(ty).or_insert_with(|| {
            let ranked_field = |ty| match typed.types.get(ty) {
                Shape::Primitive(ty) => ranks::maximum(ty).is_some(),
                Shape::Reference(_, _, referent) => {
                    matches!(typed.types.get(referent), Shape::Primitive(Primitive::Str))
                }
                _ => false,
            };
            match shape {
                Shape::Tuple(fields) => typed
                    .types
                    .lists
                    .get(fields)
                    .iter()
                    .copied()
                    .all(ranked_field),
                Shape::Aggregate(_, nominal, _, _) => typed
                    .aggregates
                    .variants(nominal)
                    .first()
                    .is_some_and(|variant| {
                        variant
                            .fields
                            .clone()
                            .all(|field| ranked_field(typed.aggregates.field_type(ty, field)))
                    }),
                _ => false,
            }
        });
        if *ranked {
            RankPlace::RankedProduct
        } else {
            RankPlace::ProductField
        }
    }

    fn compile_deref(
        &mut self,
        patterns: &Patterns,
        mut child: PatternId,
        path: u32,
        outer: PlaceDomain,
    ) -> Query<()> {
        self.budget.charge()?;
        let mut depth = 1;
        let mut node = patterns.nodes[child.index()];
        while let Kind::Deref { pattern, .. } = node.kind {
            // Charge the selected node and its edge before following it.
            self.budget.charge_many(2)?;
            depth += 1;
            child = pattern;
            node = patterns.nodes[child.index()];
        }
        let (path, new_anchor) = self.graph.deref_path(path, depth)?;
        if outer.rank_place == RankPlace::RankedProduct
            && let Kind::Text(id) = node.kind
        {
            if new_anchor {
                self.budget.charge()?;
            }
            // The referent and its selected text class are already in
            // hand. Enter the decision without another pattern task.
            let decision = self.graph.text(id, path, &mut self.budget)?;
            self.graph.compiled.push(decision);
            return Ok(());
        }
        // Text and slice specialization already visit their reference
        // boundary. Each other layer visits the reference and its possibly
        // invalid referent, sharing the projected domain across arms.
        let layers = depth as usize - usize::from(node.specializes);
        self.budget.charge_many(2 * layers)?;
        if new_anchor && !node.specializes && !outer.invalid {
            // Establish the projection's anchor and validity context once.
            self.budget.charge_many(2)?;
            if outer.rank_place == RankPlace::ProductField {
                // A tuple or record field supplies a separate typed place
                // and validity context before entering its referent. A
                // constructor tag or array projection already accounts
                // for that context at its own boundary.
                self.budget.charge_many(2)?;
            }
        }
        let domain = PlaceDomain {
            invalid: true,
            sized_referent: !node.specializes,
            rank_place: RankPlace::Ordinary,
        };
        self.graph
            .compile
            .push(Compile::Pattern(child, path, domain));
        Ok(())
    }

    fn classified_range(
        &mut self,
        ty: TypeId,
        path: u32,
        bounds: ranks::Ranks,
        cache: bool,
        maximum: impl FnOnce(&Self) -> Query<u128>,
    ) -> Query<u32> {
        let low = bounds.low;
        let high = bounds.high;
        if !cache {
            let maximum = maximum(self)?;
            return self.graph.range(path, low, high, maximum, &mut self.budget);
        }
        let maximum = self.projected_maximum(ty, maximum)?;
        let ranks = self
            .graph
            .projected_ranks
            .as_ref()
            .ok_or(Missing("projected ranks"))?;
        if ranks.bounds == (low, high)
            && let Some(decision) = ranks.recent.reuse(path, &mut self.budget)?
        {
            return Ok(decision);
        }
        let built = self
            .graph
            .build_range(path, bounds, maximum, &mut self.budget)?;
        let ranks = self
            .graph
            .projected_ranks
            .as_mut()
            .ok_or(Missing("projected ranks"))?;
        ranks.bounds = (low, high);
        ranks.recent = built;
        Ok(built.decision)
    }

    fn compile_range(
        &mut self,
        ty: TypeId,
        path: u32,
        bounds: ranks::Ranks,
        domain: PlaceDomain,
    ) -> Query<u32> {
        let maximum = |this: &Self| this.scalar_maximum(ty);
        let place = domain.rank_place;
        if matches!(
            place,
            RankPlace::RankedProduct
                | RankPlace::Array
                | RankPlace::OpenSlice
                | RankPlace::SlicePrefix
                | RankPlace::ExactSlice
        ) && !domain.sized_referent
        {
            let max = if matches!(place, RankPlace::Array | RankPlace::SlicePrefix) {
                self.projected_maximum(ty, maximum)?
            } else {
                maximum(self)?
            };
            return self
                .graph
                .position_rank(path, bounds, max, place, &mut self.budget);
        }
        self.budget.charge()?;
        if matches!(place, RankPlace::SliceSuffix | RankPlace::SliceAlias) {
            let max = maximum(self)?;
            self.graph
                .suffix_rank(path, bounds, max, place, &mut self.budget)
        } else {
            self.classified_range(ty, path, bounds, domain.sized_referent, maximum)
        }
    }

    fn projected_maximum(
        &mut self,
        ty: TypeId,
        maximum: impl FnOnce(&Self) -> Query<u128>,
    ) -> Query<u128> {
        if self
            .graph
            .projected_ranks
            .as_ref()
            .is_none_or(|r| r.ty != ty)
        {
            if self.graph.projected_ranks.is_none() {
                // Register the shared rank classifier and its bounds when
                // a projected scalar or fieldless constructor first uses it.
                self.budget.charge_many(3)?;
            }
            self.graph.projected_ranks = Some(ProjectedRanks {
                ty,
                maximum: maximum(self)?,
                bounds: (0, 0),
                recent: CachedRange::default(),
            });
        }
        Ok(self
            .graph
            .projected_ranks
            .as_ref()
            .ok_or(Missing("projected ranks"))?
            .maximum)
    }

    /// The ranks that range pattern `id` covers at a place of type `ty`.
    /// rustc checks a raw-pointer constant as an opaque value: only a
    /// wildcard covers it, not even an equal constant, and constants never
    /// cover the pointer domain. Each such pattern takes its own rank.
    fn range_bounds(&self, patterns: &Patterns, id: u32, ty: TypeId) -> ranks::Ranks {
        if self.checker.typed.types.address_pattern(ty) {
            let rank = u128::from(id);
            return ranks::Ranks {
                low: rank,
                high: rank,
            };
        }
        patterns.ranges[id as usize]
    }

    fn scalar_maximum(&self, ty: TypeId) -> Query<u128> {
        if self.checker.typed.types.address_pattern(ty) {
            // One opaque rank for each range pattern, and others no
            // pattern names.
            return Ok(u128::from(u32::MAX));
        }
        // A refinement constrains value validity, but does not narrow
        // the scalar domain used to check exhaustive source patterns.
        let (_, ty) = self
            .checker
            .typed
            .types
            .scalar_pattern_storage(ty)
            .ok_or(Missing("pattern scalar type"))?;
        Ok(ranks::maximum(ty).ok_or(Missing("pattern scalar rank maximum"))?)
    }

    fn constructor_domain(
        &mut self,
        ty: TypeId,
        path: u32,
        variant: Option<u32>,
        domain: PlaceDomain,
    ) -> Query<Option<u32>> {
        let Some(variant) = variant else {
            return Ok(None);
        };
        self.budget.charge()?;
        let Shape::Aggregate(definition, nominal, _, _) = self.checker.typed.types.get(ty) else {
            return Ok(None);
        };
        let info = &self.checker.typed.aggregates.nominals[nominal as usize];
        if !info.is_enum {
            // The nominal lookup selects a single constructor with no tag.
            self.budget.charge()?;
            if domain.sized_referent
                && self.checker.typed.aggregates.variants[variant as usize]
                    .fields
                    .is_empty()
            {
                // The referent is represented by the complete constructor
                // domain without any field decision.
                self.budget.charge()?;
            }
            return Ok(None);
        }
        let variants = info.variants.clone();
        // A possibly invalid place retains every declared variant. A
        // fieldless projection can use its declared ranks directly: its
        // parent decision already determines whether the field is in play.
        // Only the root registers a complete fieldless match domain.
        let ranks = if domain.invalid || self.variant_domain == VariantCoverage::Declared {
            VariantRanks::All
        } else if info.variants_info.fieldless {
            if path != 0 {
                self.budget.charge()?;
                VariantRanks::All
            } else {
                self.variants(ty, variants.clone(), true)?
            }
        } else if let Some((active, ranks)) = self.arm_variants
            && active == ty
        {
            ranks
        } else {
            // Alternatives can select other constructors of this type under
            // the same module and validity context.
            let ranks = self.variants(ty, variants.clone(), false)?;
            self.arm_variants = Some((ty, ranks));
            ranks
        };
        let (rank, len) = match ranks {
            VariantRanks::All => {
                let len = if domain.sized_referent {
                    use std::collections::hash_map::Entry;
                    match self.graph.referent_tags.entry(ty) {
                        Entry::Occupied(entry) => *entry.get() as usize,
                        Entry::Vacant(entry) => {
                            self.budget.charge()?;
                            *entry.insert(table_index(variants.len())?) as usize
                        }
                    }
                } else {
                    variants.len()
                };
                ((variant - variants.start) as usize, len)
            }
            VariantRanks::Filtered(ranks) => {
                self.variant_domain = VariantCoverage::Filtered;
                let ranks = &self.facts.filtered_variants[ranks.indices()];
                let Ok(rank) = ranks.binary_search(&variant) else {
                    return Ok(Some(EMPTY));
                };
                (rank, ranks.len())
            }
        };
        self.budget.charge()?;
        // An imported open enum has one extra coverage rank for any future variant.
        if !info.variants_info.fieldless {
            return self
                .constructor_tag(
                    path,
                    table_index(rank)?,
                    table_index(len)?
                        .checked_add(u32::from(info.variants_info.open_enum))
                        .ok_or(QueryError::Limit)?,
                )
                .map(Some);
        }
        let external = info.variants_info.open_enum
            || self
                .checker
                .graph
                .atomic_ordering
                .as_deref()
                .is_some_and(|ordering| ordering.definition == definition);
        let rank = rank as u128;
        let bounds = ranks::Ranks {
            low: rank,
            high: rank,
        };
        self.classified_range(ty, path, bounds, domain.sized_referent, |_| {
            Ok(len as u128 - u128::from(!external))
        })
        .map(Some)
    }

    fn constructor_tag(&mut self, path: u32, rank: u32, len: u32) -> Query<u32> {
        let key = [rank, len];
        if let Some((previous, cached)) = self.recent_tag
            && previous == key
            && let Some(decision) = cached.reuse(path, &mut self.budget)?
        {
            return Ok(decision);
        }
        let bounds = ranks::Ranks {
            low: rank.into(),
            high: rank.into(),
        };
        let built = self
            .graph
            .build_range(path, bounds, u128::from(len - 1), &mut self.budget)?;
        self.recent_tag = Some((key, built));
        Ok(built.decision)
    }

    fn compile_fields(&mut self, fields: Fields, domain: Option<u32>) {
        self.graph
            .compile
            .push(Compile::Fields(fields, self.graph.compiled.len(), domain));
    }

    fn account_open_slice_prefix(&mut self, lower: u64) -> Query<()> {
        let range = self
            .graph
            .length_ranges
            .get_mut(&(lower, u64::MAX))
            .ok_or(Missing("open slice length range"))?;
        if !std::mem::replace(&mut range.pair_prefix_accounted, true) {
            // The expanded slice plan selects the first constrained field
            // under the length test before folding the remaining fields.
            // The lower-bound chain ends at the last significant bit of
            // the comparison, with four apply operations per node.
            let bits = u64::BITS - lower.trailing_zeros();
            self.budget.account_saved_work(1 + 4 * bits);
        }
        Ok(())
    }

    fn exact_pair(
        &mut self,
        exact: u64,
        length: u32,
        left: u32,
        right: u32,
    ) -> Query<Option<CompiledDecision>> {
        let key = [length, left, right];
        if let Some(pair) = &self.graph.exact_pair
            && pair.key == key
        {
            self.budget.charge()?;
            return Ok(Some(CompiledDecision::Reused(pair.decision)));
        }
        let [first, last] = &self.graph.position_ranks;
        let ranked_positions = first.recent.path != last.recent.path
            && [left, right]
                .iter()
                .all(|&id| id >= 2 && (first.recent.decision == id || last.recent.decision == id));
        if !ranked_positions {
            // Text, references, and compound element patterns also produce
            // canonical decisions. Read their roots to establish that the
            // two constraints start at different projected places.
            let (Some(a), Some(b)) = (self.graph.get(left), self.graph.get(right)) else {
                return Ok(None);
            };
            if a.bit.path == b.bit.path {
                return Ok(None);
            }
            self.budget.charge_many(2)?;
        }
        self.budget.charge()?;
        let new_prefix = if self
            .graph
            .exact_pair
            .as_ref()
            .is_none_or(|pair| pair.key[0] != length)
        {
            let range = self
                .graph
                .length_ranges
                .get_mut(&(exact, exact))
                .ok_or(Missing("exact slice length range"))?;
            !std::mem::replace(&mut range.pair_prefix_accounted, true)
        } else {
            false
        };
        if new_prefix {
            // The ordered plan visits the shared prefix once per length
            // before applying it to the completed element predicate.
            self.budget.account_saved_work(1 + 4 * u64::BITS);
        }
        let fields = self.combine(Op::Intersection, left, right)?;
        let (decision, reused) =
            self.graph
                .attach_exact_length(exact, length, fields, &mut self.budget)?;
        if new_prefix && reused {
            // An open slice can already have this exact-length branch.
            // Keep the first explicit prefix's expanded application work
            // without rebuilding that intersection.
            self.budget.account_saved_work(4 * u64::BITS);
        }
        self.budget.charge()?;
        self.graph.exact_pair = Some(ExactPair { key, decision });
        Ok(Some(CompiledDecision::Built(decision)))
    }

    fn length_range(&mut self, path: u32, lower: u64, upper: u64) -> Query<u32> {
        if lower > upper {
            return Ok(EMPTY);
        }
        if lower == 0 && upper == u64::MAX {
            self.budget.charge()?;
            return Ok(FULL);
        }
        let bounds = (lower, upper);
        let previous = self
            .graph
            .length_ranges
            .get(&bounds)
            .map(|entry| entry.first);
        if let Some(cached) = previous {
            if let Some(decision) = cached.reuse(path, &mut self.budget)? {
                return Ok(decision);
            }
            let key = ProjectedLength { path, bounds };
            if let Some(cached) = self.graph.projected_lengths.get(&key)
                && let Some(decision) = cached.reuse(path, &mut self.budget)?
            {
                return Ok(decision);
            }
        } else {
            if self.graph.length_ranges.is_empty() {
                // Start the query's specialized length domain.
                self.budget.charge()?;
            }
            // Register the synthesized bounds once, independent of place.
            self.budget.charge()?;
        }
        let ranks = ranks::Ranks {
            low: lower.into(),
            high: upper.into(),
        };
        let built = self
            .graph
            .build_range(path, ranks, u64::MAX.into(), &mut self.budget)?;
        if previous.is_some() {
            // Independent slice fields often constrain the same lengths.
            // Keep the first place inline and allocate entries only for
            // other places that actually use these bounds.
            self.graph
                .projected_lengths
                .insert(ProjectedLength { path, bounds }, built);
        } else {
            self.graph.length_ranges.entry(bounds).or_default().first = built;
        }
        Ok(built.decision)
    }

    fn compile_slice_branch(&mut self, mut slice: SliceBranches, first: bool) -> Query<()> {
        if let Some(index) = slice.lengths.indices().next() {
            self.budget.charge()?;
            let length = self.graph.alias_lengths[index];
            slice.lengths.start += 1;
            // In a dense run, only the first alias can follow a gap.
            // Consecutive lengths have no intervening decision to combine.
            let gap = slice.minimum < length;
            if gap && !first {
                // The interval between two aliases reuses the generic
                // fields. Retain their visit cost in the expanded plan.
                self.budget.account_saved_work(slice.generic_work);
            }
            if gap {
                let before = self.length_range(slice.length_path, slice.minimum, length - 1)?;
                let branch = self.combine(Op::Intersection, before, slice.generic)?;
                self.accumulate_slice_branch(&mut slice, branch)?;
            } else if slice.fields.fold != FieldFold::DenseAliases {
                // An empty interval leaves the accumulated decision intact.
                // The general fold reports its intersection and union.
                self.budget.account_saved_work(2);
            }
            let equal = self.length_range(slice.length_path, length, length)?;
            let fields = Fields {
                length: SliceLength::Exact(length),
                ..slice.fields
            };
            slice.minimum = length + 1;
            self.graph.slice_branches.push(slice);
            self.graph.compile.push(Compile::SliceResume(equal));
            self.compile_fields(fields, None);
        } else {
            let lengths = self.length_range(slice.length_path, slice.minimum, u64::MAX)?;
            let tail = self.combine(Op::Intersection, lengths, slice.generic)?;
            let result = self.combine(Op::Union, slice.selected, tail)?;
            self.graph.compiled.push(result);
        }
        Ok(())
    }

    fn accumulate_slice_branch(&mut self, slice: &mut SliceBranches, branch: u32) -> Query<()> {
        slice.selected = if slice.fields.fold == FieldFold::DenseAliases && slice.selected == EMPTY
        {
            branch
        } else {
            self.combine(Op::Union, slice.selected, branch)?
        };
        Ok(())
    }

    fn witness(&self, root: TypeId, root_invalid: bool, mut decision: u32) -> Query<String> {
        let mut assignments: Vec<(u32, u128)> = Vec::new();
        while let Some(node) = self.graph.get(decision) {
            if assignments
                .last()
                .is_none_or(|&(path, _)| path != node.bit.path)
            {
                assignments.push((node.bit.path, 0));
            }
            if node.zero == EMPTY {
                assignments
                    .last_mut()
                    .ok_or(Missing("pattern witness assignment"))?
                    .1 |= 1 << (127 - node.bit.order);
                decision = node.one;
            } else {
                decision = node.zero;
            }
        }
        if assignments.is_empty() {
            return Ok("_".into());
        }
        let typed = &self.checker.typed;
        let mut constraints = Vec::with_capacity(assignments.len());
        for (path, rank) in assignments {
            let (path_text, ty, invalid) = self.describe_path(path, root, root_invalid)?;
            if typed.types.address_pattern(ty) {
                // An opaque rank names no address; any unmatched one will do.
                continue;
            }
            let value = match typed.types.get(ty) {
                Shape::Aggregate(def, nominal, _, _) => {
                    let info = &typed.aggregates.nominals[nominal as usize];
                    let first = info.variants.start;
                    let rank = u32::try_from(rank).map_err(|_| Missing("pattern variant rank"))?;
                    let ordinal = || {
                        first
                            .checked_add(rank)
                            .ok_or(Missing("pattern variant ordinal"))
                    };
                    let variant = if invalid || info.variants_info.fieldless {
                        ordinal()?
                    } else {
                        match self.facts.enums[&(Some(self.module), ty)] {
                            VariantRanks::All => ordinal()?,
                            VariantRanks::Filtered(ranks) => self.facts.filtered_variants
                                [ranks.indices()]
                            .get(rank as usize)
                            .copied()
                            .unwrap_or(info.variants.end),
                        }
                    };
                    if info.variants.contains(&variant) {
                        self.variant_name(def, variant)
                    } else {
                        "_".into()
                    }
                }
                Shape::Primitive(Primitive::Str) => {
                    if let Some(&id) = self
                        .graph
                        .strings
                        .get(usize::try_from(rank).map_err(|_| Missing("pattern text rank"))?)
                    {
                        let mut escaped = Vec::new();
                        crate::token_output::write_spelling(
                            &mut escaped,
                            typed.patterns.text.get(id),
                        )
                        .map_err(|_| Missing("escaped pattern text"))?;
                        format!(
                            "\"{}\"",
                            String::from_utf8(escaped)
                                .map_err(|_| Missing("UTF-8 pattern spelling"))?
                        )
                    } else {
                        "other string".into()
                    }
                }
                Shape::Primitive(primitive) => ranks::describe(primitive, rank)?,
                Shape::Pattern(..) => {
                    let (_, primitive) = typed
                        .types
                        .scalar_pattern_storage(ty)
                        .ok_or(Missing("pattern scalar type"))?;
                    ranks::describe(primitive, rank)?
                }
                _ => return Err(Missing("pattern decision domain").into()),
            };
            constraints.push(format!("{path_text} = {value}"));
        }
        if constraints.is_empty() {
            return Ok("_".into());
        }
        Ok(format!("{{ {} }}", constraints.join(", ")))
    }

    fn variant_name(&self, def: DefId, variant: u32) -> String {
        let info = &self.checker.typed.aggregates.variants[variant as usize];
        let graph = self.checker.graph;
        let name = graph.names.get(graph.def(def).name);
        let file = graph.modules.file(info.source.file);
        let Syntax::Variant(index) = graph.syntax(info.source) else {
            return name.into();
        };
        let variant = file
            .source
            .spelling(file.arena.items.variants[index as usize].name);
        format!("{name}::{variant}")
    }

    fn describe_path(
        &self,
        mut path: u32,
        mut ty: TypeId,
        mut invalid: bool,
    ) -> Query<(String, TypeId, bool)> {
        use crate::literal::number::IntType;
        use std::fmt::Write;

        let mut steps = Vec::new();
        while path != 0 {
            let info = self.graph.paths[path as usize];
            steps.push(info.step);
            path = info.parent;
        }
        // Project the witness from the typed scrutinee. Successful queries
        // need no separate per-path table of diagnostic domains.
        let typed = &self.checker.typed;
        let mut result = String::from("$");
        for step in steps.into_iter().rev() {
            ty = match (step, typed.types.get(ty)) {
                (Step::Deref(depth), Shape::Reference(..)) => {
                    invalid = true;
                    for _ in 0..depth {
                        let Shape::Reference(_, _, referent) = typed.types.get(ty) else {
                            unreachable!("invalid typed witness dereference");
                        };
                        result.push_str(".*");
                        ty = referent;
                    }
                    ty
                }
                (Step::Length, Shape::Slice(_)) => {
                    result.push_str(".len");
                    Primitive::Integer(IntType::Usize).ty()
                }
                (Step::Tuple(index), Shape::Tuple(fields)) => {
                    write!(result, ".{index}").map_err(|_| Missing("pattern witness path"))?;
                    typed.types.lists.get(fields)[index as usize]
                }
                (Step::Index(index), Shape::Array(item, _) | Shape::Slice(item)) => {
                    write!(result, "[{}]", array_length(index))
                        .map_err(|_| Missing("pattern witness path"))?;
                    item
                }
                (Step::FromEnd(offset), Shape::Slice(item)) => {
                    write!(result, "[-{offset}]").map_err(|_| Missing("pattern witness path"))?;
                    item
                }
                (Step::Nominal(id), Shape::Aggregate(..)) => {
                    let aggregates = &typed.aggregates;
                    let field = aggregates.fields[id as usize];
                    let variant = &aggregates.variants[aggregates
                        .variants
                        .partition_point(|variant| variant.fields.end <= id)];
                    if let Some(name) = field.name {
                        let file = self.checker.graph.modules.file(variant.source.file);
                        write!(result, ".{}", file.source.spelling(name.span()))
                            .map_err(|_| Missing("pattern witness path"))?;
                    } else {
                        write!(result, ".{}", id - variant.fields.start)
                            .map_err(|_| Missing("pattern witness path"))?;
                    }
                    aggregates.field_type(ty, id)
                }
                _ => return Err(Missing("typed witness projection").into()),
            };
        }
        Ok((result, ty, invalid))
    }
}

#[derive(Default)]
struct Intervals(BTreeMap<u128, u128>);

impl Intervals {
    fn contains(&self, range: ranks::Ranks, budget: &mut Budget) -> Query<bool> {
        budget.charge()?;
        Ok(self
            .0
            .range(..=range.low)
            .next_back()
            .is_some_and(|(_, &high)| high >= range.high))
    }

    fn insert(&mut self, range: ranks::Ranks, budget: &mut Budget) -> Query<()> {
        budget.charge()?;
        let (mut start, mut end) = (range.low, range.high);
        if let Some((&low, &high)) = self.0.range(..=start).next_back()
            && high.saturating_add(1) >= start
        {
            if high >= end {
                return Ok(());
            }
            start = low;
        }
        while let Some((&low, &high)) = self.0.range(start..=end.saturating_add(1)).next() {
            budget.charge()?;
            end = end.max(high);
            self.0.remove(&low);
        }
        self.0.insert(start, end);
        Ok(())
    }
}
