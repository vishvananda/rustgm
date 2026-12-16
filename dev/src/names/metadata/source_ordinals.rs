use super::{
    CrateIdentity, DefId, Definition, Exports, Graph, HashSet, Kind, Namespace, Range, Reader,
    Syntax, Sysroot, WireResult, Writer, item_kind,
};

const TAG: &[u8; 4] = b"ORD1";
const IDENTITIES: &[u8; 4] = b"TID1";
const PORTABLE_BODIES: u8 = 1;
const SOURCE_POINTER_ABI: u8 = 2;

pub(super) fn write_identities(exports: &Exports, out: &mut Writer) {
    out.0.extend(IDENTITIES);
    for &def in &exports.definitions {
        out.word(def.ordinal());
    }
}

pub(super) fn read_identities(
    bytes: &[u8],
    input: &mut Reader<'_>,
    definitions: usize,
) -> WireResult<u32> {
    if input.take(IDENTITIES.len())? != IDENTITIES {
        return Err("unknown declaration identity frame");
    }
    let offset = bytes.len() - input.remaining().len();
    input.take(
        definitions
            .checked_mul(4)
            .ok_or("oversized declaration identity frame")?,
    )?;
    u32::try_from(offset).map_err(|_| "oversized declaration identity offset")
}

impl Graph {
    pub(in crate::names) fn defining_identity(&self, def: DefId) -> (Option<&CrateIdentity>, u32) {
        if let Some((artifact, ordinal)) = self.metadata.as_ref().and_then(|metadata| {
            metadata
                .locate(def)
                .map(|(index, ordinal)| (&metadata.artifacts[index], ordinal))
        }) {
            let identities = &artifact.bytes[artifact.declaration_identities as usize..];
            let identity = u32::from_le_bytes(identities.as_chunks::<4>().0[ordinal as usize]);
            return (Some(&artifact.identity), identity);
        }
        (self.source_options.identity.as_deref(), def.ordinal())
    }
}

pub(super) struct Ordinals {
    // Full source declaration count, including non-exported declarations.
    width: u32,
    portable: bool,
    source_pointer_abi: bool,
    constructors: Box<[(u32, u32)]>,
    overrides: Box<[(u32, u32)]>,
}

pub(super) fn value_constructor(kind: Kind, namespace: Namespace) -> bool {
    matches!(kind, Kind::Constructor | Kind::Variant) && namespace == Namespace::Value
}

fn duplicate_variant_slot(graph: &Graph, def: &Definition) -> bool {
    if def.kind != Kind::Variant || def.namespace != Namespace::Type {
        return false;
    }
    let Some(site) = def.site else { return false };
    let Syntax::Variant(index) = graph.syntax(site) else {
        unreachable!()
    };
    let variant = &graph.modules.file(site.file).arena.items.variants[index as usize];
    !matches!(variant.shape, crate::syntax::items::Shape::Record)
}

pub(in crate::names) fn variant_namespace_slots(graph: &Graph) -> impl Iterator<Item = DefId> + '_ {
    graph
        .aggregate_definitions
        .iter()
        .copied()
        .filter(|&def| duplicate_variant_slot(graph, &graph.def(def)))
}

fn separate_source_namespace(graph: &Graph, def: &Definition) -> bool {
    match def.kind {
        Kind::Macro => true,
        Kind::ExternCrate => def.site.is_some_and(|site| {
            let file = graph.modules.file(site.file);
            let Syntax::Item(item, _) = graph.syntax(site) else {
                return false;
            };
            file.arena.items.records[item.0 as usize]
                .name
                .is_some_and(|name| file.source.spelling(name) == "self")
        }),
        Kind::Variant => duplicate_variant_slot(graph, def),
        _ => false,
    }
}

pub(in crate::names) fn separate_source_slots(graph: &Graph) -> impl Iterator<Item = DefId> + '_ {
    graph
        .definitions
        .iter()
        .enumerate()
        .filter(|(_, def)| separate_source_namespace(graph, def))
        .map(|(index, _)| DefId::new(index))
}

