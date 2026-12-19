mod coverage;
pub(super) mod ranks;

use crate::names::types::FactResult;
use crate::names::types::store::length_words;
use std::io::{self, BufWriter, Write};
use std::num::NonZeroU32;

use super::{
    Checker, DefId, Graph, Missing, RegionFact, Result, Site, Syntax, TypeId, TypedCrate, Types,
    aggregates, site_key, store,
};

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(super) struct PatternId(NonZeroU32);

impl PatternId {
    pub(super) fn new(index: usize) -> Self {
        Self(crate::arena_index::slot(index))
    }

    pub(super) fn index(self) -> usize {
        (self.0.get() - 1) as usize
    }
}

impl std::fmt::Display for PatternId {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.index().fmt(out)
    }
}

#[derive(Clone, Copy)]
pub(super) struct Edges {
    pub(super) start: u32,
    pub(super) end: u32,
}

impl Edges {
    pub(super) fn new(start: usize, end: usize) -> Self {
        Self {
            start: crate::arena_index::offset(start),
            end: crate::arena_index::offset(end),
        }
    }

    pub(super) fn indices(self) -> std::ops::Range<usize> {
        self.start as usize..self.end as usize
    }
}

#[derive(Default, Clone, Copy)]
pub(super) struct PatternBindings {
    pub(super) needs_capture: bool,
    pub(super) has_alternatives: bool,
}

#[derive(Clone, Copy)]
pub(super) struct Selected<T> {
    pub(super) source: Site,
    pub(super) input: T,
    pub(super) kind: Kind<T>,
    pub(super) unconditional: bool,
    pub(super) specializes: bool,
    pub(super) bindings: PatternBindings,
}

#[derive(Clone, Copy)]
pub(super) enum Kind<T> {
    Wildcard,
    Range(u32),
    Text(u32),
    Bind {
        def: DefId,
        local: T,
        mutable: bool,
        capture: Capture,
        subpattern: Option<PatternId>,
    },
    Deref {
        mutable: bool,
        implicit: bool,
        structural: bool,
        pattern: PatternId,
    },
    Product {
        variant: Option<u32>,
        fields: Edges,
    },
    Slice {
        minimum: u32,
        exact: bool,
        fields: Edges,
    },
    Or(Edges),
}

#[derive(Clone, Copy)]
pub(super) enum Capture {
    Value,
    Ref(NonZeroU32, bool),
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(super) enum Member {
    Tuple(u32),
    Nominal(u32),
    Index([u32; 2]),
    FromEnd(u32),
    Subarray([u32; 2], [u32; 2]),
    Subslice(u32, u32),
}

impl Member {
    pub(super) fn index(index: u64) -> Self {
        Self::Index(length_words(index))
    }

    pub(super) fn subarray(start: u64, end: u64) -> Self {
        Self::Subarray(length_words(start), length_words(end))
    }
}

#[derive(Clone, Copy)]
pub(super) struct Field {
    pub(super) member: Member,
    pub(super) pattern: PatternId,
}

#[derive(Default)]
pub(super) struct Patterns {
    pub(super) roots: Vec<(Site, PatternId)>,
    pub(super) nodes: Vec<Selected<TypeId>>,
    pub(super) fields: Vec<Field>,
    pub(super) alternatives: Vec<PatternId>,
    pub(super) ranges: Vec<ranks::Ranks>,
    pub(super) text: Text,
    pub(super) specialization: bool,
    pub(super) pending_text: Vec<PendingText>,
    pub(super) deferred_ranges: Vec<DeferredRange>,
    pub(super) pending_products: Vec<(PatternId, DefId)>,
    pub(super) matches: Vec<Match>,
    pub(super) arms: Vec<Arm>,
    pub(super) bindings: Vec<Binding>,
    pub(super) conditions: Vec<Condition>,
    pub(super) chains: Vec<Site>,
}

pub(super) struct BodyPatternStart([usize; 8]);

#[derive(Default)]
pub(super) struct BodyPatterns {
    roots: Vec<(Site, PatternId)>,
    matches: Vec<Match>,
    conditions: Vec<Condition>,
    chains: Vec<Site>,
    bindings: Vec<Binding>,
    pending_text: Vec<PendingText>,
    deferred_ranges: Vec<DeferredRange>,
    pending_products: Vec<(PatternId, DefId)>,
}

impl BodyPatternStart {
    pub(super) fn new(patterns: &Patterns) -> Self {
        Self([
            patterns.roots.len(),
            patterns.matches.len(),
            patterns.conditions.len(),
            patterns.chains.len(),
            patterns.bindings.len(),
            patterns.pending_text.len(),
            patterns.deferred_ranges.len(),
            patterns.pending_products.len(),
        ])
    }

