pub(super) mod defining_paths;
mod directory;
pub(super) mod foreign_inherent;
mod graph;
mod hosted;
mod payloads;
mod proofs;
pub(crate) use payloads::MetadataSource;
use payloads::{Payloads, read_file};
pub(super) use proofs::Proofs;
mod implementations;
mod legacy;
mod macros;
pub(super) mod policies;
pub(super) mod primitive_inherent;
pub(super) mod source_ordinals;
pub(super) use legacy::LegacyArguments;
mod spellings;
mod wire;

pub(super) use graph::Exports;
pub(super) use implementations::{ImplHead, ImplRow};
pub(super) use macros::{MACRO_EDITION, MacroFrame, MacroKey, MacroPaths, TOKEN_EDITIONS};
pub(super) use wire::{Reader, Result as WireResult, Writer, wire_index};

use crate::fasthash::HashSet;
use std::collections::BTreeMap;
use std::io::{self, Write};
use std::ops::{Deref, Range};
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

use super::{
    Access, Binding, BuildHasher, DefId, Definition, ExpansionError, FileId, Graph, HashMap, Key,
    Kind, LibraryIdentity, NameId, Namespace, Origin, ROOT, ROOT_SCOPE, ScopeFlags, ScopeId, Site,
    SourceInherentMembers, Syntax, Sysroot, Target, api_policy, fmt, source_bindings, types,
};
use wire::{CAP_RESUMABLE_BODIES, GENERATED_SCHEMA, GENERATED_VERSION, MAGIC, VERSION};

/// Explicit metadata envelope and capability flags derived once from either
/// the producer's profile or the decoded artifact header. Kept separate from
/// type layout policy (`source_options.layout.compact`).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(in crate::names) struct MetadataCapabilities {
    /// Indexed directory envelope with out-of-line body/inline payloads.
    pub(in crate::names) indexed: bool,
    /// Explicit GBF1 generated-bodies envelope (`module-generated-bodies-v16`).
    pub(in crate::names) generated_envelope: bool,
    /// Permits exporting/importing generated & resumable bodies and their
    /// frame types (async fn, async blocks/closures, generators, coroutines,
    /// and tag 25 async blocks with captured regions).
    pub(in crate::names) resumable_bodies: bool,
}

impl MetadataCapabilities {
    pub(in crate::names) fn from_options(options: &source_bindings::SourceOptions) -> Self {
        let generated_envelope = options.bodies.generated;
        let indexed = options.bodies.portable && !generated_envelope;
        let resumable_bodies = generated_envelope || options.bodies.resumable;
        Self {
            indexed,
            generated_envelope,
            resumable_bodies,
        }
    }
}

const CALLABLE_BUILTINS: u32 = u32::MAX;
const AUTO_BUILTINS: u32 = u32::MAX - 1;
const MEMORY_BUILTINS: u32 = u32::MAX - 2;
const ATOMIC_BUILTINS: u32 = u32::MAX - 3;
const RESULT_BUILTINS: u32 = u32::MAX - 4;
const OPTION_BUILTINS: u32 = u32::MAX - 5;
// Binding rows can name a primitive prelude entry by its scalar type ordinal.
const PRIMITIVE_BINDINGS: u32 = u32::MAX - 6;
const AUTO_FLAGS: u16 = ((1 << super::external::AutoMarker::ALL.len()) - 1) << 1;
const MEMORY_FLAG: u16 = 1 << 6;
const ATOMIC_FLAG: u16 = 1 << 7;
const RESULT_FLAG: u16 = 1 << 8;
const ORDERING_FLAG: u16 = 1 << 9;
const OPTION_FLAG: u16 = 1 << 10;
const SOURCE_PROVIDER: u16 = 1 << 11;
const SOURCE_POLICIES: u16 = 1 << 12;
const SOURCE_INTRINSICS: u16 = 1 << 13;
const SOURCE_SLICE_METHODS: u16 = 1 << 14;
const EXPORTED_MACROS: u16 = 1 << 15;
const INCOMPATIBLE_VERSION: &str = "incompatible metadata version";
const PANIC_PROFILE: &[u8] = b"PNC1";

#[derive(Clone, Copy, PartialEq, Eq)]
enum PanicProfile {
    Abort,
    Unwind,
    RequiredUnwind,
}

impl PanicProfile {
    fn read(input: &mut Reader<'_>) -> WireResult<Self> {
        if !input.remaining().starts_with(PANIC_PROFILE) {
            return Ok(Self::Abort);
        }
        input.take(PANIC_PROFILE.len())?;
        Ok(if input.boolean()? {
            Self::RequiredUnwind
        } else {
            Self::Unwind
        })
    }
}

#[derive(Clone, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub(crate) struct CrateIdentity {
    name: Box<str>,
    disambiguator: Box<str>,
}

impl CrateIdentity {
    pub(crate) fn new(name: &str, disambiguator: &str) -> Self {
        Self {
            name: name.into(),
            disambiguator: disambiguator.into(),
        }
    }

    pub(super) fn write(&self, out: &mut Writer) -> WireResult<()> {
        out.string(&self.name)?;
        out.string(&self.disambiguator)?;
        Ok(())
    }

    pub(in crate::names) fn symbol_prefix(&self) -> String {
        const HEX: &[u8; 16] = b"0123456789abcdef";
        let mut prefix = String::from("rgc");
        for field in [&self.name, &self.disambiguator] {
            prefix.push('$');
            prefix.push_str(&field.len().to_string());
            prefix.push('_');
            for byte in field.bytes() {
                prefix.push(char::from(HEX[usize::from(byte >> 4)]));
                prefix.push(char::from(HEX[usize::from(byte & 15)]));
            }
        }
        prefix.push('$');
        prefix
    }

    pub(in crate::names) fn name(&self) -> &str {
        &self.name
    }

    fn read(input: &mut Reader<'_>) -> WireResult<Self> {
        let name = input.string()?;
        let disambiguator = input.string()?;
        if !LibraryIdentity::valid_identity(name, disambiguator) {
            return Err("invalid metadata crate identity");
        }
        Ok(Self::new(name, disambiguator))
    }
}

impl fmt::Display for CrateIdentity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}@{}", self.name, self.disambiguator)
    }
}

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub(super) struct ItemRef {
    pub(super) krate: u32,
    pub(super) ordinal: u32,
}

