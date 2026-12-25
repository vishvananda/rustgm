use crate::fasthash::{HashMap, HashSet};
use std::collections::VecDeque;

use super::coexistence::{Coexistence, Redefinition, Renewal};
use super::drop_origins::DropFacts;
use super::places::{Kind, Places, Root, Step};
use super::points::Points;
use super::provenance::{Candidate, Location, Provenance, Visit};
use super::regions::Regions;
use super::{
    BlockId, BodyKind, BorrowKind, Budget, Check, Context, Instruction, LoanFacts, LocalId,
    LocalRole, NodeId, PathId, Place, ProjectionKind, ReadKind, RegionWalk, Result, Rvalue, Shape,
    StateWord, Statement, TypedCrate, ValueId,
};

mod expiration;
use expiration::Expirations;

const MAX_BLOCK_WORDS: usize = 4_000_000;
const MAX_STATE_WORDS: usize = 2_000_000;
const MAX_CACHED_LOAN_WORDS: usize = 512;
const CONFLICT: &str = "access conflicts with a live reference loan";
const EXPIRED: &str = "borrowed temporary does not live long enough";

#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Word {
    index: u32,
    live: u64,
    activated: u64,
}

#[derive(Clone, Copy)]
enum Access {
    Read,
    ShallowRead,
    Tag(ValueId),
    Metadata,
    Write,
    CaptureWrite,
    ShallowWrite,
    EndStorage,
    Reserve,
}

impl Access {
    fn shallow(self) -> bool {
        matches!(
            self,
            Self::ShallowRead
                | Self::Tag(_)
                | Self::ShallowWrite
                | Self::EndStorage
                | Self::Metadata
        )
    }

    fn conflicting(self, word: Word, masks: Masks) -> u64 {
        word.live
            & match self {
                Self::Read | Self::ShallowRead | Self::Tag(_) | Self::Metadata => {
                    masks.immediate | word.activated
                }
                Self::Reserve => masks.unique,
                Self::Write | Self::CaptureWrite | Self::ShallowWrite | Self::EndStorage => {
                    u64::MAX
                }
            }
    }
}

#[derive(Clone, Copy, Default)]
struct Masks {
    shared_static: u64,
    whole_body: u64,
    immediate: u64,
    unique: u64,
}

#[derive(Clone, Copy)]
struct LoanWord {
    loan: u32,
    word: u32,
    bits: u64,
}

impl LoanWord {
    const EMPTY: Self = Self {
        loan: 0,
        word: u32::MAX,
        bits: 0,
    };
}

// Keep the two 64-bit masks together. Sparse word IDs have their own
// arena so the block-state bound applies to 16-byte mask pairs.
#[derive(Default)]
struct BlockWords {
    indices: Vec<u32>,
    bits: Vec<(u64, u64)>,
}

impl BlockWords {
    fn len(&self) -> usize {
        self.bits.len()
    }

    fn iter(&self) -> impl Iterator<Item = Word> + '_ {
        self.indices
            .iter()
            .zip(&self.bits)
            .map(|(&index, &(live, activated))| Word {
                index,
                live,
                activated,
            })
    }

    fn replace(&mut self, row: &[Word]) {
        self.indices.clear();
        self.bits.clear();
        self.indices.reserve_exact(row.len());
        self.bits.reserve_exact(row.len());
        self.indices.extend(row.iter().map(|word| word.index));
        self.bits
            .extend(row.iter().map(|word| (word.live, word.activated)));
    }
}

#[derive(Default)]
pub(super) struct State {
    entries: Vec<BlockWords>,
    row: Vec<Word>,
    merge: Vec<Word>,
    pending: VecDeque<BlockId>,
    queued: Vec<bool>,
    replay: Vec<BlockId>,
    storage_ends: Vec<(u32, ValueId)>,
    provenance: Provenance,
    coexistence: Coexistence,
    candidates: Vec<Candidate>,
    forwarded: Vec<u32>,
    relayed_by_root: HashMap<Root, std::ops::Range<usize>>,
    relayed_loans: Vec<u32>,
    reborrow_fallback: Vec<(u32, u32, Location)>,
    activations: HashMap<ValueId, Vec<u32>>,
    masks: Vec<Masks>,
    loan_words: Vec<LoanWord>,
    expirations: Option<Box<Expirations>>,
    pub(super) trace: Vec<StateWord>,
}