    pub(super) fn extract(&self, patterns: &mut Patterns) -> BodyPatterns {
        let [
            roots,
            matches,
            conditions,
            chains,
            bindings,
            text,
            ranges,
            products,
        ] = self.0;
        BodyPatterns {
            roots: patterns.roots.split_off(roots),
            matches: patterns.matches.split_off(matches),
            conditions: patterns.conditions.split_off(conditions),
            chains: patterns.chains.split_off(chains),
            bindings: patterns.bindings.split_off(bindings),
            pending_text: patterns.pending_text.split_off(text),
            deferred_ranges: patterns.deferred_ranges.split_off(ranges),
            pending_products: patterns.pending_products.split_off(products),
        }
    }
}

impl BodyPatterns {
    pub(super) fn exchange(&mut self, patterns: &mut Patterns) {
        use std::mem::swap;
        swap(&mut self.roots, &mut patterns.roots);
        swap(&mut self.matches, &mut patterns.matches);
        swap(&mut self.conditions, &mut patterns.conditions);
        swap(&mut self.chains, &mut patterns.chains);
        swap(&mut self.bindings, &mut patterns.bindings);
        swap(&mut self.pending_text, &mut patterns.pending_text);
        swap(&mut self.deferred_ranges, &mut patterns.deferred_ranges);
        swap(&mut self.pending_products, &mut patterns.pending_products);
    }

    pub(super) fn publish(self, patterns: &mut Patterns) {
        patterns.roots.extend(self.roots);
        patterns.matches.extend(self.matches);
        patterns.conditions.extend(self.conditions);
        patterns.chains.extend(self.chains);
        patterns.bindings.extend(self.bindings);
        patterns.pending_text.extend(self.pending_text);
        patterns.deferred_ranges.extend(self.deferred_ranges);
        patterns.pending_products.extend(self.pending_products);
    }
}

#[derive(Clone, Copy)]
pub(super) struct PendingText {
    pub(super) root: PatternId,
    pub(super) source: Site,
    pub(super) literal: u32,
    pub(super) referent: TypeId,
    pub(super) bytes: bool,
}

impl Checker<'_> {
    pub(super) fn complete_text_patterns(&mut self) -> Result<()> {
        self.complete_text_patterns_from(0)
    }

    pub(super) fn complete_text_patterns_from(&mut self, first: usize) -> Result<()> {
        for index in first..self.typed.patterns.pending_text.len() {
            let pending = self.typed.patterns.pending_text[index];
            let graph = self.graph;
            let file = graph.modules.file(pending.source.file);
            let patterns = &mut self.typed.patterns;
            file.arena
                .literals
                .with(&file.source, pending.literal, |literal| {
                    let crate::literal::Literal::String(_, value) = literal else {
                        unreachable!()
                    };
                    let referent = patterns.reserve(pending.source, pending.referent);
                    patterns.nodes[pending.root.index()].kind = Kind::Deref {
                        mutable: false,
                        implicit: false,
                        structural: false,
                        pattern: referent,
                    };
                    let kind = if pending.bytes {
                        if value.len() > 499_999 {
                            return Err(graph.type_diagnostic(
                                pending.source,
                                "pattern expansion work limit exceeded",
                            ));
                        }
                        patterns.byte_string(
                            &self.typed.types,
                            pending.source,
                            pending.referent,
                            value,
                        )
                    } else {
                        Kind::Text(patterns.text.intern(value))
                    };
                    patterns.nodes[referent.index()].kind = kind;
                    Ok(())
                })?;
        }
        self.typed.patterns.pending_text.truncate(first);
        Ok(())
    }
}

impl Patterns {
    pub(super) fn sort_sites(&mut self, index_matches: bool) {
        self.conditions
            .sort_unstable_by_key(|condition| site_key(condition.source));
        self.chains.sort_unstable_by_key(|&site| site_key(site));
        if index_matches {
            self.matches
                .sort_unstable_by_key(|entry| site_key(entry.source));
        }
        self.roots.sort_unstable_by_key(|&(site, _)| site_key(site));
    }

    pub(super) fn reserve(&mut self, source: Site, input: TypeId) -> PatternId {
        let id = PatternId::new(self.nodes.len());
        self.nodes.push(Selected {
            source,
            input,
            kind: Kind::Wildcard,
            unconditional: false,
            specializes: false,
            bindings: PatternBindings::default(),
        });
        id
    }

