use super::{
    Artifact, CrateIdentity, DefId, EXPORTED_MACROS, HashMap, HashSet, ItemRef, Kind,
    MetadataInputs, Reader, Sysroot, WireResult, item_kind, source_bindings,
};

pub(in crate::names) const MACRO_EDITION: u32 = u32::MAX;
pub(in crate::names) const TOKEN_EDITIONS: u32 = u32::MAX - 1;

#[derive(Clone, Copy, Eq, Hash, PartialEq)]
pub(in crate::names) struct MacroKey {
    pub(in crate::names) krate: usize,
    pub(in crate::names) ordinal: u32,
}

pub(in crate::names) struct MacroFrame<'a> {
    pub(in crate::names) builtin: u8,
    pub(in crate::names) permissions: u8,
    pub(in crate::names) rules: &'a str,
    pub(in crate::names) edition: crate::edition::Edition,
    token_editions: &'a [u8],
    item_scopes: &'a [u8],
    features: &'a [u8],
}

impl<'a> MacroFrame<'a> {
    pub(in crate::names) fn read(row: &mut Reader<'a>, artifact: &Artifact) -> WireResult<Self> {
        let builtin = row.byte()?;
        let permissions = row.byte()?;
        let rules = row.string()?;
        if builtin != 0 && !artifact.can_export_builtin_macro(builtin)
            || (builtin != 0 && !rules.is_empty())
            || (builtin == 0 && rules.is_empty())
            || builtin != 0 && permissions & 0x80 != 0
        {
            return Err("invalid metadata macro declaration");
        }
        let item_scopes = if row.remaining().starts_with(&[0; 4]) {
            row.word()?;
            let scopes = row.bytes()?;
            if builtin != 0
                || scopes.len() < 4
                || scopes.len() % 4 != 0
                || !scopes.ends_with(&[0; 4])
            {
                return Err("invalid metadata macro scope path");
            }
            scopes
        } else {
            &[]
        };
        let edition = if row.remaining().starts_with(&MACRO_EDITION.to_le_bytes()) {
            row.word()?;
            crate::edition::Edition::from_wire(row.byte()?)
                .ok_or("invalid metadata macro edition")?
        } else {
            artifact.edition
        };
        let token_editions = if row.remaining().starts_with(&TOKEN_EDITIONS.to_le_bytes()) {
            row.word()?;
            let count = row.count(9)?;
            let bytes = row.take(count * 9)?;
            let mut end = 0;
            for range in bytes.chunks_exact(9) {
                let (start, next) = edition_range(range);
                if start < end
                    || start >= next
                    || !rules.is_char_boundary(start as usize)
                    || !rules.is_char_boundary(next as usize)
                    || crate::edition::Edition::from_wire(range[8]).is_none()
                {
                    return Err("invalid metadata token edition range");
                }
                end = next;
            }
            bytes
        } else {
            &[]
        };
        let features = row.remaining();
        let mut previous = "";
        while !row.finished() {
            let feature = row.string()?;
            if feature <= previous || !super::super::api_policy::feature_name(feature) {
                return Err("invalid metadata macro feature allowance");
            }
            previous = feature;
        }
        Ok(Self {
            builtin,
            permissions,
            rules,
            edition,
            token_editions,
            item_scopes,
            features,
        })
    }

    pub(in crate::names) fn token_editions(
        &self,
    ) -> impl ExactSizeIterator<Item = (crate::source::Span, crate::edition::Edition)> + 'a {
        self.token_editions.chunks_exact(9).map(|range| {
            let (start, end) = edition_range(range);
            (
                crate::source::Span { start, end },
                crate::edition::Edition::from_wire(range[8]).unwrap(),
            )
        })
    }

    pub(in crate::names) fn item_scopes(&self) -> impl Iterator<Item = u32> + 'a {
        self.item_scopes
            .chunks_exact(4)
            .map(|word| u32::from_le_bytes(word.try_into().unwrap()))
    }

    pub(in crate::names) fn features(&self) -> impl Iterator<Item = &'a str> {
        let mut reader = Reader::new(self.features);
        std::iter::from_fn(move || (!reader.finished()).then(|| reader.string().unwrap()))
    }
}