impl State {
    #[expect(
        clippy::too_many_arguments,
        reason = "loan checking borrows separate point, region, drop and place proofs and optionally records inspection rows"
    )]
    pub(super) fn verify(
        &mut self,
        cx: &Context<'_>,
        (typed, proof): (&TypedCrate, &LoanFacts<'_>),
        points: &Points,
        regions: &Regions,
        drop_facts: &DropFacts,
        places: &mut Places,
        budget: &mut Budget,
        inspect: bool,
    ) -> Result<()> {
        self.trace.clear();
        if places.loans.is_empty() {
            return Ok(());
        }
        let blocks = cx.blocks();
        self.entries.clear();
        self.entries.resize_with(blocks.len(), BlockWords::default);
        self.queued.clear();
        self.queued.resize(blocks.len(), false);
        self.pending.clear();
        self.pending.extend(points.order.iter().copied());
        for &block in &points.order {
            self.queued[block.index()] = true;
        }
        self.activations.clear();
        self.masks.clear();
        self.masks
            .resize(places.loans.len().div_ceil(64), Masks::default());
        let expirations = (!inspect && places.loans.len() >= 128)
            .then(|| self.expirations.get_or_insert_with(Box::default).as_mut());
        self.loan_words.clear();
        if expirations.is_none() {
            let cache_size = places
                .loans
                .len()
                .min(MAX_CACHED_LOAN_WORDS)
                .next_power_of_two();
            self.loan_words.resize(cache_size, LoanWord::EMPTY);
        }
        for (loan, entry) in places.loans.iter().enumerate() {
            let mask = &mut self.masks[loan / 64];
            let bit = 1 << (loan % 64);
            // The permission pass already excludes mutable borrows of an
            // immutable static. Its direct shared loans can never conflict
            // or expire. Keep their provenance and inspection rows, without
            // carrying them through the conflict state in ordinary checks.
            if !inspect
                && entry.kind == Kind::Shared
                && !places[entry.path].dereference
                && let Root::Static(def) = places[entry.path].root
                && !proof.mutable_static(def)
            {
                mask.shared_static |= bit;
            }
            if regions.always_live(entry.region) {
                mask.whole_body |= bit;
            }
            if entry.kind == Kind::Mutable {
                mask.immediate |= bit;
            }
            if entry.kind != Kind::Shared {
                mask.unique |= bit;
            }
            if let Some(&call) = cx
                .model
                .two_phase
                .get(&(cx.body.values.first() + entry.value.index()))
            {
                self.activations
                    .entry(call)
                    .or_default()
                    .push(u32::try_from(loan)?);
            }
        }
        self.provenance
            .build(cx, points, places, budget)
            .map_err(|msg| proof.error(cx.body.source, msg))?;
        places
            .prepare_place_index(budget)
            .map_err(|msg| proof.error(cx.body.source, msg))?;
        index_relayed_loans(
            &self.provenance,
            places,
            &mut self.relayed_by_root,
            &mut self.relayed_loans,
            budget,
        )
        .map_err(|msg| proof.error(cx.body.source, msg))?;
        self.storage_ends.clear();
        for (&value, end) in &cx.model.temporary_ends {
            if !points.reached[end.block.index()] {
                continue;
            }
            let point = points.block(end.block).start + end.statement
                - blocks[end.block.index()].statements.start;
            for loan in self.provenance.in_root(Root::Value(value)) {
                budget
                    .charge(1)
                    .map_err(|msg| proof.error(cx.body.source, msg))?;
                let region = places.loans[loan as usize].region;
                if regions.loan_at(drop_facts, loan, region, point) {
                    self.storage_ends.push((point, value));
                    break;
                }
            }
        }
        self.storage_ends.sort_unstable();
        self.coexistence.clear();
        let tags = super::guards::TagTests::collect(cx, places, budget)
            .map_err(|msg| proof.error(cx.body.source, msg))?;
        let mut transfer = Transfer {
            cx,
            tags,
            points,
            regions,
            drop_facts,
            places,
            budget,
            activations: &self.activations,
            masks: &self.masks,
            loan_words: &mut self.loan_words,
            expirations,
            provenance: &mut self.provenance,
            coexistence: &mut self.coexistence,
            candidates: &mut self.candidates,
            forwarded: &mut self.forwarded,
            relayed_by_root: &self.relayed_by_root,
            relayed_loans: &self.relayed_loans,
            reborrow_fallback: &mut self.reborrow_fallback,
            storage_ends: &[],
            expired_temporary: None,
        };
        let mut words = 0;
        while let Some(block) = self.pending.pop_front() {
            let index = block.index();
            self.queued[index] = false;
            self.row.clear();
            self.row.extend(self.entries[index].iter());
            transfer
                .block(block, &mut self.row, false, None)
                .map_err(|(node, msg)| proof.error(cx.body.source.child(node), msg))?;
            if self.row.is_empty() {
                continue;
            }
            for next in blocks[index].terminator.successors().into_iter().flatten() {
                let entry = &mut self.entries[next.index()];
                let prior = entry.len();
                transfer
                    .budget
                    .charge(prior + self.row.len())
                    .map_err(|msg| proof.error(cx.body.source, msg))?;
                if merge(entry, &self.row, &mut self.merge) {
                    words = words + self.merge.len() - prior;
                    if words > MAX_BLOCK_WORDS {
                        return Err(
                            proof.error(cx.body.source, "loan block state exceeds 4000000 words")
                        );
                    }
                    entry.replace(&self.merge);
                    if !std::mem::replace(&mut self.queued[next.index()], true) {
                        self.pending.push_back(next);
                    }
                }
            }
        }
        self.replay.clear();
        self.replay.extend(points.order.iter().copied());
        self.replay
            .sort_unstable_by_key(|id| (blocks[id.index()].statements.start, id.index()));
        transfer.storage_ends = &self.storage_ends;
        for &id in &self.replay {
            self.row.clear();
            self.row.extend(self.entries[id.index()].iter());
            transfer
                .block(id, &mut self.row, true, inspect.then_some(&mut self.trace))
                .map_err(|(node, msg)| {
                    let source =
                        if msg == CONFLICT && matches!(cx.body.kind, BodyKind::Initializer(_)) {
                            cx.body.source
                        } else {
                            cx.body.source.child(node)
                        };
                    proof.error(source, msg)
                })?;
        }
        if let Some((value, loan)) = transfer.expired_temporary
            && let Some(source) = transfer.provenance.value_source(cx, points, value)
        {
            let source = transfer
                .expired_closure_call(typed, proof, &self.replay, (value, loan))
                .unwrap_or(source);
            return Err(proof.error(cx.body.source.child(source), EXPIRED));
        }
        self.trace
            .sort_unstable_by_key(|&(point, word, _, _)| (point, word));
        Ok(())
    }
}

fn index_relayed_loans(
    provenance: &Provenance,
    places: &Places,
    relayed_by_root: &mut HashMap<Root, std::ops::Range<usize>>,
    relayed_loans: &mut Vec<u32>,
    budget: &mut Budget,
) -> Check<()> {
    relayed_by_root.clear();
    relayed_loans.clear();
    let mut pairs = Vec::new();
    for loan in 0..places.loans.len() {
        let loan = super::super::table_index(loan)?;
        let origins = provenance.loan(loan);
        if let Some(first) = origins.first()
            && places[first.path].dereference
        {
            let root = places[first.path].root;
            budget.charge(origins.len())?;
            if origins
                .iter()
                .all(|origin| places.through_root(origin.path, root))
            {
                pairs.push((root, loan));
            }
        }
    }
    pairs.sort_unstable();
    relayed_loans.reserve(pairs.len());
    let mut start = 0;
    while start < pairs.len() {
        let root = pairs[start].0;
        let mut end = start + 1;
        while end < pairs.len() && pairs[end].0 == root {
            end += 1;
        }
        relayed_by_root.insert(root, start..end);
        for &(_, loan) in &pairs[start..end] {
            relayed_loans.push(loan);
        }
        start = end;
    }
    Ok(())
}