    pub(super) fn byte_string(
        &mut self,
        types: &Types,
        source: Site,
        input: TypeId,
        bytes: &[u8],
    ) -> Kind<TypeId> {
        let start = self.fields.len();
        let byte_ty = store::Primitive::Integer(crate::literal::number::IntType::U8).ty();
        for (index, &byte) in bytes.iter().enumerate() {
            let pattern = self.reserve(source, byte_ty);
            let range = crate::arena_index::offset(self.ranges.len());
            self.ranges.push(ranks::Ranks {
                low: byte.into(),
                high: byte.into(),
            });
            self.nodes[pattern.index()].kind = Kind::Range(range);
            self.fields.push(Field {
                member: Member::index(index as u64),
                pattern,
            });
        }
        let fields = Edges::new(start, self.fields.len());
        if matches!(types.get(input), store::Shape::Slice(_)) {
            Kind::Slice {
                minimum: crate::arena_index::offset(bytes.len()),
                exact: true,
                fields,
            }
        } else {
            Kind::Product {
                variant: None,
                fields,
            }
        }
    }
}

#[derive(Default)]
pub(super) struct Text {
    bytes: Vec<u8>,
    entries: Vec<Edges>,
    index: crate::arena_index::ArenaIndex<u32>,
    hash: crate::fasthash::Build,
}

impl Text {
    pub(super) fn clear(&mut self) {
        self.bytes.clear();
        self.entries.clear();
        self.index.clear();
    }

    pub(super) fn get(&self, id: u32) -> &[u8] {
        &self.bytes[self.entries[id as usize].indices()]
    }

    pub(super) fn intern(&mut self, text: &[u8]) -> u32 {
        use std::hash::BuildHasher;
        let hash = self.hash.hash_one(text);
        if let Some(&id) = self.index.find(hash, |&id| self.get(id) == text) {
            return id;
        }
        let id = self.push(text);
        self.index.insert_unique(hash, id, |&id| {
            self.hash
                .hash_one(&self.bytes[self.entries[id as usize].indices()])
        });
        id
    }

    pub(super) fn push(&mut self, text: &[u8]) -> u32 {
        let id = crate::arena_index::offset(self.entries.len());
        let start = self.bytes.len();
        self.bytes.extend_from_slice(text);
        self.entries.push(Edges::new(start, self.bytes.len()));
        id
    }
}

#[derive(Clone, Copy)]
pub(super) enum LimitValue {
    Rank(u128),
    Constant(Site, DefId),
}

#[derive(Clone, Copy)]
pub(super) struct DeferredRange {
    pub(super) source: Site,
    pub(super) range: u32,
    pub(super) primitive: store::Primitive,
    pub(super) lower: LimitValue,
    pub(super) upper: LimitValue,
    pub(super) exclusive: bool,
    pub(super) single: bool,
}

impl DeferredRange {
    pub(super) fn complete(
        self,
        graph: &Graph,
        mut rank: impl FnMut(LimitValue) -> Result<u128>,
    ) -> Result<ranks::Ranks> {
        let low = rank(self.lower)?;
        let high = if self.single {
            Some(low)
        } else {
            rank(self.upper)?.checked_sub(u128::from(self.exclusive))
        };
        let Some(high) = high.filter(|&high| low <= high) else {
            return Err(graph.type_diagnostic(self.source, "empty scalar pattern range"));
        };
        Ok(ranks::Ranks { low, high })
    }
}

#[derive(Clone, Copy)]
pub(super) struct Match {
    pub(super) source: Site,
    pub(super) input: Site,
    pub(super) arms: Edges,
    pub(super) uninhabited: bool,
    pub(super) work: u32,
    pub(super) module: super::super::ModuleId,
    pub(super) invalid: bool,
    pub(super) checked: bool,
}

#[derive(Clone, Copy)]
pub(super) struct Arm {
    pub(super) source: Site,
    pub(super) pattern: PatternId,
    pub(super) guard: Option<Site>,
    pub(super) value: Site,
    pub(super) useful: bool,
}

#[derive(Clone, Copy)]
pub(super) struct Binding {
    pub(super) source: Site,
    pub(super) pattern: PatternId,
    pub(super) module: super::super::ModuleId,
    pub(super) invalid: bool,
}

#[derive(Clone, Copy)]
pub(super) struct Condition {
    pub(super) source: Site,
    pub(super) input: Site,
    pub(super) pattern: PatternId,
    pub(super) otherwise: Option<Site>,
}

