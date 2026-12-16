use crate::fasthash::HashMap;
use crate::names::types::ir::table_index;

use super::drop_origins::DropFacts;
use super::{Budget, Check, LoanFacts, MAX_INSPECTION_WORDS, RegionWord, RuntimeClasses};

const MAX_WORDS: usize = 500_000;
const BUDGET: &str = "runtime region state exceeds 500000 words";
const MIN_EQUIVALENCE_EDGES: usize = 64;

#[derive(Default)]
pub(super) struct Regions {
    words: HashMap<(u32, u32), Word>,
    pending: Vec<(u32, u32)>,
    all: Vec<bool>,
    edges: Vec<(u32, u32)>,
    offsets: Vec<u32>,
    versioned: bool,
    opaque: Vec<bool>,
    components: Vec<i32>,
    equivalence: Option<Box<RuntimeClasses>>,
    compacted: bool,
    inherited_rows: Option<Box<InheritedRows>>,
    inherit: bool,
}

#[derive(Default)]
struct InheritedRows {
    source: Vec<u32>,
    outgoing: Vec<u32>,
    extra_edges: Vec<(u32, u32)>,
}

const NO_ROW: u32 = u32::MAX;
const SEVERAL_ROWS: u32 = u32::MAX - 1;

#[derive(Default)]
struct Word {
    bits: u64,
    pending: u64,
}

impl Regions {
    pub(super) fn start(
        &mut self,
        proof: &LoanFacts<'_>,
        versioned: bool,
        inspect: bool,
    ) -> Check<()> {
        let (nodes, external) = proof.runtime_nodes();
        self.words.clear();
        self.pending.clear();
        self.all.clear();
        self.all.resize(nodes, false);
        self.versioned = versioned;
        self.opaque.clear();
        self.edges.clear();
        self.edges.extend(proof.runtime_edges());
        self.compacted = false;
        self.inherit = false;
        // Point sets coincide inside a cycle. Share their rows on larger
        // graphs. Reaching-definition analysis continues to use source IDs.
        if !versioned && self.edges.len() >= MIN_EQUIVALENCE_EDGES {
            let equivalence = self.equivalence.get_or_insert_with(Box::default);
            let representatives = equivalence.prepare(proof);
            self.compacted = representatives
                .iter()
                .enumerate()
                .any(|(region, &representative)| region != representative as usize);
            if self.compacted {
                self.edges.retain_mut(|(from, to)| {
                    *from = representatives[*from as usize];
                    *to = representatives[*to as usize];
                    *from != *to
                });
            }
        }
        self.edges.sort_unstable();
        self.edges.dedup();
        for region in (0..external).filter(|&region| region != 1) {
            self.full(self.representative(region))?;
        }
        if !inspect && !versioned && self.edges.len() >= MIN_EQUIVALENCE_EDGES {
            self.share_rows();
        }
        self.offsets.clear();
        self.offsets.resize(nodes + 1, 0);
        for &(from, _) in &self.edges {
            self.offsets[from as usize + 1] += 1;
        }
        for i in 1..self.offsets.len() {
            self.offsets[i] += self.offsets[i - 1];
        }
        Ok(())
    }

    fn share_rows(&mut self) {
        const MIN_FANOUT: u32 = 64;
        let rows = self.inherited_rows.get_or_insert_with(Box::default);
        rows.source.clear();
        rows.source.resize(self.all.len(), NO_ROW);
        rows.outgoing.clear();
        rows.outgoing.resize(self.all.len(), 0);
        for &(from, to) in &self.edges {
            if from == to || self.all[to as usize] {
                continue;
            }
            rows.outgoing[from as usize] += 1;
            let source = &mut rows.source[to as usize];
            *source = if *source == NO_ROW {
                from
            } else {
                SEVERAL_ROWS
            };
        }
        for (region, source) in rows.source.iter_mut().enumerate() {
            if rows.outgoing[region] != 0 || *source == SEVERAL_ROWS {
                *source = NO_ROW;
            }
        }
        // Keep a high-fanout row once and let its successors store just
        // their other points. High-fanout sources keep their full row so any
        // query needs at most one extra word lookup.
        for &(from, to) in &self.edges {
            let fanout = rows.outgoing[from as usize];
            if fanout >= MIN_FANOUT
                && rows.outgoing[to as usize] < MIN_FANOUT
                && !self.all[to as usize]
            {
                let source = &mut rows.source[to as usize];
                if *source == NO_ROW || rows.outgoing[*source as usize] < fanout {
                    *source = from;
                }
            }
        }
        for to in 0..rows.source.len() {
            let source = rows.source[to];
            if source != NO_ROW && rows.source[source as usize] != NO_ROW {
                rows.source[to] = NO_ROW;
            }
        }
        // An outgoing edge carries the local points and the inherited row.
        // An edge between two successors of the same row carries only the
        // local points. Deduplication shares the other outgoing demands.
        rows.extra_edges.clear();
        let before = self.edges.len();
        self.edges.retain(|&(from, to)| {
            let inherited = rows.source[from as usize];
            let target_source = rows.source[to as usize];
            if inherited != NO_ROW && inherited != target_source && !self.all[to as usize] {
                rows.extra_edges.push((inherited, to));
            }
            target_source != from
        });
        self.inherit = self.edges.len() != before;
        if !rows.extra_edges.is_empty() {
            self.edges.append(&mut rows.extra_edges);
            self.edges.sort_unstable();
            self.edges.dedup();
        }
    }