// Follow only the lifetime requirements that could keep this loan alive.
// The proof stores propagation edges from shorter regions to longer ones.
fn shorter_regions(proof: &LoanFacts<'_>, region: u32) -> HashSet<u32> {
    let mut edges: Vec<_> = proof
        .runtime_edges()
        .map(|(short, long)| (long, short))
        .collect();
    edges.sort_unstable();
    let mut visited = HashSet::from_iter([region]);
    let mut pending = vec![region];
    while let Some(region) = pending.pop() {
        let start = edges.partition_point(|&(long, _)| long < region);
        for &(long, short) in &edges[start..] {
            if long != region {
                break;
            }
            if visited.insert(short) {
                pending.push(short);
            }
        }
    }
    visited
}

fn merge(entry: &BlockWords, row: &[Word], scratch: &mut Vec<Word>) -> bool {
    scratch.clear();
    let mut left = entry.iter().peekable();
    let mut right = row.iter().copied().peekable();
    while let (Some(&a), Some(&b)) = (left.peek(), right.peek()) {
        use std::cmp::Ordering::{Equal, Greater, Less};
        scratch.push(match a.index.cmp(&b.index) {
            Less => {
                left.next();
                a
            }
            Greater => {
                right.next();
                b
            }
            Equal => {
                left.next();
                right.next();
                Word {
                    index: a.index,
                    live: a.live | b.live,
                    activated: a.activated | b.activated,
                }
            }
        });
    }
    scratch.extend(left);
    scratch.extend(right);
    entry.len() != scratch.len() || !entry.iter().eq(scratch.iter().copied())
}

struct Transfer<'a, 'b> {
    tags: super::guards::TagTests,
    cx: &'a Context<'a>,
    points: &'a Points,
    regions: &'a Regions,
    drop_facts: &'a DropFacts,
    places: &'b mut Places,
    budget: &'b mut Budget,
    activations: &'a HashMap<ValueId, Vec<u32>>,
    masks: &'a [Masks],
    loan_words: &'b mut [LoanWord],
    expirations: Option<&'b mut Expirations>,
    provenance: &'b mut Provenance,
    coexistence: &'b mut Coexistence,
    candidates: &'b mut Vec<Candidate>,
    forwarded: &'b mut Vec<u32>,
    relayed_by_root: &'a HashMap<Root, std::ops::Range<usize>>,
    relayed_loans: &'a [u32],
    reborrow_fallback: &'b mut Vec<(u32, u32, Location)>,
    storage_ends: &'a [(u32, ValueId)],
    expired_temporary: Option<(ValueId, u32)>,
}

impl Transfer<'_, '_> {
    fn block(
        &mut self,
        block: BlockId,
        row: &mut Vec<Word>,
        diagnose: bool,
        mut trace: Option<&mut Vec<StateWord>>,
    ) -> std::result::Result<(), (NodeId, &'static str)> {
        if let Some(expirations) = &mut self.expirations {
            expirations.start_block();
        }
        let entry = &self.cx.blocks()[block.index()];
        let points = self.points.block(block);
        let mut next_end = self
            .storage_ends
            .partition_point(|&(point, _)| point < points.start);
        for (point, statement) in points.zip(
            self.cx
                .model
                .statements(entry)
                .iter()
                .map(Some)
                .chain([None]),
        ) {
            let source = statement.map_or(entry.source, |s| s.source);
            let location = Location { block, point };
            let first_end = next_end;
            while self
                .storage_ends
                .get(next_end)
                .is_some_and(|&(end, _)| end == point)
            {
                next_end += 1;
            }
            self.point(
                row,
                location,
                statement,
                &self.storage_ends[first_end..next_end],
                diagnose,
                trace.as_deref_mut(),
            )
            .map_err(|message| (source, message))?;
            if diagnose
                && !self.cx.model.temporary_ends.is_empty()
                && let Some(Statement {
                    kind: Instruction::Eval(value),
                    ..
                }) = statement
                && let Rvalue::Call { args, .. } = self.cx.value(*value).kind
            {
                self.check_call_arguments(args, location, source)?;
            }
        }
        Ok(())
    }

    fn point(
        &mut self,
        row: &mut Vec<Word>,
        location: Location,
        statement: Option<&Statement>,
        storage_ends: &[(u32, ValueId)],
        diagnose: bool,
        trace: Option<&mut Vec<StateWord>>,
    ) -> Check<()> {
        self.budget.charge(1)?;
        let point = location.point;
        self.expire(row, point)?;
        // Check the storage boundary before executing the next instruction.
        // Keep replaying to let a consuming call supply its diagnostic span.
        for &(_, value) in storage_ends {
            self.check_temporary_end(row, value)?;
        }
        if let Some(Statement {
            kind: Instruction::Eval(value),
            ..
        }) = statement
            && let Some(activations) = self.activations.get(value)
        {
            for &loan in activations {
                let index = loan / 64;
                let bit = 1 << (loan % 64);
                if let Ok(word) = row.binary_search_by_key(&index, |word| word.index)
                    && row[word].live & bit != 0
                {
                    if diagnose {
                        self.conflict(row, location, Access::Write, Some(loan), false, None)?;
                        let reservation = &self.places.loans[loan as usize];
                        let origin = self
                            .provenance
                            .generation(reservation)
                            .ok_or("missing loan generation")?;
                        self.check_reference_slots(
                            row,
                            origin,
                            reservation.path,
                            Access::Write,
                            Some(loan),
                        )?;
                    }
                    row[word].activated |= bit;
                }
            }
        }
        if let Some(trace) = trace {
            if trace.len() + row.len() > MAX_STATE_WORDS {
                return Err("loan inspection exceeds 2000000 state words");
            }
            trace.extend(
                row.iter()
                    .map(|word| (point, word.index, word.live, word.activated)),
            );
        }
        let Some(statement) = statement else {
            return Ok(());
        };
        if diagnose {
            self.check(row, location, &statement.kind)?;
        }
        self.update(row, point, statement.kind)
    }

    fn expire(&mut self, row: &mut Vec<Word>, point: u32) -> Check<()> {
        let loans = &self.places.loans;
        let word = point / 64;
        if let Some(expirations) = &mut self.expirations {
            expirations.refresh(row, self.masks, point, self.budget, |loan| {
                self.regions
                    .loan_word(self.drop_facts, loan, loans[loan as usize].region, word)
            })?;
            return expirations.expire(row, point, self.budget);
        }
        let bit = 1 << (point % 64);
        let cache_mask = self.loan_words.len() - 1;
        filter_bits(
            row,
            self.budget,
            |word| word.live & !self.masks[word.index as usize].whole_body,
            |loan| {
                // Points sharing a word query the same solved region and
                // drop facts, including during diagnostic replay.
                let cached = &mut self.loan_words[loan as usize & cache_mask];
                if cached.loan != loan || cached.word != word {
                    let region = loans[loan as usize].region;
                    let bits = self.regions.loan_word(self.drop_facts, loan, region, word);
                    *cached = LoanWord { loan, word, bits };
                }
                cached.bits & bit != 0
            },
        )
    }

