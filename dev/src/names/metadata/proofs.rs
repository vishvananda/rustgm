//! Pool only identical serialized constraints. A loan's local statement
//! numbers and its associated verifier inputs remain in the owning body.
use super::{HashMap, Writer};
use crate::names::metadata::WireResult;

#[derive(Default)]
pub(in crate::names) struct Proofs {
    ids: HashMap<Vec<u8>, u32>,
    bytes: Writer,
    lengths: Writer,
    attempted: u64,
}

impl Proofs {
    pub(in crate::names) fn intern(
        &mut self,
        row: &mut Writer,
        encode: impl FnOnce(&mut Writer) -> WireResult<()>,
    ) -> WireResult<()> {
        let start = row.0.len();
        encode(row)?;
        let payload = &row.0[start..];
        self.attempted += payload.len() as u64;
        let id = if let Some(&id) = self.ids.get(payload) {
            id
        } else {
            let id = super::wire_index(self.ids.len())?;
            self.bytes.0.extend_from_slice(payload);
            self.lengths.compact_count(payload.len())?;
            self.ids.insert(payload.to_vec(), id);
            id
        };
        row.0.truncate(start);
        row.word(id);
        Ok(())
    }

    pub(in crate::names) fn attempted(&self) -> u64 {
        self.attempted
    }

    pub(super) fn publish(self, directory: &mut Writer, payloads: &mut Vec<u8>) -> WireResult<()> {
        directory.count(self.ids.len())?;
        directory.0.extend_from_slice(&self.lengths.0);
        payloads.extend_from_slice(&self.bytes.0);
        Ok(())
    }
}