impl Ordinals {
    pub(super) fn write(
        graph: &Graph,
        exports: &Exports,
        overrides: &HashSet<DefId>,
        out: &mut Writer,
    ) -> WireResult<()> {
        let mut width = 1;
        let mut symbol = 1;
        let mut declarations = Vec::new();
        for (index, def) in graph.definitions.locals().skip(1) {
            if def.site.is_none() || separate_source_namespace(graph, def) {
                continue;
            }
            width += 1;
            if def.kind == Kind::Generic && def.namespace != Namespace::Lifetime {
                // Type and const binders count towards the crate's range but
                // are omitted from the executable names within that range.
                continue;
            }
            let id = DefId::new(index);
            if (value_constructor(def.kind, def.namespace) || overrides.contains(&id))
                && let Some(export) = exports.ordinal(id)
            {
                declarations.push((export, symbol));
            }
            symbol += 1;
        }
        declarations.sort_unstable_by_key(|&(export, _)| export);
        out.0.extend(TAG);
        out.word(width);
        out.byte(
            (u8::from(graph.source_options.bodies.portable) * PORTABLE_BODIES)
                | (u8::from(graph.local_source_pointer_abi()) * SOURCE_POINTER_ABI),
        );
        out.count(declarations.len())?;
        for (export, symbol) in declarations {
            out.word(export);
            out.word(symbol);
        }
        Ok(())
    }

    pub(super) fn read(
        bytes: &[u8],
        definitions: &[Range<u32>],
        input: &mut Reader<'_>,
    ) -> WireResult<Self> {
        if input.take(TAG.len())? != TAG {
            return Err("unknown source declaration numbering frame");
        }
        let width = input.word()?;
        if width == 0 {
            return Err("invalid source declaration count");
        }
        let flags = input.byte()?;
        if flags & !(PORTABLE_BODIES | SOURCE_POINTER_ABI) != 0 {
            return Err("invalid source declaration flags");
        }
        let count = input.count(8)?;
        if count > definitions.len() {
            return Err("invalid source declaration numbering count");
        }
        let mut constructors = Vec::new();
        let mut overrides = Vec::new();
        let mut symbols = HashSet::with_capacity_and_hasher(count, crate::fasthash::Build);
        let mut previous = None;
        for _ in 0..count {
            let export = input.word()?;
            let symbol = input.word()?;
            let kind = definitions
                .get(export as usize)
                .and_then(|range| (!range.is_empty()).then(|| bytes[range.start as usize]))
                .and_then(|tag| item_kind(tag).ok());
            if symbol == 0
                || symbol >= width
                || !symbols.insert(symbol)
                || previous.is_some_and(|previous| previous >= export)
            {
                return Err("invalid source declaration numbering");
            }
            previous = Some(export);
            match kind {
                Some((kind, ns)) if value_constructor(kind, ns) => {
                    constructors.push((export, symbol));
                }
                Some((Kind::Function, Namespace::Value)) => overrides.push((export, symbol)),
                _ => return Err("invalid source declaration numbering"),
            }
        }
        Ok(Self {
            width,
            portable: flags & PORTABLE_BODIES != 0,
            source_pointer_abi: flags & SOURCE_POINTER_ABI != 0,
            constructors: constructors.into_boxed_slice(),
            overrides: overrides.into_boxed_slice(),
        })
    }

    pub(super) fn constructor_owners(&self) -> impl Iterator<Item = u32> + '_ {
        self.constructors.iter().map(|&(owner, _)| owner)
    }

    pub(super) fn override_owners(&self) -> impl Iterator<Item = u32> + '_ {
        self.overrides.iter().map(|&(owner, _)| owner)
    }
}

impl Graph {
    fn local_source_pointer_abi(&self) -> bool {
        self.has_source_sysroot()
            && (!self.source_provider()
                || !self.source_options.bodies.portable
                || self.source_options.layout.pointer_abi)
    }