    fn update(&mut self, row: &mut Vec<Word>, point: u32, instruction: Instruction) -> Check<()> {
        if let Instruction::Store(place, value) = instruction
            && !row.is_empty()
            && let Some(slot) = self.places.existing(place)
            && self.places.exclusive_slot(slot)
            && self.places.has_indirection_from(self.places[slot].root)
        {
            self.forward_slot_loans(slot, value)?;
            clear_loans(row, self.forwarded.iter().copied(), self.budget)?;
            let places = &self.places;
            let slot_derefs = places[slot].deref_count;
            let candidates = places.indirection_loans_under(slot);
            self.budget.charge(1)?;
            let mut any_empty = false;
            for &(_, loan) in candidates {
                self.budget.charge(1)?;
                let path = places.loans[loan as usize].path;
                if places[path].deref_count > slot_derefs
                    && places.through_place(path, slot, self.budget)?
                {
                    any_empty |= clear_loan_bit(row, loan);
                }
            }
            if any_empty {
                row.retain(|word| word.live != 0);
            }
        }
        if let Instruction::Eval(value) = instruction {
            let places = &self.places;
            let root = Root::Value(value);
            let kind = self.cx.value(value).kind;
            // A new opaque result or raw-pointer borrow replaces the
            // reference value produced at this point on a previous iteration.
            // So does a borrow of promoted constant storage: no other place
            // reaches that storage, so a loan through the previous reference
            // ends even though its origin is the promoted temporary.
            let promoted = matches!(kind, Rvalue::Borrow(place, _) if self.cx.promoted(place));
            if !row.is_empty() && places.has_indirection_from(root) {
                if matches!(kind, Rvalue::Call { .. } | Rvalue::Borrow(..))
                    && match kind {
                        Rvalue::Borrow(place, _) => {
                            promoted || places.existing(place).is_some_and(|id| places[id].raw)
                        }
                        _ => true,
                    }
                {
                    if promoted {
                        clear_loans(
                            row,
                            places
                                .indirection_loans_for_root(root)
                                .iter()
                                .map(|&(_, loan)| loan),
                            self.budget,
                        )?;
                    } else {
                        let direct = places.indirection_loans_for_root(root).iter().filter_map(
                            |&(_, loan)| self.provenance.loan(loan).is_empty().then_some(loan),
                        );
                        let relayed = self
                            .relayed_by_root
                            .get(&root)
                            .map_or(&[][..], |range| &self.relayed_loans[range.clone()])
                            .iter()
                            .copied();
                        clear_loans(row, direct.chain(relayed), self.budget)?;
                    }
                } else if matches!(kind, Rvalue::Borrow(..)) {
                    // A reborrow through the reference produced here on a
                    // previous visit is through a temporary that this visit
                    // replaces. The loans that produced it remain.
                    clear_loans(
                        row,
                        places
                            .indirection_loans_for_root(root)
                            .iter()
                            .map(|&(_, loan)| loan),
                        self.budget,
                    )?;
                }
            }
            for loan in places.generated(value)? {
                let index = loan / 64;
                let bit = 1 << (loan % 64);
                if self.masks[index as usize].shared_static & bit != 0 {
                    continue;
                }
                if let Some(expirations) = &mut self.expirations
                    && point % 64 != 63
                    && self.masks[index as usize].whole_body & bit == 0
                {
                    self.budget.charge(1)?;
                    let region = places.loans[loan as usize].region;
                    let bits = self
                        .regions
                        .loan_word(self.drop_facts, loan, region, point / 64);
                    expirations.schedule(loan, point + 1, bits)?;
                }
                match row.binary_search_by_key(&index, |word| word.index) {
                    Ok(word) => row[word].live |= bit,
                    Err(at) => row.insert(
                        at,
                        Word {
                            index,
                            live: bit,
                            activated: 0,
                        },
                    ),
                }
            }
        }
        Ok(())
    }

    fn forward_slot_loans(&mut self, slot: PathId, mut value: ValueId) -> Check<()> {
        self.forwarded.clear();
        loop {
            self.budget.charge(1)?;
            match self.cx.value(value).kind {
                Rvalue::Constrain(input) => value = input,
                Rvalue::Borrow(_, borrow) if borrow.mutable() => break,
                _ => return Ok(()),
            }
        }
        let mut loans = self.places.generated(value)?;
        let Some(mut loan) = loans.next().filter(|_| loans.is_empty()) else {
            return Ok(());
        };
        let candidates = self.provenance.loan(loan);
        if candidates.is_empty() {
            return Ok(());
        }
        for &candidate in candidates {
            let mut derived = false;
            for ancestor in self.provenance.ancestors(candidate) {
                self.budget.charge(1)?;
                if self.places.through_place(
                    self.places.loans[ancestor as usize].path,
                    slot,
                    self.budget,
                )? {
                    derived = true;
                    break;
                }
            }
            if !derived {
                return Ok(());
            }
        }
        // The new slot owns its RHS reborrow and the inlined reborrows used
        // to produce it. A named reference along that path can be reborrowed
        // again, so loans through named storage stay in the state.
        loop {
            self.budget.charge(1)?;
            let path = self.places[self.places.loans[loan as usize].path];
            let Root::Value(mut input) = path.root else {
                break;
            };
            self.forwarded.push(loan);
            if !path.dereference || path.raw {
                break;
            }
            while let Rvalue::Constrain(value) = self.cx.value(input).kind {
                self.budget.charge(1)?;
                input = value;
            }
            let mut loans = self.places.generated(input)?;
            let Some(parent) = loans.next().filter(|_| loans.is_empty()) else {
                break;
            };
            if input >= self.places.loans[loan as usize].value
                || self.places.loans[parent as usize].kind == Kind::Shared
            {
                break;
            }
            loan = parent;
        }
        self.forwarded.sort_unstable();
        Ok(())
    }