impl ItemRef {
    pub(super) fn is_builtin(self) -> bool {
        self.krate >= PRIMITIVE_BINDINGS
    }

    pub(super) fn read(input: &mut Reader<'_>) -> WireResult<Self> {
        Ok(Self {
            krate: input.word()?,
            ordinal: input.word()?,
        })
    }

    pub(super) fn write(self, out: &mut Writer) {
        out.word(self.krate);
        out.word(self.ordinal);
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum BodyOwner {
    Function,
    Closure,
    Initializer,
    AsyncFunction,
    GeneratedBlock,
}

#[derive(Clone, Copy)]
pub(super) struct BodyFlavor {
    pub(super) generic: bool,
    pub(super) const_: bool,
    pub(super) owner: BodyOwner,
    // The body's arithmetic wraps (`WRAPPING_BODY`). The exporter sets the
    // bit when it writes the row; the reader records it here.
    pub(super) wraps: bool,
}

/// A body flavor bit for a generic body: the exporting crate's arithmetic
/// wraps and the function does not inherit a dependent's overflow checks.
pub(super) const WRAPPING_BODY: u8 = 0x40;

impl BodyFlavor {
    pub(super) fn closure(self) -> bool {
        self.owner == BodyOwner::Closure
    }

    pub(super) fn initializer(self) -> bool {
        self.owner == BodyOwner::Initializer
    }

    pub(super) fn async_fn(self) -> bool {
        self.owner == BodyOwner::AsyncFunction
    }

    pub(super) fn generated_block(self) -> bool {
        self.owner == BodyOwner::GeneratedBlock
    }

    pub(super) fn resumable(self) -> bool {
        self.async_fn() || self.generated_block()
    }

    pub(super) fn has_code(self) -> bool {
        self.generic || self.const_ || self.initializer()
    }

    pub(super) fn flags(self) -> u8 {
        let owner = match self.owner {
            BodyOwner::Function => 0,
            BodyOwner::Closure => 4,
            BodyOwner::Initializer => 8,
            BodyOwner::AsyncFunction => 16,
            BodyOwner::GeneratedBlock => 32,
        };
        u8::from(self.generic) | u8::from(self.const_) << 1 | owner
    }
}

struct BodyRow {
    owner: u32,
    flavor: BodyFlavor,
    bytes: Range<u32>,
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(super) struct InlineId {
    pub(super) krate: u32,
    pub(super) ordinal: u32,
}

struct InlineRow {
    owner: u32,
    parent: u32,
    bytes: Range<u32>,
}

pub(super) const INLINE_ROOT: u32 = u32::MAX;
pub(super) const INLINE_PROMOTION: u32 = u32::MAX - 1;

pub(super) struct Artifact {
    data: Arc<ArtifactData>,
    base: usize,
    crate_map: Vec<usize>,
}

impl Artifact {
    fn from_data(data: Arc<ArtifactData>) -> Self {
        Self {
            data,
            base: 0,
            crate_map: Vec::new(),
        }
    }
}

impl Deref for Artifact {
    type Target = ArtifactData;

    fn deref(&self) -> &ArtifactData {
        &self.data
    }
}

/// Visibility in a whole source graph. No new bindings or bodies enter the
/// metadata stream, including when an alias makes a private type reachable.
#[derive(Default)]
pub(super) struct SourcePrivacy {
    pub(super) types: Vec<usize>,
    pub(super) constants: Vec<(usize, Box<str>)>,
    pub(super) values: Vec<(usize, Box<str>)>,
}

struct Templates {
    bodies: Vec<BodyRow>,
    inline: Vec<InlineRow>,
    proofs: Vec<Range<u32>>,
}

impl Templates {
    fn read(
        input: &mut Reader<'_>,
        prefix: &[u8],
        definitions: &[Range<u32>],
        payloads: &mut Payloads,
        size: usize,
        resumable_bodies: bool,
    ) -> WireResult<Self> {
        let mut next = wire_index(prefix.len())?;
        let bodies = directory::read_bodies(input, definitions.len(), &mut next, resumable_bodies)?;
        let inline = directory::read_inline(input, prefix, definitions, &mut next)?;
        let count = input.count(1)?;
        if count > bodies.len() + inline.len() {
            return Err("too many metadata proofs");
        }
        let mut proofs = Vec::with_capacity(count);
        for _ in 0..count {
            let range = directory::payload_range(input, &mut next)?;
            if range.len() < 8 {
                return Err("invalid metadata proof length");
            }
            proofs.push(range);
        }
        payloads.validate(
            prefix.len(),
            size,
            bodies.len() + inline.len() + proofs.len(),
            next,
        )?;
        Ok(Self {
            bodies,
            inline,
            proofs,
        })
    }
}

struct SourceSections {
    source_roles: Vec<(source_bindings::Role, u32)>,
    policies: Vec<(u32, api_policy::Policy)>,
    policy_pool: Option<Arc<policies::Pool>>,
    source_intrinsics: Vec<u32>,
    incoherent_inherent_heads: Box<[u32]>,
    source_slice_methods: Option<Box<[u32]>>,
    source_ordinals: Option<Box<source_ordinals::Ordinals>>,
    declaration_identities: u32,
    defining_paths: Option<Box<defining_paths::Paths>>,
}

impl SourceSections {
    fn read(
        input: &mut Reader<'_>,
        prefix: &[u8],
        definitions: &[Range<u32>],
        crate_name: &str,
        builtins: u16,
        indexed: bool,
    ) -> WireResult<Self> {
        let mut source_roles = if builtins & SOURCE_PROVIDER != 0 {
            let roles = source_bindings::Roles::read(input, definitions.len())?;
            if roles
                .iter()
                .any(|&(role, _)| role == source_bindings::Role::BeginPanic)
            {
                return Err("begin_panic metadata requires the standard library provider");
            }
            roles
        } else {
            Vec::new()
        };
        let mut policies = Vec::new();
        let mut policy_pool = None;
        if builtins & SOURCE_POLICIES != 0 && indexed {
            policy_pool = Some(Arc::new(policies::Pool::read(input, definitions.len())?));
        } else if builtins & SOURCE_POLICIES != 0 {
            for _ in 0..input.count(9)? {
                let ordinal = input.word()?;
                if ordinal as usize >= definitions.len()
                    || policies
                        .last()
                        .is_some_and(|(previous, _)| *previous >= ordinal)
                {
                    return Err("invalid metadata policy owner");
                }
                policies.push((ordinal, api_policy::Policy::read(input)?));
            }
        }
        let source_intrinsics = Self::read_intrinsics(input, builtins, definitions.len())?;
        let source_slice_methods = if builtins & SOURCE_SLICE_METHODS != 0 {
            Some(Artifact::read_slice_methods(
                input,
                &source_roles,
                definitions.len(),
            )?)
        } else {
            None
        };
        let source_ordinals = if input.remaining().starts_with(b"ORD1") {
            Some(Box::new(source_ordinals::Ordinals::read(
                prefix,
                definitions,
                input,
            )?))
        } else {
            None
        };
        let declaration_identities =
            source_ordinals::read_identities(prefix, input, definitions.len())?;
        let defining_paths = if matches!(
            input.remaining().get(..4),
            Some(b"ALC1" | b"INH1" | b"EDN1" | PANIC_PROFILE)
        ) {
            None
        } else {
            defining_paths::Paths::read(prefix, input, definitions.len())?.map(Box::new)
        };
        if builtins & SOURCE_PROVIDER == 0 && input.remaining().starts_with(b"ALC1") {
            input.take(4)?;
            source_roles = source_bindings::Roles::read(input, definitions.len())?;
            if source_roles
                .iter()
                .any(|&(role, _)| !role.client_role(crate_name))
            {
                return Err("invalid supplemental source metadata role");
            }
        }
        if !source_intrinsics.is_empty()
            && builtins & SOURCE_PROVIDER == 0
            && !source_roles
                .iter()
                .any(|&(role, _)| role == source_bindings::Role::OwnedBox)
        {
            return Err("intrinsic metadata requires a source provider");
        }
        let incoherent_inherent_heads = Self::read_inherent_heads(input, definitions.len())?;
        Ok(Self {
            source_roles,
            policies,
            policy_pool,
            source_intrinsics,
            incoherent_inherent_heads,
            source_slice_methods,
            source_ordinals,
            declaration_identities,
            defining_paths,
        })
    }

    fn read_inherent_heads(input: &mut Reader<'_>, count: usize) -> WireResult<Box<[u32]>> {
        if input.remaining().starts_with(b"INH1") {
            input.take(4)?;
            let mut heads = Vec::new();
            for ordinal in input.indices()? {
                if ordinal as usize >= count
                    || heads.last().is_some_and(|&previous| previous >= ordinal)
                {
                    return Err("invalid incoherent inherent metadata owner");
                }
                heads.push(ordinal);
            }
            Ok(heads.into_boxed_slice())
        } else {
            Ok(Box::default())
        }
    }

    fn read_intrinsics(
        input: &mut Reader<'_>,
        builtins: u16,
        count: usize,
    ) -> WireResult<Vec<u32>> {
        let mut source_intrinsics = Vec::new();
        if builtins & SOURCE_INTRINSICS != 0 {
            for ordinal in input.indices()? {
                if ordinal == 0
                    || ordinal as usize >= count
                    || source_intrinsics
                        .last()
                        .is_some_and(|&previous| previous >= ordinal)
                {
                    return Err("invalid metadata intrinsic owner");
                }
                source_intrinsics.push(ordinal);
            }
        }
        Ok(source_intrinsics)
    }
}

pub(super) struct ArtifactData {
    capabilities: MetadataCapabilities,
    privacy: SourcePrivacy,
    bytes: Vec<u8>,
    payloads: Payloads,
    spellings: Option<Vec<Range<u32>>>,
    identity: CrateIdentity,
    symbol_prefix: OnceLock<Box<str>>,
    edition: crate::edition::Edition,
    panic: PanicProfile,
    dependencies: Vec<CrateIdentity>,
    pub(super) definitions: Vec<Range<u32>>,
    pub(super) bindings: Vec<Range<u32>>,
    pub(super) types: Vec<Range<u32>>,
    bodies: Vec<BodyRow>,
    inline: Vec<InlineRow>,
    proofs: Vec<Range<u32>>,
    implementations: Vec<Range<u32>>,
    builtins: u16,
    source_roles: Vec<(source_bindings::Role, u32)>,
    policies: Vec<(u32, api_policy::Policy)>,
    policy_pool: Option<Arc<policies::Pool>>,
    source_intrinsics: Vec<u32>,
    incoherent_inherent_heads: Box<[u32]>,
    source_slice_methods: Option<Box<[u32]>>,
    source_ordinals: Option<Box<source_ordinals::Ordinals>>,
    declaration_identities: u32,
    defining_paths: Option<Box<defining_paths::Paths>>,
}

impl Artifact {
    pub(in crate::names) fn symbol_prefix(&self) -> &str {
        self.symbol_prefix
            .get_or_init(|| self.identity.symbol_prefix().into_boxed_str())
    }

    fn source_inherent_members(
        &self,
        graph: &mut Graph,
    ) -> WireResult<Option<Box<SourceInherentMembers>>> {
        let mut row = self.row(&self.definitions[0]);
        if item_kind(row.byte()?)?.0 != Kind::Module {
            return Err("invalid source provider root");
        }
        self.name(&mut row)?;
        if row.finished() {
            return Ok(None);
        }
        let count = row.count(17)?;
        let mut names = Vec::with_capacity(count);
        for _ in 0..count {
            self.root_method_item(&mut row, graph, Kind::SelfType)?;
            let method = self.root_method_item(&mut row, graph, Kind::Function)?;
            names.push(graph.def(method).name);
            if row.boolean()? {
                row.take(8)?;
            }
        }
        if !row.finished() {
            graph.ensure_primitives();
        }
        let primitives = self.index_primitive_members(graph, &mut row)?;
        row.finish()?;
        names.sort_unstable();
        names.dedup();
        Ok(Some(Box::new(SourceInherentMembers {
            root: self.def(0),
            root_methods: names.into_boxed_slice(),
            root_used: false,
            primitives,
        })))
    }

    fn root_method_item(
        &self,
        row: &mut Reader<'_>,
        graph: &Graph,
        kind: Kind,
    ) -> WireResult<DefId> {
        let item = ItemRef::read(row)?;
        if item.krate != 0 || item.ordinal as usize >= self.definitions.len() {
            return Err("invalid metadata pointer method identity");
        }
        let def = self.def(item.ordinal as usize);
        if graph.def(def).kind != kind {
            return Err("invalid metadata pointer method declaration");
        }
        Ok(def)
    }

    pub(super) fn source_intrinsics(&self) -> &[u32] {
        &self.source_intrinsics
    }

    pub(super) fn has_source_role(&self, role: source_bindings::Role, ordinal: u32) -> bool {
        self.source_roles.contains(&(role, ordinal))
    }

    pub(super) fn slice_method_index(&self) -> Option<&[u32]> {
        self.source_slice_methods.as_deref().map(|methods| {
            // Ordinal zero is the crate root. A leading zero marks a private anchor.
            methods.strip_prefix(&[0]).unwrap_or(methods)
        })
    }

    fn private_slice_length(&self) -> Option<DefId> {
        if self.source_slice_methods.as_deref()?.first() != Some(&0) {
            return None;
        }
        self.source_roles.iter().find_map(|&(role, ordinal)| {
            (role == source_bindings::Role::SliceLen).then(|| self.def(ordinal as usize))
        })
    }

    pub(super) fn capabilities(&self) -> MetadataCapabilities {
        self.capabilities
    }

    fn read_header(bytes: &[u8]) -> WireResult<(Reader<'_>, MetadataCapabilities, &[u8])> {
        if bytes.len() > u32::MAX as usize {
            return Err("metadata exceeds maximum supported size");
        }
        let mut input = Reader::new(bytes);
        if input.take(MAGIC.len())? != MAGIC {
            return Err("incompatible metadata target or header");
        }
        let version = u16::from_le_bytes(input.fixed()?);
        let (capabilities, next) = match version {
            VERSION => (
                MetadataCapabilities {
                    indexed: false,
                    generated_envelope: false,
                    resumable_bodies: false,
                },
                wire_index(bytes.len())?,
            ),
            wire::INDEXED_VERSION => {
                let end = input.word()?;
                let start = input.position();
                let prefix = bytes
                    .get(..end as usize)
                    .ok_or("truncated metadata directory")?;
                input = Reader::new(prefix);
                input.take(start)?;
                let cap_flags = input.byte()?;
                if cap_flags & !CAP_RESUMABLE_BODIES != 0 {
                    return Err("unsupported metadata capability flags");
                }
                (
                    MetadataCapabilities {
                        indexed: true,
                        generated_envelope: false,
                        resumable_bodies: cap_flags & CAP_RESUMABLE_BODIES != 0,
                    },
                    end,
                )
            }
            GENERATED_VERSION if input.take(GENERATED_SCHEMA.len())? == GENERATED_SCHEMA => (
                MetadataCapabilities {
                    indexed: false,
                    generated_envelope: true,
                    resumable_bodies: true,
                },
                wire_index(bytes.len())?,
            ),
            _ => return Err(INCOMPATIBLE_VERSION),
        };
        let prefix = &bytes[..next as usize];
        Ok((input, capabilities, prefix))
    }

    fn read(bytes: Vec<u8>, mut payloads: Payloads) -> WireResult<Self> {
        let (mut input, capabilities, prefix) = Self::read_header(&bytes)?;
        let indexed = capabilities.indexed;
        let identity = CrateIdentity::read(&mut input)?;
        let dependencies = (0..input.count(8)?)
            .map(|_| CrateIdentity::read(&mut input))
            .collect::<WireResult<Vec<_>>>()?;
        let mut seen = HashSet::default();
        if !dependencies
            .iter()
            .all(|dependency| dependency != &identity && seen.insert(dependency))
        {
            return Err("duplicate or self-referential metadata dependency");
        }
        let definitions = input.rows()?;
        let bindings = input.rows()?;
        let spellings = if indexed {
            let names = input.rows()?;
            if names.len() > definitions.len() + bindings.len() {
                return Err("invalid metadata name count");
            }
            Some(names)
        } else {
            None
        };
        let types = input.rows()?;
        let Templates {
            bodies,
            inline,
            proofs,
        } = if indexed {
            Templates::read(
                &mut input,
                prefix,
                &definitions,
                &mut payloads,
                bytes.len(),
                capabilities.resumable_bodies,
            )?
        } else {
            let (bodies, inline) = Self::legacy_templates(
                &bytes,
                &mut input,
                &definitions,
                capabilities.resumable_bodies,
            )?;
            Templates {
                bodies,
                inline,
                proofs: Vec::new(),
            }
        };
        let implementations = input.rows()?;
        let builtins = u16::from_le_bytes(input.fixed()?);
        // All 16 bits have assigned meanings. Validate each section as it
        // is read, including the combinations allowed for a source client.
        let sections = SourceSections::read(
            &mut input,
            prefix,
            &definitions,
            &identity.name,
            builtins,
            indexed,
        )?;
        let edition = if input.remaining().starts_with(b"EDN1") {
            input.take(4)?;
            crate::edition::Edition::from_wire(input.byte()?).ok_or("invalid metadata edition")?
        } else {
            crate::edition::Edition::default()
        };
        let panic = PanicProfile::read(&mut input)?;
        input.finish()?;
        let artifact = Self::from_data(Arc::new(ArtifactData {
            capabilities,
            privacy: SourcePrivacy::default(),
            bytes,
            payloads,
            spellings,
            identity,
            symbol_prefix: OnceLock::new(),
            edition,
            panic,
            dependencies,
            definitions,
            bindings,
            types,
            bodies,
            inline,
            proofs,
            implementations,
            builtins,
            source_roles: sections.source_roles,
            policies: sections.policies,
            policy_pool: sections.policy_pool,
            source_intrinsics: sections.source_intrinsics,
            incoherent_inherent_heads: sections.incoherent_inherent_heads,
            source_slice_methods: sections.source_slice_methods,
            source_ordinals: sections.source_ordinals,
            declaration_identities: sections.declaration_identities,
            defining_paths: sections.defining_paths,
        }));
        for (index, range) in artifact.types.iter().enumerate() {
            if artifact
                .row(range)
                .indices()?
                .any(|child| child as usize >= index)
            {
                return Err("metadata type dependency index out of bounds");
            }
        }
        Ok(artifact)
    }

    fn read_slice_methods(
        input: &mut Reader<'_>,
        source_roles: &[(source_bindings::Role, u32)],
        count: usize,
    ) -> WireResult<Box<[u32]>> {
        let role = source_roles
            .iter()
            .find_map(|&(role, ordinal)| {
                (role == source_bindings::Role::SliceLen).then_some(ordinal)
            })
            .ok_or("slice method metadata requires the slice length role")?;
        let mut methods = Vec::new();
        for ordinal in input.indices()? {
            if ordinal as usize >= count
                || methods.last().is_some_and(|&previous| previous >= ordinal)
            {
                return Err("invalid metadata slice method index");
            }
            methods.push(ordinal);
        }
        if methods.binary_search(&role).is_err() {
            return Err("slice method index is missing its length declaration");
        }
        Ok(methods.into_boxed_slice())
    }

    fn legacy_templates(
        bytes: &[u8],
        input: &mut Reader<'_>,
        definitions: &[Range<u32>],
        generated: bool,
    ) -> WireResult<(Vec<BodyRow>, Vec<InlineRow>)> {
        let mut bodies = input.decode_rows(|range, _| {
            let mut row = Reader::new(&bytes[range.start as usize..range.end as usize]);
            let ordinal = row.word()?;
            if ordinal == 0 || ordinal as usize >= definitions.len() {
                return Err("metadata body owner index out of bounds");
            }
            let flags = row.byte()?;
            BodyRow::new(ordinal, flags, range.start + 5..range.end, generated)
        })?;
        bodies.sort_unstable_by_key(|body| body.owner);
        if bodies.windows(2).any(|pair| pair[0].owner == pair[1].owner) {
            return Err("duplicate metadata body");
        }
        let inline = Self::read_inline(bytes, input, definitions)?;
        Ok((bodies, inline))
    }

    fn read_inline(
        bytes: &[u8],
        input: &mut Reader<'_>,
        definitions: &[Range<u32>],
    ) -> WireResult<Vec<InlineRow>> {
        input.decode_rows(|range, inline: &[InlineRow]| {
            let mut row = Reader::new(&bytes[range.start as usize..range.end as usize]);
            let owner = row.word()?;
            let parent = row.word()?;
            InlineRow::checked(
                bytes,
                definitions,
                inline,
                owner,
                parent,
                range.start + 8..range.end,
            )
        })
    }

    pub(super) fn is_source_provider(&self) -> bool {
        self.builtins & SOURCE_PROVIDER != 0
    }

    pub(super) fn row(&self, range: &Range<u32>) -> Reader<'_> {
        Reader::new(&self.bytes[range.start as usize..range.end as usize])
    }

    pub(super) fn proof_range(
        &self,
        row: &mut Reader<'_>,
        replay: bool,
    ) -> WireResult<Option<Range<u32>>> {
        if self.spellings.is_some() {
            let range = self
                .proofs
                .get(row.word()? as usize)
                .ok_or("metadata proof index out of bounds")?;
            Ok(replay.then(|| range.clone()))
        } else {
            let bytes = row.bytes()?;
            replay.then(|| self.payload_range(bytes)).transpose()
        }
    }

    pub(super) fn payload_range(&self, payload: &[u8]) -> WireResult<Range<u32>> {
        let start = (payload.as_ptr() as usize)
            .checked_sub(self.bytes.as_ptr() as usize)
            .ok_or("metadata payload precedes its artifact")?;
        let end = start
            .checked_add(payload.len())
            .filter(|&end| end <= self.bytes.len())
            .ok_or("metadata payload exceeds its artifact")?;
        Ok(wire_index(start)?..wire_index(end)?)
    }

    pub(super) fn def(&self, ordinal: usize) -> DefId {
        DefId::new(self.base + ordinal)
    }

    pub(super) fn owns_definition(&self, def: DefId) -> bool {
        def.index()
            .checked_sub(self.base)
            .is_some_and(|ordinal| ordinal < self.definitions.len())
    }

    fn body_index(&self, ordinal: u32) -> Option<usize> {
        self.bodies
            .binary_search_by_key(&ordinal, |body| body.owner)
            .ok()
    }

    pub(super) fn flavor(&self, ordinal: u32) -> Option<BodyFlavor> {
        Some(self.bodies[self.body_index(ordinal)?].flavor)
    }

    pub(super) fn body(&self, ordinal: u32) -> WireResult<Option<(BodyFlavor, Reader<'_>)>> {
        let Some(index) = self.body_index(ordinal) else {
            return Ok(None);
        };
        let body = &self.bodies[index];
        Ok(Some((body.flavor, self.payload(index, &body.bytes)?)))
    }

    pub(super) fn has_templates(&self) -> bool {
        !self.bodies.is_empty() || !self.inline.is_empty()
    }

    pub(super) fn inline_count(&self) -> usize {
        self.inline.len()
    }

    pub(super) fn inline_owner(&self, ordinal: u32) -> Option<(DefId, u32)> {
        let entry = self.inline.get(ordinal as usize)?;
        Some((self.def(entry.owner as usize), entry.parent))
    }

    pub(super) fn inline(&self, ordinal: u32) -> WireResult<Option<(DefId, u32, Reader<'_>)>> {
        let Some((owner, parent)) = self.inline_owner(ordinal) else {
            return Ok(None);
        };
        let index = ordinal as usize;
        Ok(Some((
            owner,
            parent,
            self.payload(self.bodies.len() + index, &self.inline[index].bytes)?,
        )))
    }

    pub(super) fn body_owners(&self) -> impl Iterator<Item = (u32, BodyFlavor)> + '_ {
        self.bodies.iter().map(|body| (body.owner, body.flavor))
    }
}

pub(crate) struct MetadataInputs {
    builtins: u16,
    artifacts: Vec<Artifact>,
    aliases: Vec<(String, usize)>,
    implementations: Vec<ImplRow>,
    nominal_constructors: HashMap<DefId, DefId>,
    pub(super) self_check: bool,
}

pub(crate) enum MetadataLoadError {
    Version,
    Detail(String),
}

impl From<String> for MetadataLoadError {
    fn from(detail: String) -> Self {
        Self::Detail(detail)
    }
}

impl MetadataInputs {
    pub(super) fn hidden_constant(&self, head: DefId, name: &str) -> bool {
        self.locate(head).is_some_and(|(krate, ordinal)| {
            self.artifacts[krate]
                .privacy
                .constants
                .iter()
                .any(|(owner, value)| *owner == ordinal as usize && value.as_ref() == name)
        })
    }

