use crate::names::types::FactResult;
use crate::source::Missing;
use std::num::NonZeroU32;
use std::ops::Index;

use super::{FileId, Level, LintKind, Offset};

// Keep the two-bit diagnostic levels and a separate mask of expected
// lints. One bit per lint is also the format of a scope's binding mask.
const LEVELS_PER_WORD: usize = u32::BITS as usize / 2;
const WORDS: usize = LintKind::ALL.len().div_ceil(LEVELS_PER_WORD);
const _: () = assert!(LintKind::ALL.len() <= u64::BITS as usize);

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Levels {
    policies: [u32; WORDS],
    expected: u64,
    bindings: Option<NonZeroU32>,
}

impl Levels {
    pub(super) const ALLOW: Self = Self {
        policies: [0; WORDS],
        expected: 0,
        bindings: None,
    };
    pub(super) const DEFAULT: Self = {
        use LintKind::{
            DangerousImplicitAutorefs, DeprecatedInFuture, FfiUnwindCalls, ImplicitProvenanceCasts,
            IneffectiveUnstableTraitImpl, InvalidAtomicOrdering, InvalidNullArguments,
            MissingDebugImplementations, MissingDocs, MultipleSupertraitUpcastable,
            OverflowingLiterals, Rust2021IncompatibleOrPatterns, SemicolonInExpressionsFromMacros,
            StaticMutRefs, UnreachablePub,
        };
        let mut levels = Self::ALLOW;
        let mut index = 0;
        while index < LintKind::ALL.len() {
            levels.set(LintKind::ALL[index], Level::Warn);
            index += 1;
        }
        // Check dead and unreachable code on explicit request.
        levels.set(LintKind::DeadCode, Level::Allow);
        levels.set(LintKind::NonCamelCaseTypes, Level::Allow);
        levels.set(LintKind::PrivateBounds, Level::Allow);
        levels.set(LintKind::LongRunningConstEval, Level::Deny);
        levels.set(LintKind::UnreachableCode, Level::Allow);
        levels.set(UnreachablePub, Level::Allow);
        levels.set(MissingDocs, Level::Allow);
        levels.set(MissingDebugImplementations, Level::Allow);
        levels.set(MultipleSupertraitUpcastable, Level::Allow);
        levels.set(DeprecatedInFuture, Level::Allow);
        levels.set(FfiUnwindCalls, Level::Allow);
        levels.set(ImplicitProvenanceCasts, Level::Allow);
        levels.set(Rust2021IncompatibleOrPatterns, Level::Allow);
        levels.set(StaticMutRefs, Level::Deny);
        levels.set(InvalidAtomicOrdering, Level::Deny);
        levels.set(InvalidNullArguments, Level::Deny);
        levels.set(OverflowingLiterals, Level::Deny);
        levels.set(IneffectiveUnstableTraitImpl, Level::Deny);
        levels.set(DangerousImplicitAutorefs, Level::Deny);
        levels.set(SemicolonInExpressionsFromMacros, Level::Deny);
        levels
    };

    pub(super) const fn set(&mut self, lint: LintKind, level: Level) {
        let index = lint as usize;
        let shift = 2 * (index % LEVELS_PER_WORD);
        let word = &mut self.policies[index / LEVELS_PER_WORD];
        *word = (*word & !(3 << shift)) | (((level as u32) & 3) << shift);
        self.expected = (self.expected & !(1 << index)) | (((level as u64) >> 2) << index);
    }
}

impl Index<usize> for Levels {
    type Output = Level;

    fn index(&self, lint: usize) -> &Level {
        const LEVELS: [Level; 5] = [
            Level::Allow,
            Level::Warn,
            Level::Deny,
            Level::Forbid,
            Level::Expect,
        ];
        let word = self.policies[lint / LEVELS_PER_WORD];
        let level = (word >> (2 * (lint % LEVELS_PER_WORD))) & 3;
        let expected = u32::from(self.expected & (1 << lint) != 0);
        &LEVELS[(level | (expected << 2)) as usize]
    }
}