impl TypedCrate {
    pub(crate) fn write_patterns(&self, output: impl Write) -> io::Result<()> {
        let mut out = BufWriter::new(output);
        let patterns = &self.patterns;
        writeln!(out, "selected-patterns 1")?;
        self.types.write_table(&mut out, &self.generic_parameters)?;
        for &(source, id) in &patterns.roots {
            writeln!(out, "root {source} pattern={id}")?;
        }
        for (id, node) in patterns.nodes.iter().enumerate() {
            write!(
                out,
                "pattern {id} source={} input={} ",
                node.source, node.input
            )?;
            match node.kind {
                Kind::Wildcard => write!(out, "wildcard")?,
                Kind::Range(id) => write!(out, "range={id}")?,
                Kind::Text(id) => {
                    write!(out, "text=\"")?;
                    crate::token_output::write_spelling(&mut out, patterns.text.get(id))?;
                    write!(out, "\"")?;
                }
                Kind::Bind {
                    def,
                    local,
                    mutable,
                    capture,
                    subpattern,
                } => {
                    write!(
                        out,
                        "bind def={def} local={local} mutable={mutable} capture="
                    )?;
                    match capture {
                        Capture::Value => write!(out, "value")?,
                        Capture::Ref(region, mutable) => {
                            let mode = if mutable { "ref-mut" } else { "ref" };
                            write!(out, "{mode} region=region:{region} loan=pending")?;
                        }
                    }
                    optional(&mut out, " subpattern=", subpattern)?;
                }
                Kind::Deref {
                    mutable,
                    implicit,
                    pattern,
                    ..
                } => {
                    write!(
                        out,
                        "deref mutable={mutable} implicit={implicit} pattern={pattern}"
                    )?;
                }
                Kind::Product { variant, fields } => {
                    optional(&mut out, "product variant=", variant)?;
                    write!(out, " fields={}:{}", fields.start, fields.end)?;
                }
                Kind::Slice {
                    minimum,
                    exact,
                    fields,
                } => {
                    write!(
                        out,
                        "slice minimum={minimum} exact={exact} fields={}:{}",
                        fields.start, fields.end
                    )?;
                }
                Kind::Or(edges) => write!(out, "or alternatives={}:{}", edges.start, edges.end)?,
            }
            writeln!(out)?;
        }
        for (id, field) in patterns.fields.iter().enumerate() {
            write!(out, "field {id} ")?;
            match field.member {
                Member::Tuple(index) => write!(out, "tuple={index}")?,
                Member::Nominal(index) => write!(out, "nominal={index}")?,
                Member::Index(index) => write!(out, "index={}", store::array_length(index))?,
                Member::FromEnd(offset) => write!(out, "from-end={offset}")?,
                Member::Subarray(start, end) => write!(
                    out,
                    "subarray={}:{}",
                    store::array_length(start),
                    store::array_length(end)
                )?,
                Member::Subslice(prefix, suffix) => write!(out, "subslice={prefix}:{suffix}")?,
            }
            writeln!(out, " pattern={}", field.pattern)?;
        }
        for (id, pattern) in patterns.alternatives.iter().enumerate() {
            writeln!(out, "alternative {id} pattern={pattern}")?;
        }
        for (id, range) in patterns.ranges.iter().enumerate() {
            writeln!(out, "range {id} ranks={}:{}", range.low, range.high)?;
        }
        for (id, m) in patterns.matches.iter().enumerate() {
            writeln!(
                out,
                "match {id} source={} input={} arms={}:{} exhaustive=true uninhabited={} work={}",
                m.source, m.input, m.arms.start, m.arms.end, m.uninhabited, m.work
            )?;
        }
        for (id, arm) in patterns.arms.iter().enumerate() {
            write!(
                out,
                "arm {id} source={} pattern={}",
                arm.source, arm.pattern
            )?;
            optional(&mut out, " guard=", arm.guard)?;
            writeln!(out, " useful={} value={}", arm.useful, arm.value)?;
        }
        for condition in &patterns.conditions {
            write!(
                out,
                "condition source={} input={} pattern={}",
                condition.source, condition.input, condition.pattern
            )?;
            optional(&mut out, " otherwise=", condition.otherwise)?;
            writeln!(out)?;
        }
        for fact in &self.regions {
            if matches!(fact, RegionFact::Variable { .. }) {
                fact.write(&mut out)?;
            }
        }
        for fact in &self.regions {
            if matches!(
                fact,
                RegionFact::Equal { .. } | RegionFact::AliasEqual { .. }
            ) {
                fact.write(&mut out)?;
            }
        }
        for fact in &self.regions {
            if matches!(fact, RegionFact::Coercion { .. }) {
                fact.write(&mut out)?;
            }
        }
        out.write_all(b"eof ")?;
        self.write_pattern_counts(&mut out)?;
        out.flush()
    }