    fn check(&mut self, row: &[Word], location: Location, statement: &Instruction) -> Check<()> {
        match *statement {
            Instruction::Eval(value) => {
                let data = self.cx.value(value);
                let access = match data.kind {
                    Rvalue::Read(place, kind) => {
                        if self.cx.body.guard_index.is_some()
                            && let Place::Local(local) = place
                            && matches!(
                                self.cx.model.locals(self.cx.body)[local.index()].role,
                                LocalRole::GuardView(_)
                            )
                        {
                            self.places.place(place);
                        }
                        let access = if kind != ReadKind::Move {
                            Access::ShallowRead
                        } else if matches!(self.cx.types.get(data.ty), Shape::Reference(true, ..))
                            && self.places.existing(place).is_some_and(|path| {
                                matches!(self.places[path].root, Root::Local(_))
                            })
                        {
                            // Moving an exclusive reference out of a local
                            // must respect reborrows through that slot. An
                            // extracted call result can itself be the loan
                            // being transferred from the receiver.
                            Access::Write
                        } else {
                            Access::ShallowWrite
                        };
                        Some((place, access))
                    }
                    Rvalue::Borrow(place, _) if self.cx.promoted(place) => None,
                    Rvalue::Borrow(place, borrow) => {
                        let access =
                            if !borrow.mutable() {
                                Access::Read
                            } else if self.places.generated(value)?.next().is_some_and(|id| {
                                self.places.loans[id as usize].kind == Kind::TwoPhase
                            }) {
                                Access::Reserve
                            } else if matches!(borrow, BorrowKind::MutableCapture) {
                                Access::CaptureWrite
                            } else {
                                Access::Write
                            };
                        Some((place, access))
                    }
                    Rvalue::VariantTest(place, _) => Some((place, Access::Tag(value))),
                    Rvalue::SliceTest(place, ..) | Rvalue::Length(place) => {
                        Some((place, Access::Metadata))
                    }
                    Rvalue::TextTest(place, _) | Rvalue::RangeTest(place, _) => {
                        Some((place, Access::Read))
                    }
                    _ => None,
                };
                if let Some((place, access)) = access {
                    self.access(row, location, place, access)?;
                }
                if matches!(data.kind, Rvalue::Call { .. })
                    && self.places.borrowed(Root::Value(value))
                {
                    let root = Root::Value(value);
                    for loan in self.provenance.in_root(root) {
                        self.budget.charge(1)?;
                        if let Ok(at) = row.binary_search_by_key(&(loan / 64), |word| word.index)
                            && row[at].live & (1 << (loan % 64)) != 0
                            && self.provenance.loan(loan).iter().any(|candidate| {
                                let access = &self.places[candidate.path];
                                access.root == root && !access.dereference
                            })
                        {
                            return Err(EXPIRED);
                        }
                    }
                }
            }
            Instruction::Project(id) => {
                let projection = self.cx.model.projection(self.cx.body, id);
                if matches!(projection.kind, ProjectionKind::Dereference { .. }) {
                    self.access(row, location, projection.base, Access::Metadata)?;
                }
            }
            Instruction::Store(place, _) => {
                self.access(row, location, place, Access::ShallowWrite)?;
            }
            // Guard protection excludes writes to tested places. It does
            // not read them again after forming the pattern borrows.
            Instruction::BindView(_, place) => {
                self.access(row, location, place, Access::ShallowRead)?;
            }
            Instruction::Destroy(index) => {
                let operation = self.cx.model.destruction.operations[index as usize];
                self.access(row, location, operation.place, Access::ShallowWrite)?;
                if let Place::Local(local) = operation.place
                    && matches!(self.cx.types.get(operation.ty), Shape::Aggregate(_, nominal, _, _)
                        if self.cx.aggregates.destructors.contains_key(&nominal))
                {
                    self.destructor_reborrows(row, Root::Local(local))?;
                }
            }
            Instruction::DestroyParts(index) => {
                let op = self.cx.model.destruction.partials[index as usize];
                self.access(row, location, op.access, Access::ShallowWrite)?;
            }
            Instruction::EndBorrowedTemporary(value) => {
                self.access(row, location, Place::Temporary(value), Access::ShallowWrite)?;
            }
            Instruction::Dead(local) => self.storage_end(row, location, local, local)?,
            Instruction::EndStorage { first, last } => {
                self.storage_end(row, location, first, last)?;
            }
            _ => {}
        }
        Ok(())
    }

    fn check_temporary_end(&mut self, row: &[Word], value: ValueId) -> Check<()> {
        if self.expired_temporary.is_some() {
            return Ok(());
        }
        let root = Root::Value(value);
        for loan in self.provenance.in_root(root) {
            self.budget.charge(1)?;
            if let Ok(at) = row.binary_search_by_key(&(loan / 64), |word| word.index)
                && row[at].live & (1 << (loan % 64)) != 0
            {
                let origins = self.provenance.loan(loan);
                self.budget.charge(origins.len())?;
                if origins.iter().any(|candidate| {
                    let origin = &self.places[candidate.path];
                    origin.root == root && !origin.dereference
                }) {
                    self.expired_temporary = Some((value, loan));
                    break;
                }
            }
        }
        Ok(())
    }

    fn expired_closure_call(
        &mut self,
        typed: &TypedCrate,
        proof: &LoanFacts<'_>,
        replay: &[BlockId],
        (value, loan): (ValueId, u32),
    ) -> Option<NodeId> {
        let cx = self.cx;
        let region = self.places.loans[loan as usize].region;
        let mut causes = None;
        let mut walk = RegionWalk::signature_export();
        for &block in replay {
            let start = self.points.block(block).start;
            for (offset, statement) in cx
                .model
                .statements(&cx.blocks()[block.index()])
                .iter()
                .enumerate()
            {
                let Instruction::Eval(call) = statement.kind else {
                    continue;
                };
                let Rvalue::Call { callee, .. } = cx.value(call).kind else {
                    continue;
                };
                let Shape::Closure(_, signature, ..) =
                    cx.types.get(cx.types.callable_leaf(cx.value(callee).ty))
                else {
                    continue;
                };
                let point = start.checked_add(u32::try_from(offset).ok()?)?;
                if !self.regions.loan_at(self.drop_facts, loan, region, point) {
                    continue;
                }
                let causes = causes.get_or_insert_with(|| shorter_regions(proof, region));
                if walk.any_free_region(typed, signature, |slot| {
                    proof.resolve(slot).is_some_and(|id| causes.contains(&id))
                }) && self
                    .provenance
                    .expired(
                        cx,
                        self.points,
                        value,
                        Location { block, point },
                        self.budget,
                    )
                    .ok()?
                {
                    return Some(statement.source);
                }
            }
        }
        None
    }