    // Region-wide facts are needed for writes without a reaching definition.
    // Keep them in the affected constraint components so they cannot restore
    // an unrelated owner's former loans.
    pub(super) fn mark_opaque(&mut self, writes: &[u32], budget: &mut Budget) -> Check<()> {
        if writes.is_empty() {
            return Ok(());
        }
        let nodes = self.all.len();
        budget.charge(nodes + self.edges.len() + writes.len())?;
        self.components.clear();
        self.components.resize(nodes, -1);
        for &(left, right) in &self.edges {
            let mut left = component(&mut self.components, left);
            let mut right = component(&mut self.components, right);
            if left != right {
                if self.components[left] > self.components[right] {
                    std::mem::swap(&mut left, &mut right);
                }
                self.components[left] += self.components[right];
                self.components[right] =
                    i32::try_from(left).map_err(|_| "too many runtime region components")?;
            }
        }
        self.opaque.resize(nodes, false);
        for &region in writes {
            self.opaque[component(&mut self.components, region)] = true;
        }
        for region in 0..nodes {
            let root = component(&mut self.components, table_index(region)?);
            self.opaque[region] = self.opaque[root];
        }
        Ok(())
    }

    pub(super) fn uses_origins(&self, region: u32) -> bool {
        self.versioned && !self.opaque.get(region as usize).copied().unwrap_or(false)
    }

    pub(super) fn versioned(&self) -> bool {
        self.versioned
    }

    pub(super) fn has_pointwise_uses(&self) -> bool {
        !self.versioned || !self.opaque.is_empty()
    }

    pub(super) fn seed(&mut self, region: u32, point: u32) -> Check<()> {
        self.add(self.representative(region), point / 64, 1 << (point % 64))
    }

    pub(super) fn seed_interval(
        &mut self,
        region: u32,
        mut first: u32,
        last: u32,
        budget: &mut Budget,
    ) -> Check<()> {
        let region = self.representative(region);
        while first <= last {
            budget.charge(1)?;
            let end = last.min(first | 63);
            let bits = (u64::MAX << (first % 64)) & (u64::MAX >> (63 - end % 64));
            self.add(region, first / 64, bits)?;
            first = end + 1;
        }
        Ok(())
    }

    fn add(&mut self, region: u32, word: u32, bits: u64) -> Check<()> {
        if self.all[region as usize] {
            return Ok(());
        }
        let value = self.words.entry((region, word)).or_default();
        let delta = bits & !value.bits;
        if delta != 0 {
            if value.pending == 0 {
                self.pending.push((region, word));
            }
            value.bits |= delta;
            value.pending |= delta;
            self.check_words()?;
        }
        Ok(())
    }

    fn full(&mut self, region: u32) -> Check<()> {
        if !std::mem::replace(&mut self.all[region as usize], true) {
            self.pending.push((region, u32::MAX));
            self.check_words()?;
        }
        Ok(())
    }

    fn check_words(&self) -> Check<()> {
        if self.words.len() + self.pending.len() > MAX_WORDS {
            return Err(BUDGET);
        }
        Ok(())
    }

    pub(super) fn solve(&mut self, budget: &mut Budget) -> Check<()> {
        while let Some((region, word)) = self.pending.pop() {
            let bits = if word == u32::MAX {
                0
            } else {
                let delta = std::mem::take(
                    &mut self
                        .words
                        .get_mut(&(region, word))
                        .ok_or("missing pending region word")?
                        .pending,
                );
                if self.all[region as usize] {
                    continue;
                }
                delta
            };
            let start = self.offsets[region as usize] as usize;
            let end = self.offsets[region as usize + 1] as usize;
            budget.charge(1 + end - start)?;
            for i in start..end {
                let (_, target) = self.edges[i];
                if word == u32::MAX {
                    self.full(target)?;
                } else {
                    self.add(target, word, bits)?;
                }
            }
        }
        Ok(())
    }

    pub(super) fn contains(&self, region: u32, point: u32) -> bool {
        let region = self.representative(region);
        self.whole_row(region) || self.solved_word(region, point / 64) & (1 << (point % 64)) != 0
    }

    pub(super) fn always_live(&self, region: u32) -> bool {
        self.whole_row(self.representative(region))
    }

    fn representative(&self, region: u32) -> u32 {
        if self.compacted {
            self.equivalence
                .as_ref()
                .map_or(region, |classes| classes.representative(region))
        } else {
            region
        }
    }

