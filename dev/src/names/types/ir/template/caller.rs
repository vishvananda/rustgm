use super::{
    Body, BodyKind, Decode, Encode, Instruction, Model, Rvalue, TemplateStart, WireResult, Writer,
};
use crate::fasthash::HashMap;
use crate::names::FileId;
use crate::names::metadata::wire_index;
use crate::names::source_bindings::Role;
use crate::names::types::caller::{PortableSite, Position};

#[derive(Default)]
pub(super) struct CallSites {
    files: Vec<FileId>,
    sites: Vec<(u32, PortableSite)>,
    definition: Option<PortableSite>,
}

impl Model {
    pub(super) fn portable_call_sites(
        &self,
        body: &Body,
        start: TemplateStart,
        wire: &Encode<'_>,
    ) -> WireResult<CallSites> {
        let mut calls = CallSites::default();
        if wire.graph.role(Role::PanicLocation).is_none() {
            return Ok(calls);
        }
        let mut files = HashMap::default();
        let mut site = |source| -> WireResult<PortableSite> {
            let (file, position) = wire
                .graph
                .caller_position(source)
                .map_err(|missing| missing.0)?;
            let index = wire_index(calls.files.len())?;
            let file = *files.entry(file).or_insert_with(|| {
                calls.files.push(file);
                index
            });
            Ok(PortableSite { file, position })
        };
        if wire.resumable {
            calls.definition = Some(site(body.source)?);
        } else if matches!(body.kind, BodyKind::Function(_))
            && wire.typed.tracks_caller(body.def)
            && let Some(source) = wire.graph.def(body.def).site
        {
            calls.definition = Some(site(source)?);
        }
        for statement in &self.statements[start.statements as usize..] {
            let Instruction::Eval(value) = statement.kind else {
                continue;
            };
            if !matches!(self.value(body, value).kind, Rvalue::Call { .. }) {
                continue;
            }
            calls
                .sites
                .push((value.ordinal(), site(body.source.child(statement.source))?));
        }
        calls.sites.sort_unstable_by_key(|&(value, _)| value);
        Ok(calls)
    }
}

impl CallSites {
    pub(super) fn is_empty(&self) -> bool {
        self.sites.is_empty() && self.definition.is_none()
    }

    pub(super) fn write(self, wire: &mut Encode<'_>) -> WireResult<()> {
        if self.is_empty() {
            return Ok(());
        }
        wire.row.compact_count(self.files.len())?;
        for file in self.files {
            wire.row.bytes(
                wire.graph
                    .caller_filename(file)
                    .map_err(|missing| missing.0)?
                    .as_bytes(),
            )?;
        }
        wire.row.byte(self.definition.is_some().into());
        if let Some(site) = self.definition {
            write_site(wire.row, site);
        }
        wire.row.compact_count(self.sites.len())?;
        let mut previous = 0;
        for (value, site) in self.sites {
            wire.row.compact_word(value - previous);
            write_site(wire.row, site);
            previous = value;
        }
        Ok(())
    }
}

fn write_site(row: &mut Writer, site: PortableSite) {
    row.compact_word(site.file);
    row.compact_word(site.position.line);
    row.compact_word(site.position.column);
}

fn read_site(
    row: &mut crate::names::metadata::Reader<'_>,
    files: &[u32],
) -> WireResult<PortableSite> {
    let file = files
        .get(row.compact_word()? as usize)
        .copied()
        .ok_or("invalid metadata caller file")?;
    let line = row.compact_word()?;
    let column = row.compact_word()?;
    if line == 0 || column == 0 {
        return Err("invalid metadata caller position");
    }
    Ok(PortableSite {
        file,
        position: Position { line, column },
    })
}

impl Decode<'_, '_, '_> {
    pub(super) fn read_caller_sites(
        &mut self,
        model: &mut Model,
        kind: BodyKind,
    ) -> WireResult<()> {
        let mut files = Vec::new();
        for _ in 0..self.input.row.compact_count(4)? {
            let path = self.input.row.string()?;
            if path.is_empty() || path.as_bytes().contains(&0) {
                return Err("invalid metadata caller filename");
            }
            files.push(self.typed.patterns.text.intern(path.as_bytes()));
        }
        let definition = self.input.row.boolean()?;
        if definition {
            if !matches!(kind, BodyKind::Function(_))
                || !(self.resumable || self.typed.tracks_caller(self.owner))
            {
                return Err("metadata caller definition requires a tracked function");
            }
            let site = read_site(&mut self.input.row, &files)?;
            model
                .caller_definitions
                .get_or_insert_with(Box::default)
                .insert(self.owner, site);
        }
        let count = self.input.row.compact_count(4)?;
        if count == 0 && !definition
            || count > self.bounds.values
            || files.len() > count + usize::from(definition)
        {
            return Err("invalid metadata caller site count");
        }
        let mut value = 0u32;
        model.caller_sites.reserve(count);
        for index in 0..count {
            let delta = self.input.row.compact_word()?;
            value = value
                .checked_add(delta)
                .ok_or("metadata caller value overflow")?;
            let site = read_site(&mut self.input.row, &files)?;
            if index != 0 && delta == 0
                || !matches!(
                    model.values.get(value as usize).map(|value| value.kind),
                    Some(Rvalue::Call { .. })
                )
            {
                return Err("invalid metadata caller site");
            }
            model.caller_sites.push((value, site));
        }
        Ok(())
    }
}