    fn check_call_arguments(
        &mut self,
        args: crate::names::types::ir::CallOperands,
        location: Location,
        source: NodeId,
    ) -> std::result::Result<(), (NodeId, &'static str)> {
        let arguments = self.cx.arguments(args);
        for (index, &argument) in arguments.iter().enumerate() {
            if matches!(
                self.cx.types.get(self.cx.value(argument).ty),
                Shape::Reference(..)
            ) && let Err(message) = self.reference_use(argument, location)
            {
                let source = if message == EXPIRED {
                    arguments
                        .get(index + 1)
                        .and_then(|&next| self.provenance.value_source(self.cx, self.points, next))
                        .unwrap_or(source)
                } else {
                    source
                };
                return Err((source, message));
            }
        }
        Ok(())
    }

    fn reference_use(&mut self, mut reference: ValueId, location: Location) -> Check<()> {
        loop {
            self.budget.charge(1)?;
            match self.cx.value(reference).kind {
                Rvalue::Constrain(input) => reference = input,
                Rvalue::Borrow(place, _) => {
                    let path = self.places.place(place);
                    if self.places[path].dereference || self.places.has_guard_origins(self.cx, path)
                    {
                        break;
                    }
                    return match self.places[path].root {
                        Root::Value(temporary) => self.temporary_use(temporary, location),
                        _ => Ok(()),
                    };
                }
                Rvalue::Read(Place::Local(local), _) => {
                    let binding = &self.cx.model.locals(self.cx.body)[local.index()];
                    if matches!(binding.role, LocalRole::Parameter(_)) && !binding.mutable {
                        return Ok(());
                    }
                    break;
                }
                Rvalue::Read(Place::Static(_), _) => return Ok(()),
                Rvalue::Constant(_)
                | Rvalue::InlineConstant(_)
                | Rvalue::ImportedInline(_)
                | Rvalue::AssociatedConstant(..)
                | Rvalue::ImportedAssociatedConstant(_)
                | Rvalue::TextLiteral(_) => {
                    return Ok(());
                }
                _ => break,
            }
        }
        let fallback = self.places.place(Place::Temporary(reference));
        self.provenance.resolve_from(
            self.cx,
            self.points,
            self.places,
            fallback,
            Some(reference),
            location,
            self.budget,
            self.candidates,
        )?;
        self.check_expired_origins(location, Some(fallback))
    }

    fn check_expired_origins(&mut self, location: Location, fallback: Option<PathId>) -> Check<()> {
        for index in 0..self.candidates.len() {
            let candidate = self.candidates[index].path;
            if Some(candidate) == fallback {
                continue;
            }
            let path = &self.places[candidate];
            if let Root::Value(value) = path.root
                && !path.dereference
            {
                self.temporary_use(value, location)?;
            }
        }
        Ok(())
    }

    fn temporary_use(&mut self, value: ValueId, location: Location) -> Check<()> {
        if self
            .provenance
            .expired(self.cx, self.points, value, location, self.budget)?
        {
            Err(EXPIRED)
        } else {
            Ok(())
        }
    }

    fn storage_end(
        &mut self,
        row: &[Word],
        location: Location,
        first: LocalId,
        last: LocalId,
    ) -> Check<()> {
        if row.is_empty() {
            return Ok(());
        }
        let locals = self.cx.model.locals(self.cx.body);
        let mut local = Some(last);
        while let Some(id) = local.filter(|id| id.index() >= first.index()) {
            self.budget.charge(1)?;
            if self.provenance.in_root(Root::Local(id)).next().is_some() {
                self.access(row, location, Place::Local(id), Access::EndStorage)?;
            }
            local = locals[id.index()].storage_parent;
        }
        Ok(())
    }

    fn destructor_reborrows(&mut self, row: &[Word], root: Root) -> Check<()> {
        if !self.places.has_indirection_from(root) {
            return Ok(());
        }
        for word in row {
            let mut active = word.live;
            while active != 0 {
                self.budget.charge(1)?;
                let loan = word.index * 64 + active.trailing_zeros();
                active &= active - 1;
                if self
                    .places
                    .through_root(self.places.loans[loan as usize].path, root)
                {
                    return Err(CONFLICT);
                }
            }
        }
        Ok(())
    }

    fn access(
        &mut self,
        row: &[Word],
        location: Location,
        place: Place,
        access: Access,
    ) -> Check<()> {
        let path = self.places.existing(place);
        if path.is_some_and(|id| self.places[id].shared)
            && matches!(
                access,
                Access::ShallowWrite
                    | Access::EndStorage
                    | Access::Write
                    | Access::CaptureWrite
                    | Access::Reserve
            )
        {
            return Err("cannot assign through a shared reference");
        }
        // A direct raw-pointer access carries its own aliasing obligation.
        // Accesses through the resulting safe reference still check its loans.
        let raw = path.is_some_and(|id| self.places[id].raw);
        let check_conflicts = if raw {
            false
        } else {
            self.budget.charge(row.len())?;
            row.iter()
                .any(|&word| access.conflicting(word, self.masks[word.index as usize]) != 0)
        };
        let check_expiration = !self.cx.model.temporary_ends.is_empty()
            && path.is_some_and(|path| {
                self.places[path].dereference || self.places.has_guard_origins(self.cx, path)
            });
        if !check_conflicts && !check_expiration {
            return Ok(());
        }
        let path = self.places.place(place);
        self.provenance.resolve(
            self.cx,
            self.points,
            self.places,
            path,
            location,
            self.budget,
            self.candidates,
        )?;
        if check_expiration {
            self.check_expired_origins(location, None)?;
        }
        if matches!(access, Access::CaptureWrite)
            && self
                .candidates
                .iter()
                .all(|candidate| candidate.path != path)
        {
            self.candidates.push(Candidate::direct(path));
        }
        if check_conflicts {
            self.conflict(row, location, access, None, false, Some(path))?;
            self.check_reference_slots(row, location, path, access, None)?;
        }
        Ok(())
    }