    pub(crate) fn write_pattern_counts(&self, mut out: impl Write) -> io::Result<()> {
        let patterns = &self.patterns;
        let work: u64 = patterns.matches.iter().map(|m| u64::from(m.work)).sum();
        let mut vars = 0usize;
        let mut equals = 0usize;
        for fact in &self.regions {
            match fact {
                RegionFact::Variable { .. } => vars += 1,
                RegionFact::Equal { .. } | RegionFact::AliasEqual { .. } => equals += 1,
                _ => {}
            }
        }
        writeln!(
            out,
            "roots={} patterns={} fields={} alternatives={} ranges={} matches={} arms={} coverage-work={work} region-vars={vars} region-equalities={equals} conditions={} chains={}",
            patterns.roots.len(),
            patterns.nodes.len(),
            patterns.fields.len(),
            patterns.alternatives.len(),
            patterns.ranges.len(),
            patterns.matches.len(),
            patterns.arms.len(),
            patterns.conditions.len(),
            patterns.chains.len(),
        )
    }
}

fn optional(
    out: &mut impl Write,
    prefix: &str,
    value: Option<impl std::fmt::Display>,
) -> io::Result<()> {
    match value {
        Some(value) => write!(out, "{prefix}{value}"),
        None => write!(out, "{prefix}-"),
    }
}

impl Patterns {
    pub(super) fn root(&self, site: Site) -> Option<PatternId> {
        self.roots
            .binary_search_by_key(&site_key(site), |&(source, _)| site_key(source))
            .ok()
            .map(|index| self.roots[index].1)
    }

    pub(super) fn condition_at(&self, site: Site) -> Option<Condition> {
        self.conditions
            .binary_search_by_key(&site_key(site), |condition| site_key(condition.source))
            .ok()
            .map(|index| self.conditions[index])
    }

    pub(super) fn is_chain(&self, site: Site) -> bool {
        self.chains
            .binary_search_by_key(&site_key(site), |&source| site_key(source))
            .is_ok()
    }

    pub(super) fn match_at(&self, site: Site) -> Option<Match> {
        self.matches
            .binary_search_by_key(&site_key(site), |m| site_key(m.source))
            .ok()
            .map(|index| self.matches[index])
    }

    pub(super) fn unconditional(&self, root: PatternId) -> bool {
        self.nodes[root.index()].unconditional
    }

    pub(super) fn unconditional_repeat(&self, node: Selected<TypeId>, fields: Edges) -> bool {
        node.unconditional && !node.bindings.needs_capture && self.repeat_child(fields).is_some()
    }

    fn repeat_child(&self, fields: Edges) -> Option<PatternId> {
        // Only the constant repeat translator shares an ID across distinct
        // fields of a product. In that case every field uses the same ID.
        if fields.end - fields.start < 2 {
            return None;
        }
        let first = self.fields[fields.start as usize].pattern;
        (self.fields[(fields.end - 1) as usize].pattern == first).then_some(first)
    }

    pub(super) fn classify(
        &mut self,
        start: usize,
        types: &Types,
        aggregates: &aggregates::Aggregates,
    ) -> FactResult<()> {
        for index in (start..self.nodes.len()).rev() {
            self.classify_node(index, types, aggregates)?;
        }
        Ok(())
    }

    pub(super) fn classify_body(
        &mut self,
        types: &Types,
        aggregates: &aggregates::Aggregates,
    ) -> FactResult<()> {
        let mut seen = crate::fasthash::HashSet::default();
        let mut work: Vec<_> = self.roots.iter().map(|&(_, id)| (id, false)).collect();
        while let Some((id, children_ready)) = work.pop() {
            if children_ready {
                self.classify_node(id.index(), types, aggregates)?;
                continue;
            }
            if !seen.insert(id) {
                continue;
            }
            work.push((id, true));
            match self.nodes[id.index()].kind {
                Kind::Bind {
                    subpattern: Some(child),
                    ..
                }
                | Kind::Deref { pattern: child, .. } => work.push((child, false)),
                Kind::Product { fields, .. } | Kind::Slice { fields, .. } => {
                    work.extend(
                        self.fields[fields.indices()]
                            .iter()
                            .map(|field| (field.pattern, false)),
                    );
                }
                Kind::Or(edges) => work.extend(
                    self.alternatives[edges.indices()]
                        .iter()
                        .map(|&child| (child, false)),
                ),
                _ => {}
            }
        }
        Ok(())
    }