    /// The successful lookup path never consults private spellings.
    pub(super) fn hidden_value(&self, graph: &Graph, scope: ScopeId, name: NameId) -> bool {
        let spelling = graph.names.get(name);
        self.artifacts.iter().any(|artifact| {
            artifact.privacy.values.iter().any(|(owner, value)| {
                value.as_ref() == spelling && graph.def(artifact.def(*owner)).members == Some(scope)
            })
        })
    }

    pub(crate) fn load(
        inputs: &[(Option<String>, PathBuf)],
        open: impl Fn(&std::path::Path) -> io::Result<Box<dyn MetadataSource>>,
        local: Option<&CrateIdentity>,
        self_check: bool,
    ) -> std::result::Result<Self, MetadataLoadError> {
        let mut paths = HashMap::default();
        let mut artifacts = BTreeMap::<CrateIdentity, Artifact>::new();
        let mut aliases = BTreeMap::new();
        for (alias, path) in inputs {
            let identity = if let Some(identity) = paths.get(path) {
                identity
            } else {
                let artifact = open(path)
                    .map_err(|error| error.to_string())
                    .and_then(|input| read_file(input, self_check))
                    .map_err(|error| match error.as_str() {
                        INCOMPATIBLE_VERSION => MetadataLoadError::Version,
                        "source diagnostic identity belongs to a foreign provider" => error.into(),
                        _ => format!("{}: {error}", path.display()).into(),
                    })?;
                let identity = artifact.identity.clone();
                if Some(&identity) == local {
                    return Err(format!(
                        "metadata duplicates the current crate identity {identity}"
                    )
                    .into());
                }
                if let Some(existing) = artifacts.get(&identity) {
                    if !existing.same_file(&artifact).map_err(str::to_owned)? {
                        return Err(format!("conflicting metadata for crate {identity}").into());
                    }
                } else {
                    artifacts.insert(identity.clone(), artifact);
                }
                paths.entry(path).or_insert(identity)
            };
            if let Some(alias) = alias
                && aliases.insert(alias.clone(), identity.clone()).is_some()
            {
                return Err(format!("duplicate extern alias {alias}").into());
            }
        }

        Self::assemble(artifacts, aliases, self_check).map_err(MetadataLoadError::Detail)
    }

