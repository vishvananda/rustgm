//! Preserve possible owned types after a suspension operand has been consumed.
use super::{
    Facts, Status, Transition, suspend_cancellation::Cancellation, suspend_places::Candidates,
};
use crate::{
    body::{
        coroutines::{CancellationAwait, PartialAwait},
        drops::Requirements,
        ir::{Action, LocalKind, Owner, Rvalue},
        storage::Location,
    },
    types::TypeId,
};

pub(crate) struct OriginalSuspensions {
    pub owners: Option<Box<[TypeId]>>,
    pub partial: Box<[PartialAwait]>,
    pub cancellation: Box<[CancellationAwait]>,
}

impl Facts<'_> {
    pub(crate) fn suspension_storage(
        &self,
        requirements: &Requirements,
    ) -> Result<Option<OriginalSuspensions>, &'static str> {
        let body = self.body();
        if !matches!(
            body.owner,
            Owner::GeneratorBody { .. } | Owner::AsyncBody { .. }
        ) {
            return Ok(None);
        }
        let paths = &self.ownership.paths;
        let mut candidates = body
            .locals
            .iter()
            .zip(&requirements.locals)
            .enumerate()
            .filter_map(|(id, (local, &needed))| {
                (needed && !matches!(local.kind, LocalKind::Guard(_))).then_some(id)
            })
            .collect::<Vec<_>>();
        if !requirements.is_empty()
            && let Some(owned) = &body.owned
        {
            for temporary in &owned.created {
                if requirements.values[temporary.value.0 as usize] {
                    let path = paths
                        .temporary_path(temporary.value)
                        .ok_or("resumable owned temporary has no initialization path")?;
                    candidates.push(path.0 as usize);
                }
            }
        }
        let moved = Candidates::new(self);
        let has_owners = !candidates.is_empty();
        if !has_owners && moved.is_empty() {
            return Ok(None);
        }
        let mut live = Vec::new();
        let mut partial = Vec::new();
        let mut cancellation = Cancellation::new(self, requirements);
        self.visit_transfers(|transfer, state| {
            let Transition::Statement(Location::At { before, .. }) = transfer else {
                return Ok(());
            };
            let Action::Evaluate(value) = body.statements[before as usize].action else {
                return Ok(());
            };
            let operation = body.values[value.0 as usize].kind;
            if !matches!(operation, Rvalue::Yield { .. } | Rvalue::Await { .. }) {
                return Ok(());
            }
            if matches!(operation, Rvalue::Await { .. }) {
                if let Some(row) = moved.at_await(paths, state, before)? {
                    partial.push(row);
                }
                cancellation.at_await(paths, state, before)?;
            }
            // This event follows argument consumption and precedes initialization
            // of the resume result. Remove recorded roots from subsequent visits.
            let mut cursor = 0;
            while cursor < candidates.len() {
                let path = &paths.entries[candidates[cursor]];
                if state.status(path)? == Status::Never {
                    cursor += 1;
                } else {
                    live.push(path.ty);
                    candidates.swap_remove(cursor);
                }
            }
            Ok(())
        })?;
        live.sort_unstable_by_key(|ty| ty.0);
        live.dedup();
        partial.sort_unstable_by_key(|row| row.statement);
        Ok(Some(OriginalSuspensions {
            owners: has_owners.then(|| live.into_boxed_slice()),
            partial: partial.into_boxed_slice(),
            cancellation: cancellation.complete(),
        }))
    }
}