    fn classify_node(
        &mut self,
        index: usize,
        types: &Types,
        aggregates: &aggregates::Aggregates,
    ) -> FactResult<()> {
        let mut node = self.nodes[index];
        // Classification depends on the child facts alone. The full
        // edge range remains available for decision and capture places.
        if let Kind::Product { fields, .. } = &mut node.kind
            && self.repeat_child(*fields).is_some()
        {
            fields.end = fields.start + 1;
        }
        let specializes = matches!(node.kind, Kind::Text(_) | Kind::Slice { .. })
            || self.specialization
                && match node.kind {
                    Kind::Bind {
                        subpattern: Some(child),
                        ..
                    }
                    | Kind::Deref { pattern: child, .. } => self.nodes[child.index()].specializes,
                    Kind::Product { fields, .. } => self.fields[fields.indices()]
                        .iter()
                        .any(|field| self.nodes[field.pattern.index()].specializes),
                    Kind::Or(edges) => self.alternatives[edges.indices()]
                        .iter()
                        .any(|child| self.nodes[child.index()].specializes),
                    _ => false,
                };
        self.specialization |= specializes;
        self.nodes[index].specializes = specializes;
        // Dereferences retain their pending reference operations even
        // when the adjusted pattern has no binding.
        self.nodes[index].bindings.needs_capture = match node.kind {
            Kind::Bind { .. } => true,
            Kind::Deref {
                pattern,
                structural,
                ..
            } => {
                // Structural constant patterns complete all reads during the decision.
                !structural && !matches!(self.nodes[pattern.index()].kind, Kind::Text(_))
            }
            Kind::Product { fields, .. } | Kind::Slice { fields, .. } => self.fields
                [fields.indices()]
            .iter()
            .any(|field| self.nodes[field.pattern.index()].bindings.needs_capture),
            Kind::Or(edges) => self.alternatives[edges.indices()]
                .iter()
                .any(|child| self.nodes[child.index()].bindings.needs_capture),
            Kind::Wildcard | Kind::Range(_) | Kind::Text(_) => false,
        };
        self.nodes[index].bindings.has_alternatives = match node.kind {
            Kind::Or(_) => true,
            Kind::Bind {
                subpattern: Some(child),
                ..
            }
            | Kind::Deref { pattern: child, .. } => {
                self.nodes[child.index()].bindings.has_alternatives
            }
            Kind::Product { fields, .. } | Kind::Slice { fields, .. } => self.fields
                [fields.indices()]
            .iter()
            .any(|field| self.nodes[field.pattern.index()].bindings.has_alternatives),
            _ => false,
        };
        self.nodes[index].unconditional = match node.kind {
            Kind::Text(_) => false,
            // A raw-pointer constant is never irrefutable.
            Kind::Range(_) if types.address_pattern(node.input) => false,
            Kind::Range(id) => {
                let (_, ty) = types
                    .scalar_pattern_storage(node.input)
                    .ok_or(Missing("scalar pattern storage"))?;
                let bounds = self.ranges[id as usize];
                bounds.low == 0 && Some(bounds.high) == ranks::maximum(ty)
            }
            Kind::Wildcard
            | Kind::Bind {
                subpattern: None, ..
            } => true,
            Kind::Bind {
                subpattern: Some(child),
                ..
            }
            | Kind::Deref { pattern: child, .. } => self.unconditional(child),
            Kind::Product { variant, fields } => {
                (variant.is_none()
                    || match types.get(node.input) {
                        store::Shape::Aggregate(_, nominal, _, _) => {
                            !aggregates.nominals[nominal as usize]
                                .variants_info
                                .open_enum
                                && aggregates.variants(nominal).len() == 1
                        }
                        _ => false,
                    })
                    && fields
                        .indices()
                        .all(|field| self.unconditional(self.fields[field].pattern))
            }
            Kind::Slice {
                minimum,
                exact,
                fields,
            } => {
                !exact
                    && minimum == 0
                    && fields
                        .indices()
                        .all(|field| self.unconditional(self.fields[field].pattern))
            }
            Kind::Or(edges) => self.unconditional(self.alternatives[edges.start as usize]),
        };
        Ok(())
    }
}