impl Artifact {
    fn can_export_builtin_macro(&self, tag: u8) -> bool {
        use super::super::expansion::source_builtins::{client_builtin_crate, valid_tag};
        if let Some(provider) = client_builtin_crate(tag) {
            self.identity.name.as_ref() == provider && !self.is_source_provider()
        } else {
            self.is_source_provider() && valid_tag(tag)
        }
    }
}

fn edition_range(range: &[u8]) -> (u32, u32) {
    (
        u32::from_le_bytes(range[..4].try_into().unwrap()),
        u32::from_le_bytes(range[4..8].try_into().unwrap()),
    )
}

#[derive(Default)]
pub(in crate::names) struct MacroPaths<'a> {
    modules: HashMap<MacroKey, HashMap<&'a str, MacroKey>>,
    // An import graph may contain more than one source provider.
    discriminant_modules: HashSet<MacroKey>,
    macros: HashMap<MacroKey, HashMap<&'a str, MacroKey>>,
}

impl<'a> MacroPaths<'a> {
    pub(in crate::names) fn build(inputs: &'a MetadataInputs) -> WireResult<Self> {
        let mut paths = Self::default();
        if inputs.builtins & EXPORTED_MACROS == 0 {
            return Ok(paths);
        }
        for (krate, artifact) in inputs.artifacts.iter().enumerate() {
            for range in &artifact.bindings {
                let mut row = artifact.row(range);
                let owner = MacroKey {
                    krate,
                    ordinal: row.word()?,
                };
                let name = artifact.name(&mut row)?;
                let target = ItemRef::read(&mut row)?;
                if target.is_builtin() {
                    continue;
                }
                let krate = *artifact
                    .crate_map
                    .get(target.krate as usize)
                    .ok_or("metadata crate index out of bounds")?;
                let key = MacroKey {
                    krate,
                    ordinal: target.ordinal,
                };
                let (kind, mut declaration) = inputs.declaration(key)?;
                let map = match kind {
                    Kind::Module => &mut paths.modules,
                    Kind::Macro => &mut paths.macros,
                    Kind::Function if name == "discriminant_value" => {
                        if owner.krate == key.krate
                            && artifact.source_intrinsics.contains(&key.ordinal)
                            && artifact.name(&mut declaration)? == name
                        {
                            paths.discriminant_modules.insert(owner);
                        }
                        continue;
                    }
                    _ => continue,
                };
                if map.entry(owner).or_default().insert(name, key).is_some() {
                    return Err("duplicate metadata macro path binding");
                }
            }
        }
        Ok(paths)
    }

    pub(in crate::names) fn has_discriminant_value(&self, krate: usize) -> bool {
        self.module_in(MacroKey { krate, ordinal: 0 }, ["intrinsics"])
            .is_some_and(|owner| self.discriminant_modules.contains(&owner))
    }

    pub(in crate::names) fn glob(&self, owner: MacroKey, kind: Kind) -> Vec<(&'a str, MacroKey)> {
        let bindings = match kind {
            Kind::Module => &self.modules,
            Kind::Macro => &self.macros,
            _ => unreachable!(),
        };
        let Some(members) = bindings.get(&owner) else {
            return Vec::new();
        };
        // Give imported names and expansion records a stable order.
        let mut members: Vec<_> = members.iter().map(|(&name, &key)| (name, key)).collect();
        members.sort_unstable_by_key(|&(name, _)| name);
        members
    }

    pub(in crate::names) fn lookup<'path>(
        &self,
        krate: usize,
        modules: impl IntoIterator<Item = &'path str>,
        name: &str,
    ) -> Option<MacroKey> {
        self.lookup_in(MacroKey { krate, ordinal: 0 }, modules, name)
    }

    pub(in crate::names) fn lookup_in<'path>(
        &self,
        owner: MacroKey,
        modules: impl IntoIterator<Item = &'path str>,
        name: &str,
    ) -> Option<MacroKey> {
        let owner = self.module_in(owner, modules)?;
        self.macros.get(&owner)?.get(name).copied()
    }

    pub(in crate::names) fn module_in<'path>(
        &self,
        mut owner: MacroKey,
        modules: impl IntoIterator<Item = &'path str>,
    ) -> Option<MacroKey> {
        for module in modules {
            owner = *self.modules.get(&owner)?.get(module)?;
        }
        Some(owner)
    }
}