    fn assemble(
        artifacts: BTreeMap<CrateIdentity, Artifact>,
        aliases: BTreeMap<String, CrateIdentity>,
        self_check: bool,
    ) -> std::result::Result<Self, String> {
        let indices: HashMap<_, _> = artifacts
            .keys()
            .cloned()
            .enumerate()
            .map(|(index, identity)| (identity, index))
            .collect();
        let mut artifacts = artifacts.into_values().collect::<Vec<_>>();
        for (index, artifact) in artifacts.iter_mut().enumerate() {
            artifact.crate_map.push(index);
            for dependency in &artifact.data.dependencies {
                artifact
                    .crate_map
                    .push(*indices.get(dependency).ok_or_else(|| {
                        format!(
                            "metadata for {} requires missing dependency {dependency}",
                            artifact.identity
                        )
                    })?);
            }
        }
        validate_dependency_graph(&artifacts)?;
        let aliases = aliases
            .into_iter()
            .map(|(name, identity)| (name, indices[&identity]))
            .collect();
        let builtins = artifacts
            .iter()
            .fold(0, |flags, artifact| flags | artifact.builtins);
        Ok(Self {
            artifacts,
            aliases,
            implementations: Vec::new(),
            nominal_constructors: HashMap::default(),
            self_check,
            builtins,
        })
    }