    /// `read` is the path of the place read at `location`, when the access
    /// reads one there. A candidate on that path reads its root local's
    /// value at this location.
    fn conflict(
        &mut self,
        row: &[Word],
        location: Location,
        access: Access,
        activating: Option<u32>,
        slot: bool,
        read: Option<PathId>,
    ) -> Check<()> {
        let Some((first, last)) = row.first().zip(row.last()) else {
            return Ok(());
        };
        let candidates = match activating {
            Some(loan) if !slot => self.provenance.loan(loan),
            _ => self.candidates.as_slice(),
        };
        for &candidate in candidates {
            self.budget.charge(1)?;
            let root = self.places[candidate.path].root;
            let mut loans =
                self.provenance
                    .root_loans(root, first.index * 64, last.index * 64 + 63);
            let mut words = row;
            // Intersect the root's sorted loans with the sparse live row.
            // Skip the gap when either side has advanced to a later word.
            while let (Some(&(_, loan)), Some(&word)) = (loans.first(), words.first()) {
                self.budget.charge(1)?;
                let index = loan / 64;
                if index < word.index {
                    loans = &loans[loans.partition_point(|&(_, loan)| loan / 64 < word.index)..];
                    continue;
                }
                if word.index < index {
                    words = &words[words.partition_point(|word| word.index < index)..];
                    continue;
                }
                loans = &loans[1..];
                if activating == Some(loan)
                    || access.conflicting(word, self.masks[index as usize]) & (1 << (loan % 64))
                        == 0
                    || self.provenance.permits(candidate, loan, self.budget)?
                {
                    continue;
                }
                let origins = self.provenance.loan(loan);
                // A previous result cannot alias the new mutable field.
                // A live loan tagged Current could itself be loop-carried
                // unless update retired it when this call ran again.
                let renewed = if candidate.visit == Visit::Previous {
                    self.budget.charge(origins.len())?;
                    origins
                        .iter()
                        .all(|origin| self.places.through_root(origin.path, root))
                } else {
                    false
                };
                let paths = origins
                    .iter()
                    .filter(|other| {
                        !(candidate.visit == Visit::Current && other.visit == Visit::Previous
                            || renewed && other.visit == Visit::Current)
                    })
                    .map(|other| (other.path, slot || access.shallow(), Some(*other)));
                // Reaching through a reference slot preserves the slot.
                // Replacing that slot still conflicts with a capture below it.
                // Ending pointer storage is not a write through it.
                // A loan of the slot itself still overlaps, while a
                // reborrow of its referent can survive a storage end.
                // Actual moves, writes and destruction keep the anchor.
                let anchor = self
                    .places
                    .capture_path(loan)
                    .map(|path| (path, slot || matches!(access, Access::EndStorage), None));
                'origins: for (other, shallow, origin) in paths.chain(anchor) {
                    self.budget.charge(1)?;
                    if self.places.overlaps(
                        candidate.path,
                        other,
                        shallow,
                        matches!(access, Access::Metadata),
                        self.budget,
                    )? {
                        let other_loan = &self.places.loans[loan as usize];
                        if let Access::Tag(test) = access
                            && self.tags.known(test, other_loan.value)
                        {
                            continue;
                        }
                        let other_at = self
                            .provenance
                            .generation(other_loan)
                            .ok_or("missing loan generation")?;
                        // The access reads a local or re-evaluated temporary,
                        // or a place through it, after a definition that every
                        // path from the loan's generation passes. An origin
                        // through a reference the slot held before is that
                        // older value's referent, and rustc kills such loans
                        // when the slot is overwritten, so reading the slot
                        // itself does not conflict with them either.
                        let local_origin = match root {
                            Root::Local(local)
                                if origin.is_some() && self.places.through_root(other, root) =>
                            {
                                Some(local)
                            }
                            _ => None,
                        };
                        let redefinition = local_origin.map(Redefinition::Local).or_else(|| {
                            let Root::Value(value) = root else {
                                return None;
                            };
                            if origin.is_none()
                                || !self.places.through_root(other, root)
                                || !self.replaces_temporary(value)
                            {
                                return None;
                            }
                            self.provenance
                                .value_location(value)
                                .map(Redefinition::Value)
                        });
                        if let Some(redef) = redefinition
                            && let Some(at) = (if read == Some(candidate.path) {
                                Some(location)
                            } else {
                                reborrow_read(
                                    row,
                                    (self.points, self.regions, self.drop_facts),
                                    (self.places, self.provenance),
                                    (self.coexistence, self.reborrow_fallback),
                                    (candidate, activating),
                                    (location, other_at),
                                    self.budget,
                                )?
                            })
                            && self.coexistence.redefined_since(
                                self.points,
                                self.provenance,
                                (redef, at),
                                other_at,
                                self.budget,
                            )?
                        {
                            continue;
                        }
                        // The loan reached this origin through another value
                        // of a local than the access reads. It is this
                        // origin only if it survived the access's definition.
                        if let Some(origin) = origin
                            && let Some(definition) = self.provenance.other_definition(
                                self.points,
                                (candidate, location),
                                (origin, other_at),
                                self.budget,
                            )?
                            && !self.coexistence.survives_to(
                                self.points,
                                self.regions,
                                self.drop_facts,
                                (other_at, definition),
                                (loan, other_loan.region),
                                self.budget,
                            )?
                        {
                            continue;
                        }
                        let renewal = local_origin.map(Renewal::Local).or_else(|| {
                            origin.and_then(|source| {
                                self.provenance
                                    .opaque_call(self.cx, self.places, candidate.path, source.path)
                                    .map(Renewal::Call)
                            })
                        });
                        if self.coexistence.excluded_on_path(
                            self.points,
                            self.regions,
                            self.drop_facts,
                            self.provenance,
                            (candidate, location),
                            (other_at, renewal),
                            (loan, other_loan.region),
                            self.budget,
                        )? {
                            // A fresh result excludes only this origin. Other
                            // origins of the same loan may still overlap.
                            if renewal.is_some() {
                                continue;
                            }
                            break;
                        }
                        // Two reborrows after a join can both be live and
                        // still select mutually exclusive parent loans. In
                        // (a, b) | (b, a), for example, each field can reach
                        // either binding but never both on one path.
                        let live = |id: u32| {
                            row.binary_search_by_key(&(id / 64), |word| word.index)
                                .is_ok_and(|index| row[index].live & (1 << (id % 64)) != 0)
                        };
                        let parents = activating
                            .into_iter()
                            .chain(self.provenance.ancestors(candidate));
                        for parent in parents {
                            self.budget.charge(1)?;
                            if !live(parent) {
                                continue;
                            }
                            let ancestors = origin
                                .into_iter()
                                .flat_map(|other| self.provenance.ancestors(other));
                            for source in std::iter::once(loan).chain(ancestors) {
                                self.budget.charge(1)?;
                                if !live(source)
                                    || !self.coexistence.exclusive(
                                        self.points,
                                        self.regions,
                                        self.drop_facts,
                                        (parent, source),
                                        (self.places, self.provenance),
                                        self.budget,
                                    )?
                                {
                                    continue;
                                }
                                if source == loan {
                                    break 'origins;
                                }
                                // Only this particular origin is excluded.
                                continue 'origins;
                            }
                        }
                        return Err(CONFLICT);
                    }
                }
            }
        }
        Ok(())
    }

    fn replaces_temporary(&self, value: ValueId) -> bool {
        match self.cx.value(value).kind {
            Rvalue::Call { .. } => true,
            Rvalue::Borrow(place, _) => {
                self.cx.promoted(place)
                    || self
                        .places
                        .existing(place)
                        .is_some_and(|id| self.places[id].raw)
            }
            _ => false,
        }
    }

    fn check_reference_slots(
        &mut self,
        row: &[Word],
        location: Location,
        mut path: PathId,
        access: Access,
        activating: Option<u32>,
    ) -> Check<()> {
        if !matches!(
            access,
            Access::Write | Access::ShallowWrite | Access::Reserve
        ) || self.places[path].raw
            || row.is_empty()
        {
            return Ok(());
        }
        // A write through a mutable reference also needs exclusive access
        // to the slot supplying it. Resolve each slot in its own right so
        // a borrow of a field through an alias protects that field as well.
        while self.places[path].dereference {
            let (base, step) = self.places[path]
                .projection
                .ok_or("missing loan projection")?;
            self.budget.charge(1)?;
            if step == Step::Deref(true)
                && (self.places[base].dereference
                    || self
                        .provenance
                        .in_root(self.places[base].root)
                        .next()
                        .is_some())
            {
                self.provenance.resolve(
                    self.cx,
                    self.points,
                    self.places,
                    base,
                    location,
                    self.budget,
                    self.candidates,
                )?;
                self.conflict(row, location, access, activating, true, Some(base))?;
            }
            path = base;
        }
        Ok(())
    }
}