    pub(in crate::names) fn source_pointer_abi(&self, def: DefId) -> bool {
        if let Some((artifact, _)) = self.metadata.as_ref().and_then(|metadata| {
            metadata
                .locate(def)
                .map(|(index, ordinal)| (&metadata.artifacts[index], ordinal))
        }) {
            return artifact.source_ordinals.as_ref().is_some_and(|ordinals| {
                ordinals.source_pointer_abi || artifact.is_source_provider() && !ordinals.portable
            });
        }
        self.local_source_pointer_abi()
    }

    pub(in crate::names) fn portable_source_declaration(&self, def: DefId) -> bool {
        if let Some((artifact, _)) = self.metadata.as_ref().and_then(|metadata| {
            metadata
                .locate(def)
                .map(|(index, ordinal)| (&metadata.artifacts[index], ordinal))
        }) {
            return artifact.is_source_provider()
                && artifact
                    .source_ordinals
                    .as_ref()
                    .is_some_and(|ordinals| ordinals.portable);
        }
        self.source_provider() && self.source_options.bodies.portable
    }

    pub(in crate::names) fn portable_declaration(&self, def: DefId) -> bool {
        if let Some((metadata, krate)) = self
            .metadata
            .as_ref()
            .and_then(|metadata| metadata.locate(def).map(|(krate, _)| (metadata, krate)))
        {
            return metadata.artifacts[krate]
                .source_ordinals
                .as_ref()
                .is_some_and(|ordinals| ordinals.portable);
        }
        self.source_options.bodies.portable
    }

    pub(in crate::names) fn imported_ordinal_base(&self) -> Option<(usize, usize, usize)> {
        let metadata = self.metadata.as_ref()?;
        let first = metadata.artifacts.first()?;
        let last = metadata.artifacts.last()?;
        let first_local = last.base + last.definitions.len();
        let base = match &self.source_options.sysroot {
            Sysroot::Client(provider) => {
                let selected = metadata
                    .artifacts
                    .iter()
                    .find(|artifact| &artifact.identity == provider)?;
                selected.source_ordinals.as_ref()?;
                // The client's root precedes the source provider's declarations.
                1
            }
            _ if metadata
                .artifacts
                .iter()
                .any(|artifact| artifact.source_ordinals.is_some()) =>
            {
                first.base
            }
            _ => return None,
        };
        let width = metadata
            .artifacts
            .iter()
            .map(|artifact| {
                artifact
                    .source_ordinals
                    .as_ref()
                    .map_or(artifact.definitions.len(), |ordinals| {
                        ordinals.width as usize
                    })
            })
            .sum::<usize>();
        Some((first_local, width + base, base))
    }

    pub(in crate::names) fn source_executable_ordinals(
        &self,
        mut start: usize,
        constructors: &mut Vec<(DefId, usize)>,
        overrides: &mut Vec<(DefId, usize)>,
    ) {
        let Some(metadata) = &self.metadata else {
            return;
        };
        for artifact in &metadata.artifacts {
            if let Some(ordinals) = &artifact.source_ordinals {
                constructors.extend(ordinals.constructors.iter().map(|&(export, symbol)| {
                    (artifact.def(export as usize), start + symbol as usize)
                }));
                overrides.extend(ordinals.overrides.iter().map(|&(export, symbol)| {
                    (artifact.def(export as usize), start + symbol as usize)
                }));
                start += ordinals.width as usize;
            } else {
                // Older dependency artifacts can still reserve a disjoint
                // range using their original declaration table order.
                constructors.extend(artifact.definitions.iter().enumerate().filter_map(
                    |(ordinal, range)| {
                        let (kind, namespace) =
                            item_kind(artifact.bytes[range.start as usize]).ok()?;
                        value_constructor(kind, namespace)
                            .then(|| (artifact.def(ordinal), start + ordinal))
                    },
                ));
                start += artifact.definitions.len();
            }
        }
    }
}