    pub(super) fn artifacts(&self) -> &[Artifact] {
        &self.artifacts
    }

    pub(super) fn check_panic_profile(&self, unwind: bool) -> std::result::Result<(), String> {
        let (incompatible, required, selected) = if unwind {
            (PanicProfile::Abort, "abort", "unwind")
        } else {
            (PanicProfile::RequiredUnwind, "unwind", "abort")
        };
        if let Some(artifact) = self
            .artifacts
            .iter()
            .find(|artifact| artifact.panic == incompatible)
        {
            return Err(format!(
                "crate {} requires panic strategy {required}, incompatible with {selected}",
                artifact.identity
            ));
        }
        Ok(())
    }

    pub(super) fn has_source_provider(&self, identity: &CrateIdentity) -> bool {
        self.artifacts
            .binary_search_by(|artifact| artifact.identity.cmp(identity))
            .is_ok_and(|index| self.artifacts[index].builtins & SOURCE_PROVIDER != 0)
    }

    pub(super) fn uses_callable_builtins(&self) -> bool {
        self.builtins & 1 != 0
    }

    pub(super) fn auto_builtins(&self) -> u8 {
        ((self.builtins & AUTO_FLAGS) >> 1) as u8
    }

    pub(super) fn uses_memory_builtins(&self) -> bool {
        self.builtins & MEMORY_FLAG != 0
    }

