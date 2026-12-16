use super::{
    DefId, Exports, Graph, HashMap, Kind, ROOT_SCOPE, Range, Reader, ScopeId, WireResult, Writer,
};
use crate::names::metadata::wire_index;

const TAG: &[u8; 4] = b"NAM1";

pub(super) struct Paths {
    prefixes: Box<[Range<u32>]>,
    entries: Box<[(u32, u32)]>,
}

pub(in crate::names) fn named_definition(kind: Kind) -> bool {
    matches!(
        kind,
        Kind::Struct
            | Kind::Enum
            | Kind::Variant
            | Kind::Trait
            | Kind::Function
            | Kind::ForeignType
            | Kind::Module
    )
}

impl Paths {
    pub(super) fn write(graph: &Graph, exports: &Exports, out: &mut Writer) -> WireResult<()> {
        let mut known = HashMap::default();
        let mut prefixes = Vec::new();
        let mut entries = Vec::new();
        for (ordinal, &def) in exports.definitions.iter().enumerate() {
            let Some(definition) = graph.definitions.get(def.index()) else {
                continue;
            };
            if !named_definition(definition.kind) || definition.scope == ROOT_SCOPE {
                continue;
            }
            let index = *known.entry(definition.scope).or_insert_with(|| {
                let prefix = graph.local_defining_prefix(definition.scope);
                if prefix.is_empty() {
                    return None;
                }
                let index = prefixes.len();
                prefixes.push(prefix);
                Some(index)
            });
            if let Some(index) = index {
                entries.push((super::wire_index(ordinal)?, super::wire_index(index)?));
            }
        }
        if entries.is_empty() {
            return Ok(());
        }
        out.0.extend(TAG);
        out.count(prefixes.len())?;
        for prefix in prefixes {
            out.string(&prefix)?;
        }
        out.compact_count(entries.len())?;
        let mut previous = 0;
        for (ordinal, prefix) in entries {
            out.compact_word(ordinal - previous);
            out.compact_word(prefix);
            previous = ordinal;
        }
        Ok(())
    }

    pub(super) fn read(
        bytes: &[u8],
        input: &mut Reader<'_>,
        definitions: usize,
    ) -> WireResult<Option<Self>> {
        if input.finished() {
            return Ok(None);
        }
        if input.take(TAG.len())? != TAG {
            return Err("unknown metadata path frame");
        }
        let count = input.count(4)?;
        let mut prefixes = Vec::with_capacity(count);
        for _ in 0..count {
            let prefix = input.string()?;
            let end = u32::try_from(bytes.len() - input.remaining().len())
                .map_err(|_| "oversized metadata path")?;
            if prefix.is_empty() {
                return Err("empty metadata path prefix");
            }
            prefixes.push(end - wire_index(prefix.len())?..end);
        }
        let count = input.compact_word()? as usize;
        if count >= definitions {
            return Err("invalid metadata path table size");
        }
        if count > input.remaining().len() / 2 {
            return Err("truncated metadata path entries");
        }
        let mut entries = Vec::with_capacity(count);
        let mut ordinal = 0u32;
        for _ in 0..count {
            let delta = input.compact_word()?;
            let prefix = input.compact_word()?;
            ordinal = ordinal
                .checked_add(delta)
                .ok_or("invalid metadata path index")?;
            if delta == 0 || ordinal as usize >= definitions || prefix as usize >= prefixes.len() {
                return Err("invalid metadata path index");
            }
            entries.push((ordinal, prefix));
        }
        Ok(Some(Self {
            prefixes: prefixes.into_boxed_slice(),
            entries: entries.into_boxed_slice(),
        }))
    }

    fn get<'a>(&self, bytes: &'a [u8], ordinal: u32) -> Option<&'a str> {
        let index = self
            .entries
            .binary_search_by_key(&ordinal, |&(ordinal, _)| ordinal)
            .ok()?;
        let range = &self.prefixes[self.entries[index].1 as usize];
        std::str::from_utf8(&bytes[range.start as usize..range.end as usize]).ok()
    }
}

impl Graph {
    pub(in crate::names) fn imported_closure_owner(&self, def: DefId) -> Option<DefId> {
        let data = self.metadata.as_ref()?;
        let (artifact, ordinal) = data.locate(def)?;
        let artifact = &data.artifacts[artifact];
        let flavor = artifact.flavor(ordinal)?;
        let mut row = artifact.row(&artifact.definitions[ordinal as usize]);
        if !flavor.closure() {
            return None;
        }
        row.byte().ok()?;
        artifact.name(&mut row).ok()?;
        artifact.symbol(&mut row).ok()?;
        let _ = row.indices().ok()?;
        Some(artifact.def(row.word().ok()? as usize))
    }

    fn local_defining_prefix(&self, mut scope: ScopeId) -> String {
        let mut names = Vec::new();
        while scope != ROOT_SCOPE {
            let row = self.scope(scope);
            if let Some(parent) = row.parent {
                if let Some(&def) = self
                    .defining_scopes
                    .as_ref()
                    .and_then(|owners| owners.get(&scope))
                {
                    names.push(self.def(def).name);
                }
                scope = parent;
            } else if let Some(module) = self.modules.get(row.module).definition {
                let definition = self.def(module);
                names.push(definition.name);
                scope = definition.scope;
            } else {
                break;
            }
        }
        let mut prefix = String::new();
        for name in names.into_iter().rev() {
            prefix.push_str(self.names.get(name));
            prefix.push_str("::");
        }
        prefix
    }

    pub(in crate::names) fn write_defining_path(&self, out: &mut String, def: DefId) {
        if let Some((artifact, ordinal)) = self.metadata.as_ref().and_then(|data| {
            data.locate(def)
                .map(|(artifact, ordinal)| (&data.artifacts[artifact], ordinal))
        }) {
            out.push_str(&artifact.identity.name);
            if ordinal != 0 {
                out.push_str("::");
                if let Some(prefix) = artifact
                    .defining_paths
                    .as_ref()
                    .and_then(|paths| paths.get(&artifact.bytes, ordinal))
                {
                    out.push_str(prefix);
                }
                out.push_str(self.names.get(self.def(def).name));
            }
            return;
        }
        out.push_str(self.source_crate_name.as_deref().unwrap_or("crate"));
        out.push_str("::");
        let definition = self.def(def);
        out.push_str(&self.local_defining_prefix(definition.scope));
        out.push_str(self.names.get(definition.name));
    }
}