pub(super) type Bindings = [Option<NonZeroU32>; LintKind::ALL.len()];

#[derive(Default)]
pub(super) struct Expectations {
    records: Vec<((FileId, Offset), Status)>,
    scopes: Vec<Scope>,
    bindings: Vec<NonZeroU32>,
    reasons: Vec<(std::ops::Range<usize>, Box<str>)>,
}

struct Scope {
    start: u32,
    mask: u64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Status {
    Pending,
    Fulfilled,
    SelfExpectation,
}

impl Expectations {
    pub(super) fn len(&self) -> usize {
        self.records.len()
    }

    pub(super) fn reason(&mut self, start: usize, text: Box<str>) {
        if start < self.records.len() {
            self.reasons.push((start..self.records.len(), text));
        }
    }

    pub(super) fn record(
        &mut self,
        inherited: Levels,
        scope: &mut Option<Bindings>,
        location: (FileId, Offset),
        named_lints: u64,
    ) -> FactResult<()> {
        let self_expectation = named_lints == 1 << LintKind::UnfulfilledLintExpectations as u8;
        let status = if self_expectation {
            Status::SelfExpectation
        } else {
            Status::Pending
        };
        self.records.push((location, status));
        if self_expectation {
            return Ok(());
        }
        let bindings = scope.get_or_insert_with(|| {
            let mut bindings = [None; LintKind::ALL.len()];
            if let Some(id) = inherited.bindings {
                let scope = &self.scopes[(id.get() - 1) as usize];
                let mut offset = scope.start as usize;
                let mut mask = scope.mask;
                while mask != 0 {
                    let index = mask.trailing_zeros() as usize;
                    bindings[index] = Some(self.bindings[offset]);
                    offset += 1;
                    mask &= mask - 1;
                }
            }
            bindings
        });
        let id = NonZeroU32::new(crate::source::output_index(self.records.len())?);
        let mut mask = named_lints;
        while mask != 0 {
            let index = mask.trailing_zeros() as usize;
            bindings[index] = id;
            mask &= mask - 1;
        }
        Ok(())
    }

    pub(super) fn publish(&mut self, levels: &mut Levels, bindings: Bindings) -> FactResult<()> {
        let start = crate::source::output_index(self.bindings.len())?;
        let mut mask = 0;
        for (index, binding) in bindings.into_iter().enumerate() {
            if levels[index] == Level::Expect
                && let Some(binding) = binding
            {
                mask |= 1 << index;
                self.bindings.push(binding);
            }
        }
        if mask == 0 {
            levels.bindings = None;
            return Ok(());
        }
        self.scopes.push(Scope { start, mask });
        levels.bindings = NonZeroU32::new(crate::source::output_index(self.scopes.len())?);
        Ok(())
    }

    pub(super) fn fulfill(&mut self, levels: Levels, lint: LintKind) -> FactResult<()> {
        let scope =
            &self.scopes[(levels.bindings.ok_or(Missing("lint bindings"))?.get() - 1) as usize];
        let bit = 1 << lint as usize;
        debug_assert!(scope.mask & bit != 0);
        let index = scope.start + (scope.mask & (bit - 1)).count_ones();
        let record = (self.bindings[index as usize].get() - 1) as usize;
        self.records[record].1 = Status::Fulfilled;
        Ok(())
    }

    pub(super) fn unfulfilled(&self) -> impl Iterator<Item = (FileId, Offset, bool, Option<&str>)> {
        let mut reasons = self.reasons.iter().peekable();
        self.records
            .iter()
            .enumerate()
            .filter_map(move |(index, &((file, at), status))| {
                while reasons.peek().is_some_and(|(range, _)| range.end <= index) {
                    reasons.next();
                }
                let reason = reasons
                    .peek()
                    .filter(|(range, _)| range.contains(&index))
                    .map(|(_, reason)| reason.as_ref());
                (status != Status::Fulfilled).then_some((
                    file,
                    at,
                    status == Status::SelfExpectation,
                    reason,
                ))
            })
    }
}