    pub(super) fn uses_atomic_builtins(&self) -> bool {
        self.builtins & (ATOMIC_FLAG | ORDERING_FLAG) != 0
    }

    pub(super) fn uses_atomic_storage(&self) -> bool {
        self.builtins & ATOMIC_FLAG != 0
    }

    pub(super) fn uses_result_builtin(&self) -> bool {
        self.builtins & RESULT_FLAG != 0
    }

    pub(super) fn uses_option_builtin(&self) -> bool {
        self.builtins & OPTION_FLAG != 0
    }

    pub(super) fn reference(
        &self,
        graph: &Graph,
        artifact: &Artifact,
        item: ItemRef,
    ) -> WireResult<DefId> {
        if item.krate == CALLABLE_BUILTINS {
            let headers = graph
                .call_traits
                .as_ref()
                .filter(|_| artifact.builtins & 1 != 0)
                .ok_or("metadata callable builtins were not declared")?;
            return match item.ordinal {
                0..=2 => Ok(headers.definitions[item.ordinal as usize]),
                3 => Ok(headers.output),
                _ => Err("metadata callable builtin index out of bounds"),
            };
        }
        if item.krate == AUTO_BUILTINS {
            let marker = *super::external::AutoMarker::ALL
                .get(item.ordinal as usize)
                .ok_or("metadata auto trait index out of bounds")?;
            return graph
                .auto_marker_definition(marker)
                .filter(|_| artifact.builtins & (2 << item.ordinal) != 0)
                .ok_or("metadata auto trait builtin was not declared");
        }
        if item.krate == MEMORY_BUILTINS {
            if artifact.builtins & MEMORY_FLAG == 0 {
                return Err("metadata memory builtins were not declared");
            }
            return graph
                .memory_builtin_definition(item.ordinal)
                .ok_or("metadata memory builtin index out of bounds");
        }
        if item.krate == ATOMIC_BUILTINS {
            let flag = if item.ordinal < Graph::ATOMIC_ORDERING_LEN {
                ORDERING_FLAG
            } else {
                ATOMIC_FLAG
            };
            if artifact.builtins & flag == 0 {
                return Err("metadata atomic builtins were not declared");
            }
            return graph
                .atomic_builtin_definition(item.ordinal)
                .ok_or("metadata atomic builtin index out of bounds");
        }
        if item.krate == RESULT_BUILTINS {
            if artifact.builtins & RESULT_FLAG == 0 {
                return Err("metadata Result builtin was not declared");
            }
            return graph
                .result_builtin_definition(item.ordinal)
                .ok_or("metadata Result builtin index out of bounds");
        }
        if item.krate == OPTION_BUILTINS {
            if artifact.builtins & OPTION_FLAG == 0 {
                return Err("metadata Option builtin was not declared");
            }
            return graph
                .option_builtin_definition(item.ordinal)
                .ok_or("metadata Option builtin index out of bounds");
        }
        let &index = artifact
            .crate_map
            .get(item.krate as usize)
            .ok_or("metadata crate index out of bounds")?;
        let owner = &self.artifacts[index];
        if item.ordinal as usize >= owner.definitions.len() {
            return Err("metadata definition index out of bounds");
        }
        Ok(owner.def(item.ordinal as usize))
    }