    fn inherited(&self, region: u32) -> Option<u32> {
        if !self.inherit {
            return None;
        }
        let source = self.inherited_rows.as_ref()?.source[region as usize];
        (source != NO_ROW).then_some(source)
    }

    fn whole_row(&self, region: u32) -> bool {
        self.all[region as usize]
            || self
                .inherited(region)
                .is_some_and(|source| self.all[source as usize])
    }

    fn solved_word(&self, region: u32, word: u32) -> u64 {
        let bits = |region| {
            self.words
                .get(&(region, word))
                .map_or(0, |value| value.bits)
        };
        bits(region) | self.inherited(region).map_or(0, bits)
    }

    pub(super) fn related(
        &self,
        region: u32,
        epoch: u32,
        marked: &mut [u32],
        work: &mut Vec<u32>,
        budget: &mut Budget,
    ) -> Check<()> {
        debug_assert!(!self.compacted);
        work.clear();
        marked[region as usize] = epoch;
        work.push(region);
        while let Some(region) = work.pop() {
            let first = self.offsets[region as usize] as usize;
            let end = self.offsets[region as usize + 1] as usize;
            budget.charge(1 + end - first)?;
            for &(_, longer) in &self.edges[first..end] {
                if marked[longer as usize] != epoch {
                    marked[longer as usize] = epoch;
                    work.push(longer);
                }
            }
        }
        Ok(())
    }

    pub(super) fn loan_at(&self, drops: &DropFacts, loan: u32, region: u32, point: u32) -> bool {
        self.contains(region, point) || drops.word(loan, point / 64) & (1 << (point % 64)) != 0
    }

    pub(super) fn loan_word(&self, drops: &DropFacts, loan: u32, region: u32, word: u32) -> u64 {
        let region = self.representative(region);
        if self.whole_row(region) {
            return u64::MAX;
        }
        let ordinary = self.solved_word(region, word);
        ordinary | drops.word(loan, word)
    }

    pub(super) fn covers(
        &self,
        drops: &DropFacts,
        loan: u32,
        region: u32,
        mut first: u32,
        last: u32,
        budget: &mut Budget,
    ) -> Check<bool> {
        let region = self.representative(region);
        if self.whole_row(region) {
            return Ok(true);
        }
        while first <= last {
            budget.charge(1)?;
            let word = first / 64;
            let end = last.min(first | 63);
            let mask = (u64::MAX << (first % 64)) & (u64::MAX >> (63 - end % 64));
            let ordinary = self.solved_word(region, word);
            if ordinary & mask != mask && (ordinary | drops.word(loan, word)) & mask != mask {
                return Ok(false);
            }
            first = end + 1;
        }
        Ok(true)
    }

    pub(super) fn snapshot(&self, points: u32) -> Check<Vec<RegionWord>> {
        debug_assert!(!self.inherit);
        let width = points.div_ceil(64);
        let regions = 0..table_index(self.all.len())?;
        let full = regions
            .clone()
            .filter(|&region| self.always_live(region))
            .count();
        let members = self.compacted.then(|| self.additional_members(regions.end));
        let sparse = self
            .words
            .keys()
            .filter(|&&(region, _)| !self.all[region as usize])
            .map(|&(region, _)| {
                members
                    .as_ref()
                    .map_or(1, |members| members[region as usize].count)
            })
            .sum::<usize>();
        let count = full * width as usize + sparse;
        if count > MAX_INSPECTION_WORDS {
            return Err("loan inspection exceeds 2000000 region and state words");
        }
        let mut result = Vec::with_capacity(count);
        for region in regions {
            if self.always_live(region) {
                for word in 0..width {
                    let bits = u64::MAX >> (64 - (points - word * 64).min(64));
                    result.push((region, word, bits));
                }
            }
        }
        for (&(region, word), value) in &self.words {
            if self.all[region as usize] {
                continue;
            }
            result.push((region, word, value.bits));
            if let Some(members) = &members {
                let mut next = members[region as usize].first;
                while next != u32::MAX {
                    result.push((next, word, value.bits));
                    next = members[next as usize].next;
                }
            }
        }
        result.sort_unstable();
        Ok(result)
    }

    fn additional_members(&self, count: u32) -> Vec<Members> {
        let mut members = vec![
            Members {
                count: 1,
                first: u32::MAX,
                next: u32::MAX
            };
            count as usize
        ];
        for region in 0..count {
            let representative = self.representative(region);
            if representative != region {
                let group = &mut members[representative as usize];
                group.count += 1;
                let next = std::mem::replace(&mut group.first, region);
                members[region as usize].next = next;
            }
        }
        members
    }
}

#[derive(Clone, Copy)]
struct Members {
    count: usize,
    first: u32,
    next: u32,
}

fn component(parent: &mut [i32], region: u32) -> usize {
    let mut node = region as usize;
    while parent[node] >= 0 {
        let next = parent[node] as usize;
        if parent[next] >= 0 {
            parent[node] = parent[next];
        }
        node = next;
    }
    node
}
