//! Name indices are local to one artifact and assigned in first-use order.
//! A consumer interns each spelling once. It expands a relative native symbol
//! only when the type checker actually demands the corresponding declaration.
use super::{Artifact, Graph, NameId, Reader, WireResult, Writer};

#[derive(Default)]
pub(super) struct Spellings {
    by_name: Vec<u32>,
    names: Vec<NameId>,
}

impl Spellings {
    pub(super) fn write(
        pool: &mut Option<Self>,
        graph: &Graph,
        name: NameId,
        out: &mut Writer,
    ) -> WireResult<()> {
        let Some(pool) = pool else {
            return out.string(graph.names.get(name));
        };
        if pool.by_name.len() <= name.index() {
            pool.by_name.resize(name.index() + 1, 0);
        }
        let id = &mut pool.by_name[name.index()];
        if *id == 0 {
            pool.names.push(name);
            *id = super::wire_index(pool.names.len())?;
        }
        out.compact_word(*id);
        Ok(())
    }

    pub(super) fn finish(&self, graph: &Graph, out: &mut Writer) -> WireResult<()> {
        out.count(self.names.len())?;
        for &name in &self.names {
            out.string(graph.names.get(name))?;
        }
        Ok(())
    }
}

impl Artifact {
    fn spelling(&self, id: u32) -> WireResult<&str> {
        if id == 0 {
            return Ok("$closure");
        }
        let range = self
            .spellings
            .as_ref()
            .and_then(|s| s.get(id as usize - 1))
            .ok_or("metadata name index out of bounds")?;
        std::str::from_utf8(self.row(range).remaining()).map_err(|_| "invalid metadata string")
    }

    pub(in crate::names) fn name<'a>(&'a self, row: &mut Reader<'a>) -> WireResult<&'a str> {
        if self.spellings.is_some() {
            self.spelling(row.compact_word()?)
        } else {
            row.string()
        }
    }

    pub(super) fn intern_name(
        &self,
        graph: &mut Graph,
        row: &mut Reader<'_>,
        ids: &mut [Option<NameId>],
    ) -> WireResult<NameId> {
        if self.spellings.is_none() {
            return Ok(graph.names.intern(row.string()?));
        }
        let id = row.compact_word()?;
        let slot = ids
            .get_mut(id as usize)
            .ok_or("metadata name index out of bounds")?;
        if let Some(name) = *slot {
            return Ok(name);
        }
        let name = graph.names.intern(self.spelling(id)?);
        *slot = Some(name);
        Ok(name)
    }

    pub(in crate::names) fn symbol<'a>(&self, row: &mut Reader<'a>) -> WireResult<(bool, &'a str)> {
        if self.spellings.is_none() {
            return Ok((false, row.string()?));
        }
        let length = row.compact_word()?;
        let relative = length & 1 != 0;
        let symbol = std::str::from_utf8(row.take((length >> 1) as usize)?)
            .map_err(|_| "invalid metadata string")?;
        if relative && symbol.is_empty() {
            return Err("empty relative metadata symbol");
        }
        Ok((relative, symbol))
    }
}