    pub(super) fn locate(&self, def: DefId) -> Option<(usize, u32)> {
        let pos = self
            .artifacts
            .partition_point(|artifact| artifact.base <= def.index());
        let artifact = self.artifacts.get(pos.checked_sub(1)?)?;
        let ordinal = def.index() - artifact.base;
        (ordinal < artifact.definitions.len()).then_some((pos - 1, u32::try_from(ordinal).ok()?))
    }

    pub(super) fn is_closure(&self, def: DefId) -> bool {
        self.locate(def)
            .and_then(|(krate, ordinal)| self.artifacts[krate].flavor(ordinal))
            .is_some_and(BodyFlavor::closure)
    }
}

fn validate_dependency_graph(artifacts: &[Artifact]) -> std::result::Result<(), String> {
    let mut dependents = vec![Vec::new(); artifacts.len()];
    let mut remaining = Vec::with_capacity(artifacts.len());
    let mut ready = Vec::new();
    for (index, artifact) in artifacts.iter().enumerate() {
        for &dependency in &artifact.crate_map[1..] {
            dependents[dependency].push(index);
        }
        remaining.push(artifact.dependencies.len());
        if artifact.dependencies.is_empty() {
            ready.push(index);
        }
    }
    let mut visited = 0;
    while let Some(index) = ready.pop() {
        visited += 1;
        for &dependent in &dependents[index] {
            remaining[dependent] -= 1;
            if remaining[dependent] == 0 {
                ready.push(dependent);
            }
        }
    }
    if visited == artifacts.len() {
        Ok(())
    } else {
        Err("cyclic metadata dependencies".into())
    }
}

/// Encoded and indexed provider artifacts shared by a source build.
#[derive(Default)]
pub(crate) struct SourceArtifacts {
    artifacts: BTreeMap<CrateIdentity, Arc<ArtifactData>>,
    // Every published crate under its own name; a later crate of the same
    // name replaces an earlier one here.
    aliases: BTreeMap<String, CrateIdentity>,
    // Every published crate under the key that names its source guest.
    keys: BTreeMap<String, CrateIdentity>,
}

/// The crates a source guest with its own extern list still reaches by
/// name, as rustc reaches them through the sysroot.
const SYSROOT_CRATES: [&str; 5] = ["core", "alloc", "std", "proc_macro", "test"];

impl SourceArtifacts {
    pub(crate) fn publish(
        &mut self,
        key: &str,
        name: &str,
        mut metadata: MetadataOutput,
    ) -> std::result::Result<(), String> {
        let privacy = std::mem::take(&mut metadata.privacy);
        let artifact = metadata.into_artifact().map_err(str::to_owned)?;
        self.install(key, name, artifact, privacy)
    }

    fn install(
        &mut self,
        key: &str,
        name: &str,
        mut artifact: Artifact,
        privacy: SourcePrivacy,
    ) -> std::result::Result<(), String> {
        Arc::get_mut(&mut artifact.data)
            .ok_or("source metadata was already shared")?
            .privacy = privacy;
        self.aliases.insert(name.into(), artifact.identity.clone());
        self.keys.insert(key.into(), artifact.identity.clone());
        self.artifacts
            .insert(artifact.identity.clone(), artifact.data);
        Ok(())
    }