// A reborrow or activation can use a reference through a temporary.
// Find the original borrow through the local on this straight line first;
// if none matches on a straight line, fall back to any live ancestor whose
// loan does not survive to `generation`.
fn reborrow_read(
    row: &[Word],
    (points, regions, drop_facts): (&Points, &Regions, &DropFacts),
    (places, provenance): (&Places, &Provenance),
    (coexistence, fallback): (&mut Coexistence, &mut Vec<(u32, u32, Location)>),
    (candidate, activating): (Candidate, Option<u32>),
    (access, generation): (Location, Location),
    budget: &mut Budget,
) -> Check<Option<Location>> {
    use std::cmp::Ordering;
    let root = places[candidate.path].root;
    fallback.clear();
    let order = |left, right| points.straight_line_order(left, right);
    for parent in activating
        .into_iter()
        .chain(provenance.ancestors(candidate))
    {
        budget.charge(1)?;
        let loan = places.loans[parent as usize];
        if places[loan.path].root != root {
            continue;
        }
        let read = provenance
            .generation(&loan)
            .ok_or("missing loan generation")?;
        if order(read, access).is_some_and(Ordering::is_le)
            && !(order(read, generation).is_some_and(Ordering::is_le)
                && order(generation, access) == Some(Ordering::Less))
        {
            return Ok(Some(read));
        }
        if row
            .binary_search_by_key(&(parent / 64), |word| word.index)
            .is_ok_and(|index| row[index].live & (1 << (parent % 64)) != 0)
        {
            fallback.push((parent, loan.region, read));
        }
    }
    for &(parent, region, read) in fallback.iter() {
        if !coexistence.survives_to(
            points,
            regions,
            drop_facts,
            (read, generation),
            (parent, region),
            budget,
        )? {
            return Ok(Some(read));
        }
    }
    Ok(None)
}

fn clear_loan_bit(row: &mut [Word], loan: u32) -> bool {
    let index = loan / 64;
    let bit = 1 << (loan % 64);
    let Ok(word) = row.binary_search_by_key(&index, |word| word.index) else {
        return false;
    };
    let entry = &mut row[word];
    entry.live &= !bit;
    entry.activated &= entry.live;
    entry.live == 0
}

fn clear_loans(
    row: &mut Vec<Word>,
    loans: impl Iterator<Item = u32>,
    budget: &mut Budget,
) -> Check<()> {
    if row.is_empty() {
        return Ok(());
    }
    let mut any_empty = false;
    for loan in loans {
        budget.charge(1)?;
        any_empty |= clear_loan_bit(row, loan);
    }
    if any_empty {
        row.retain(|word| word.live != 0);
    }
    Ok(())
}

fn ids(word: u32, mut bits: u64) -> impl Iterator<Item = u32> {
    std::iter::from_fn(move || {
        if bits == 0 {
            return None;
        }
        let bit = bits.trailing_zeros();
        bits &= bits - 1;
        Some(word * 64 + bit)
    })
}

fn filter_bits(
    row: &mut Vec<Word>,
    budget: &mut Budget,
    test: impl Fn(Word) -> u64,
    mut keep: impl FnMut(u32) -> bool,
) -> Check<()> {
    budget.charge(row.len())?;
    let mut result = Ok(());
    row.retain_mut(|word| {
        let bits = test(*word);
        if result.is_ok() {
            result = budget.charge(bits.count_ones() as usize);
            for id in ids(word.index, bits) {
                if !keep(id) {
                    word.live &= !(1 << (id % 64));
                }
            }
            word.activated &= word.live;
        }
        word.live != 0
    });
    result
}