impl MetadataInputs {
    pub(in crate::names) fn macro_source_root(&self, identity: &CrateIdentity) -> Option<MacroKey> {
        let krate = self
            .artifacts
            .iter()
            .position(|artifact| &artifact.identity == identity)?;
        Some(MacroKey { krate, ordinal: 0 })
    }

    pub(in crate::names) fn macro_crate(&self, alias: &str) -> Option<usize> {
        if self.builtins & EXPORTED_MACROS == 0 {
            return None;
        }
        let index = self
            .aliases
            .binary_search_by(|(name, _)| name.as_str().cmp(alias))
            .ok()?;
        Some(self.aliases[index].1)
    }

    fn declaration(&self, key: MacroKey) -> WireResult<(Kind, Reader<'_>)> {
        let artifact = &self.artifacts[key.krate];
        let range = artifact
            .definitions
            .get(key.ordinal as usize)
            .ok_or("metadata definition index out of bounds")?;
        let mut row = artifact.row(range);
        let kind = item_kind(row.byte()?)?.0;
        Ok((kind, row))
    }

    pub(in crate::names) fn macro_frame(
        &self,
        key: MacroKey,
    ) -> WireResult<(&str, MacroFrame<'_>)> {
        let (kind, mut row) = self.declaration(key)?;
        let artifact = &self.artifacts[key.krate];
        if kind != Kind::Macro || artifact.builtins & EXPORTED_MACROS == 0 {
            return Err("invalid metadata macro owner");
        }
        let name = artifact.name(&mut row)?;
        let frame = MacroFrame::read(&mut row, artifact)?;
        row.finish()?;
        Ok((name, frame))
    }

    pub(in crate::names) fn macro_source_provider(&self, key: MacroKey, sysroot: &Sysroot) -> bool {
        matches!(sysroot, Sysroot::Client(provider) if self.artifacts[key.krate].identity == *provider)
    }

    pub(in crate::names) fn std_macro_provider(&self, key: MacroKey, sysroot: &Sysroot) -> bool {
        let artifact = &self.artifacts[key.krate];
        artifact.identity.name.as_ref() == "std"
            && matches!(sysroot, Sysroot::Client(core) if artifact.dependencies.contains(core))
    }

    pub(in crate::names) fn standard_library(&self, core: &CrateIdentity) -> Option<MacroKey> {
        let index = self
            .aliases
            .binary_search_by(|(name, _)| name.as_str().cmp("std"))
            .ok()?;
        let krate = self.aliases[index].1;
        let artifact = &self.artifacts[krate];
        (artifact.identity.name.as_ref() == "std" && artifact.dependencies.contains(core))
            .then_some(MacroKey { krate, ordinal: 0 })
    }

    pub(in crate::names) fn macro_role_name(
        &self,
        key: MacroKey,
        role: source_bindings::Role,
    ) -> Option<&str> {
        let artifact = self.artifacts.get(key.krate)?;
        let &(_, ordinal) = artifact
            .source_roles
            .iter()
            .find(|&&(found, _)| found == role)?;
        let (kind, mut row) = self.declaration(MacroKey { ordinal, ..key }).ok()?;
        (kind == Kind::Function)
            .then(|| artifact.name(&mut row).ok())
            .flatten()
    }

    pub(in crate::names) fn macro_definition(&self, key: MacroKey) -> DefId {
        self.artifacts[key.krate].def(key.ordinal as usize)
    }

    pub(in crate::names) fn macro_root(&self, krate: usize) -> Option<DefId> {
        Some(self.artifacts.get(krate)?.def(0))
    }
}