    /// The published crates as inputs to the next crate. Without `externs`
    /// it reaches every earlier crate by name. With them, it reaches the
    /// sysroot crates and each `(alias, key)` crate as `alias`.
    pub(crate) fn inputs(
        &self,
        externs: Option<&[(String, String)]>,
    ) -> std::result::Result<MetadataInputs, String> {
        let artifacts = self
            .artifacts
            .iter()
            .map(|(identity, data)| (identity.clone(), Artifact::from_data(Arc::clone(data))))
            .collect();
        let Some(externs) = externs else {
            return MetadataInputs::assemble(artifacts, self.aliases.clone(), false);
        };
        let mut aliases: BTreeMap<_, _> = SYSROOT_CRATES
            .into_iter()
            .filter_map(|name| Some((name.to_owned(), self.aliases.get(name)?.clone())))
            .collect();
        let mut explicit = HashSet::default();
        for (alias, key) in externs {
            let identity = self.keys.get(key).ok_or_else(|| {
                format!("extern {alias} names {key}, not an earlier source crate")
            })?;
            if !explicit.insert(alias.as_str()) {
                return Err(format!("duplicate extern alias {alias}"));
            }
            aliases.insert(alias.clone(), identity.clone());
        }
        MetadataInputs::assemble(artifacts, aliases, false)
    }
}

pub(crate) struct MetadataOutput {
    pub(super) privacy: SourcePrivacy,
    pub(super) tail: Writer,
    sections: Vec<Vec<u8>>,
    payloads: Option<(Vec<u8>, Vec<u8>)>,
}

impl MetadataOutput {
    pub(super) fn write_unwind_profile(&mut self, required: bool) {
        self.tail.0.extend(PANIC_PROFILE);
        self.tail.byte(u8::from(required));
    }

    pub(super) fn write_edition(&mut self, edition: crate::edition::Edition) {
        if edition != crate::edition::Edition::default() {
            self.tail.0.extend(b"EDN1");
            self.tail.byte(edition as u8);
        }
    }

    pub(super) fn new(
        identity: &CrateIdentity,
        imports: Option<&MetadataInputs>,
        capabilities: MetadataCapabilities,
    ) -> WireResult<Self> {
        let mut out = Writer::default();
        out.0.extend(MAGIC);
        if capabilities.generated_envelope {
            out.0.extend(GENERATED_VERSION.to_le_bytes());
            out.0.extend(GENERATED_SCHEMA);
        } else if capabilities.indexed {
            out.0.extend(wire::INDEXED_VERSION.to_le_bytes());
            out.word(0);
            out.byte(u8::from(capabilities.resumable_bodies) * CAP_RESUMABLE_BODIES);
        } else {
            out.0.extend(VERSION.to_le_bytes());
        }
        identity.write(&mut out)?;
        let dependencies = imports.map_or(&[][..], MetadataInputs::artifacts);
        out.count(dependencies.len())?;
        for dependency in dependencies {
            dependency.identity.write(&mut out)?;
        }
        Ok(Self {
            tail: out,
            privacy: SourcePrivacy::default(),
            sections: Vec::new(),
            payloads: capabilities.indexed.then(|| (Vec::new(), Vec::new())),
        })
    }

    pub(super) fn append_section(&mut self, section: Writer) {
        if self.payloads.is_some() {
            self.tail.0.extend_from_slice(&section.0);
        } else if !section.0.is_empty() {
            if !self.tail.0.is_empty() {
                self.sections.push(std::mem::take(&mut self.tail.0));
            }
            self.sections.push(section.0);
        }
    }

    pub(crate) fn write(&self, mut out: impl Write) -> io::Result<()> {
        for section in &self.sections {
            out.write_all(section)?;
        }
        out.write_all(&self.tail.0)?;
        if let Some((bodies, inline)) = &self.payloads {
            out.write_all(bodies)?;
            out.write_all(inline)?;
        }
        Ok(())
    }
}

fn item_tag(kind: Kind, namespace: Namespace) -> WireResult<u8> {
    match (kind, namespace) {
        (Kind::Module, Namespace::Type) => Ok(0),
        (Kind::Function, Namespace::Value) => Ok(1),
        (Kind::Const, Namespace::Value) => Ok(2),
        (Kind::Static, Namespace::Value) => Ok(3),
        (Kind::Struct, Namespace::Type) => Ok(4),
        (Kind::Enum, Namespace::Type) => Ok(5),
        (Kind::Constructor, Namespace::Value) => Ok(6),
        (Kind::Variant, Namespace::Type) => Ok(7),
        (Kind::Variant, Namespace::Value) => Ok(8),
        (Kind::Alias, Namespace::Type) => Ok(9),
        (Kind::Generic, Namespace::Type) => Ok(10),
        (Kind::Generic, Namespace::Value) => Ok(11),
        (Kind::Trait, Namespace::Type) => Ok(12),
        (Kind::SelfType, Namespace::Type) => Ok(13),
        (Kind::Macro, Namespace::Macro) => Ok(14),
        (Kind::ForeignType, Namespace::Type) => Ok(15),
        (Kind::TraitAlias, Namespace::Type) => Ok(16),
        (Kind::AsyncBlock, Namespace::Value) => Ok(17),
        (Kind::GeneratorBlock, Namespace::Value) => Ok(18),
        _ => Err("declaration kind is outside the metadata profile"),
    }
}

fn item_kind(tag: u8) -> WireResult<(Kind, Namespace)> {
    use Kind::{
        Alias, AsyncBlock, Const, Constructor, Enum, ForeignType, Function, GeneratorBlock,
        Generic, Macro, Module, SelfType, Static, Struct, Trait, TraitAlias, Variant,
    };
    match tag {
        0 => Ok((Module, Namespace::Type)),
        1 => Ok((Function, Namespace::Value)),
        2 => Ok((Const, Namespace::Value)),
        3 => Ok((Static, Namespace::Value)),
        4 => Ok((Struct, Namespace::Type)),
        5 => Ok((Enum, Namespace::Type)),
        6 => Ok((Constructor, Namespace::Value)),
        7 => Ok((Variant, Namespace::Type)),
        8 => Ok((Variant, Namespace::Value)),
        9 => Ok((Alias, Namespace::Type)),
        10 => Ok((Generic, Namespace::Type)),
        11 => Ok((Generic, Namespace::Value)),
        12 => Ok((Trait, Namespace::Type)),
        13 => Ok((SelfType, Namespace::Type)),
        14 => Ok((Macro, Namespace::Macro)),
        15 => Ok((ForeignType, Namespace::Type)),
        16 => Ok((TraitAlias, Namespace::Type)),
        17 => Ok((AsyncBlock, Namespace::Value)),
        18 => Ok((GeneratorBlock, Namespace::Value)),
        _ => Err("invalid metadata declaration kind"),
    }
}
