use crate::fasthash::HashSet;

use crate::literal::{Literal, StringKind};
use crate::syntax::configuration::{BodyAttributeKind, LinkageAttribute};
use crate::syntax::items::ItemKind;

use super::store::{Abi, Shape};
use super::{
    Checker, DefId, Error, ExpansionError, FileId, Graph, HashMap, Missing, NodeId, ROOT_SCOPE,
    Region, Result, Site, Syntax, TypeId, TypedCrate, Types, constants, layout, metadata, regions,
    store,
};

mod native_links;
mod target_intrinsics;
pub(crate) use native_links::NativeLinks;
pub(crate) use target_intrinsics::TargetIntrinsicCensus;

pub(crate) struct LibraryIdentity(Box<str>, crate::names::metadata::CrateIdentity);

impl LibraryIdentity {
    pub(crate) fn new(name: &str, disambiguator: &str) -> Option<Self> {
        if !Self::valid_identity(name, disambiguator) {
            return None;
        }
        let identity = crate::names::metadata::CrateIdentity::new(name, disambiguator);
        Some(Self(internal_prefix(&identity), identity))
    }

    pub(in crate::names) fn valid_identity(name: &str, disambiguator: &str) -> bool {
        identifier(name)
            && name != "_"
            && name.len() <= 64
            && (1..=64).contains(&disambiguator.len())
            && disambiguator.bytes().all(identifier_byte)
    }

    pub(crate) fn crate_identity(&self) -> &crate::names::metadata::CrateIdentity {
        &self.1
    }

    pub(crate) fn prefix(&self) -> &str {
        &self.0
    }

    fn symbol_prefix(&self) -> &str {
        &self.0[..self.0.len() - INTERNAL_SUFFIX.len()]
    }
}

const INTERNAL_SUFFIX: &str = "internal$";

pub(super) fn internal_prefix(identity: &crate::names::metadata::CrateIdentity) -> Box<str> {
    let mut prefix = identity.symbol_prefix();
    prefix.push_str(INTERNAL_SUFFIX);
    prefix.into_boxed_str()
}

fn identifier(value: &str) -> bool {
    value
        .as_bytes()
        .first()
        .is_some_and(|&b| b == b'_' || b.is_ascii_alphabetic())
        && value.bytes().all(identifier_byte)
}

fn identifier_byte(byte: u8) -> bool {
    byte == b'_' || byte.is_ascii_alphanumeric()
}

// LLVM scalar integers have a width but no signedness. Use the same
// bit operations as the Rust intrinsics after checking the declared ABI.
fn integer_intrinsic(name: &str) -> Option<super::instances::IntrinsicOp> {
    use crate::names::source_bindings::IntBits;
    let (op, suffix) = name.strip_prefix("llvm.")?.split_once('.')?;
    let width = match suffix {
        "i8" => 8,
        "i16" => 16,
        "i32" => 32,
        "i64" => 64,
        "i128" => 128,
        _ => return None,
    };
    let bits = match op {
        "ctpop" => IntBits::Population,
        "bitreverse" => IntBits::Reverse,
        "bswap" if width != 8 => IntBits::SwapBytes,
        _ => return None,
    };
    Some(super::instances::IntrinsicOp::IntegerBits(bits, width))
}

fn backend_intrinsic(name: &str) -> Option<super::instances::IntrinsicOp> {
    use super::instances::IntrinsicOp;
    Some(match name {
        "llvm.x86.sse2.pause" => IntrinsicOp::Pause,
        "llvm.x86.xgetbv" => IntrinsicOp::Xgetbv,
        _ if let Some(op) = integer_intrinsic(name) => op,
        _ => IntrinsicOp::X86(super::x86_intrinsics::Operation::named(name)?),
    })
}

pub(super) fn unlowered_backend_intrinsic(name: &str) -> bool {
    name.starts_with("llvm.") && backend_intrinsic(name).is_none()
}

impl Checker<'_> {
    fn native_import_symbol(&self, def: DefId) -> Option<&str> {
        if let Some(name) = self.typed.imported_symbols.get(&def) {
            return Some(name);
        }
        let library = self.library?;
        let name = library.names.get(&def)?;
        // An exported Rust definition can have a custom symbol too. Only
        // foreign declarations can denote instructions supplied by us.
        library.imports.contains_key(&def).then_some(name)
    }

    // A nongeneric program still needs instance selection to resolve
    // direct calls and function pointers to LLVM operations.
    pub(super) fn collect_intrinsic_imports(&mut self) {
        let local = self
            .library
            .into_iter()
            .flat_map(|library| library.imports.keys());
        self.typed.body_features.direct_source_call |=
            local.chain(self.typed.imported_symbols.keys()).any(|&def| {
                self.native_import_symbol(def)
                    .is_some_and(|name| name.starts_with("llvm."))
            });
    }

    pub(super) fn native_target_intrinsic(
        &self,
        def: DefId,
    ) -> Option<super::instances::IntrinsicOp> {
        let name = self.native_import_symbol(def)?;
        if self.graph.has_source_sysroot() {
            backend_intrinsic(name)
        } else {
            integer_intrinsic(name)
        }
    }

    pub(super) fn validate_native_import(&self, site: Site, def: DefId) -> Result<()> {
        if let Some(name) = self.native_import_symbol(def)
            && name.starts_with("llvm.")
        {
            let message = match name {
                "llvm.x86.xabort" | "llvm.x86.xbegin" | "llvm.x86.xend" | "llvm.x86.xtest" => {
                    "selected LLVM intrinsic operation is not implemented"
                }
                _ => "target intrinsic has no lowering in the selected native backend",
            };
            return Err(self.error(site, message));
        }
        Ok(())
    }
}

// Independently declared C imports may name different opaque pointees.
// Only compare representations that have the same SysV calling convention.
// Small integers still require the same sign or zero extension.
fn same_c_operand(types: &Types, a: TypeId, b: TypeId) -> bool {
    use super::store::Primitive;
    a == b
        || match (types.get(a), types.get(b)) {
            (Shape::Pointer(_, left), Shape::Pointer(_, right)) => {
                types.thin_pointee(left) && types.thin_pointee(right)
            }
            (
                Shape::Primitive(Primitive::Integer(left)),
                Shape::Primitive(Primitive::Integer(right)),
            ) => left.width() == right.width() && left.width() >= 32,
            _ => false,
        }
}

#[derive(Default)]
pub(super) struct Library {
    pub(super) publish_metadata: bool,
    pub(super) exports: Vec<DefId>,
    // Definitions marked no_mangle or export_name, including statics.
    pub(super) native_exports: Vec<DefId>,
    pub(super) names: HashMap<DefId, Box<str>>,
    pub(super) imports: HashMap<DefId, NativeImport>,
    pub(super) static_imports: HashMap<DefId, StaticImport>,
    pub(super) aliases: HashMap<DefId, DefId>,
    pub(super) weak_definitions: Option<Box<HashSet<DefId>>>,
    pending_alias_checks: Vec<DefId>,
    rust_exports: Vec<DefId>,
    pub(super) static_exports: Vec<DefId>,
    pub(super) panic_handler: Option<DefId>,
    modules: HashMap<super::super::ScopeId, DefId>,
    pub(super) executable: bool,
}

#[derive(Clone, Copy)]
pub(super) struct StaticImport {
    pub(super) unsafe_: bool,
    pub(super) weak: bool,
}

#[derive(Clone, Copy)]
pub(super) struct NativeImport {
    pub(super) unsafe_: bool,
    pub(super) abi: Abi,
}

impl Library {
    pub(super) fn discover(graph: &Graph, executable: bool) -> Result<Self> {
        let mut result = Self {
            executable,
            ..Self::default()
        };
        let mut attributes = exact_attributes(graph)?;
        let mut blocks = HashMap::default();
        for &(scope, site) in &graph.extern_blocks {
            let ItemKind::ExternBlock(unsafe_, abi, _) = item_kind(graph, site) else {
                unreachable!()
            };
            if !unsafe_
                && graph.edition_at(
                    site.file,
                    graph.modules.file(site.file).span(site.node).start,
                ) >= crate::edition::Edition::E2024
            {
                return Err(graph.type_diagnostic(site, "external blocks require unsafe"));
            }
            let abi = callable_convention(graph, site, *abi).ok_or_else(|| {
                graph.type_diagnostic(site, "unsupported foreign calling convention")
            })?;
            blocks.insert(scope, abi);
        }
        if executable
            && attributes.is_empty()
            && blocks.is_empty()
            && !graph.has_weak_source_symbols()
        {
            return Ok(result);
        }
        let mut ordered = Vec::new();
        for (index, definition) in graph.definitions.locals() {
            use super::super::Kind;
            let def = DefId::new(index);
            if !executable
                && definition.kind == Kind::Module
                && definition.site.is_some()
                && let Some(scope) = definition.members
                && scope != ROOT_SCOPE
            {
                result.modules.insert(scope, def);
            }
            let Some(site) = definition.site else {
                continue;
            };
            if !matches!(definition.kind, Kind::Function | Kind::Static) {
                continue;
            }
            let foreign = blocks.get(&definition.scope).copied();
            let names = attributes.remove(&site).unwrap_or_default();
            let function = definition.kind == Kind::Function;
            if names.weak.external && (function || foreign.is_none()) {
                return Err(graph
                    .type_diagnostic(site, "extern_weak requires a foreign static declaration"));
            }
            if names.weak.definition {
                if foreign.is_some()
                    || !matches!(
                        item_kind(graph, site),
                        ItemKind::Function { body: Some(_), .. }
                            | ItemKind::Static { value: Some(_), .. }
                    )
                {
                    return Err(graph.type_diagnostic(site, "weak linkage requires a definition"));
                }
                result
                    .weak_definitions
                    .get_or_insert_with(Box::default)
                    .insert(def);
            }
            if names.exported() && foreign.is_some()
                || (names.exported() || names.std_internal_symbol)
                    && graph
                        .scope(definition.scope)
                        .flags
                        .has(super::super::ScopeFlags::ASSOCIATED)
            {
                return Err(graph.type_diagnostic(
                    site,
                    "linkage attribute does not match declaration ownership",
                ));
            }
            if names.panic_handler && (!function || result.panic_handler.replace(def).is_some()) {
                return Err(graph
                    .type_diagnostic(site, "panic_handler requires a unique function definition"));
            }
            let weak_symbol = graph.weak_source_symbol(def);
            if let Some(abi) = foreign {
                match item_kind(graph, site) {
                    ItemKind::Function { qualifiers, .. } => {
                        result.imports.insert(
                            def,
                            NativeImport {
                                unsafe_: !qualifiers.is_safe(),
                                abi,
                            },
                        );
                    }
                    ItemKind::Static { safe, .. } => {
                        result.static_imports.insert(
                            def,
                            StaticImport {
                                unsafe_: !safe,
                                weak: names.weak.external,
                            },
                        );
                    }
                    _ => unreachable!(),
                }
            } else if names.exported() || names.std_internal_symbol || weak_symbol.is_some() {
                if names.no_mangle || names.export_name.is_some() {
                    result.native_exports.push(def);
                }
                if function {
                    result.exports.push(def);
                } else {
                    result.static_exports.push(def);
                }
            } else {
                if names.weak.definition {
                    if function {
                        result.rust_exports.push(def);
                    } else {
                        result.static_exports.push(def);
                    }
                }
                continue;
            }
            let name = if names.panic_handler {
                Some("rust_begin_unwind".into())
            } else if let Some(symbol) = weak_symbol {
                Some(symbol.into())
            } else if foreign.is_some() {
                names.link_name
            } else {
                names.export_name
            };
            let name = name.unwrap_or_else(|| graph.names.get(definition.name).into());
            if executable && !graph.modules.no_main && name.as_ref() == "main" {
                return Err(graph.type_diagnostic(
                    site,
                    "exact symbol conflicts with the executable entry symbol",
                ));
            }
            result.names.insert(def, name);
            ordered.push(def);
        }
        result.group_exact_symbols(graph, &ordered)?;
        if !executable {
            result.discover_rust_exports(graph);
        }
        Ok(result)
    }

    fn group_exact_symbols(&mut self, graph: &Graph, ordered: &[DefId]) -> Result<()> {
        let mut symbols = HashMap::<&str, ExactSymbol>::default();
        let mut repeated = Vec::new();
        for &def in ordered {
            if self
                .static_imports
                .get(&def)
                .is_some_and(|import| import.weak)
            {
                // A weak static references the native symbol's address. It
                // has separate Rust storage from a direct import or export.
                continue;
            }
            let name = self.names[&def].as_ref();
            let defined =
                !self.imports.contains_key(&def) && !self.static_imports.contains_key(&def);
            let function = graph.def(def).kind == super::super::Kind::Function;
            let group = symbols.entry(name).or_insert(ExactSymbol {
                canonical: def,
                defined,
                function,
            });
            if group.canonical != def {
                let site = graph.def(def).source_site()?;
                if group.defined && defined {
                    return Err(graph.type_diagnostic(
                        site,
                        "multiple definitions export the same exact symbol",
                    ));
                }
                if group.function != function {
                    return Err(graph.type_diagnostic(
                        site,
                        "exact symbol has both function and static declarations",
                    ));
                }
                if defined {
                    repeated.push(group.canonical);
                    group.canonical = def;
                    group.defined = true;
                } else {
                    repeated.push(def);
                }
            }
        }
        for &def in &repeated {
            let canonical = symbols[self.names[&def].as_ref()].canonical;
            self.aliases.insert(def, canonical);
        }
        self.pending_alias_checks = repeated;
        Ok(())
    }

    pub(super) fn validate_aliases(
        &mut self,
        graph: &Graph,
        crate_data: &mut TypedCrate,
    ) -> Result<()> {
        let pending = std::mem::take(&mut self.pending_alias_checks);
        if pending.is_empty() {
            return Ok(());
        }
        let mut regions = regions::substitute::Substituter::default();
        // Normalization can intern erased types. Visit aliases in discovery
        // order so their type IDs are independent of hash iteration order.
        let mut mismatch = None;
        for def in pending {
            let canonical = self.aliases[&def];
            let a = crate_data.definitions[def.index()].ok_or(Missing("alias definition type"))?;
            let b = crate_data.definitions[canonical.index()]
                .ok_or(Missing("canonical definition type"))?;
            let types = &mut crate_data.types;
            let compatible = match (types.get(a), types.get(b)) {
                (Shape::Item(_, a, ..), Shape::Item(_, b, ..)) => {
                    let boundary = |types: &Types, signature| {
                        let Shape::Function {
                            parameters,
                            result,
                            abi,
                            variadic,
                            ..
                        } = types.get(signature)
                        else {
                            unreachable!()
                        };
                        (
                            parameters,
                            result,
                            if abi.uses_sysv() { Abi::C } else { abi },
                            variadic,
                        )
                    };
                    let (a_inputs, a_result, a_abi, a_variadic) = boundary(types, a);
                    let (b_inputs, b_result, b_abi, b_variadic) = boundary(types, b);
                    a_abi == b_abi
                        && a_variadic == b_variadic
                        && ((a_inputs, a_result) == (b_inputs, b_result)
                            || (a_abi == Abi::C
                                && self.imports.contains_key(&def)
                                && self.imports.contains_key(&canonical)
                                && same_c_operand(types, a_result, b_result)
                                && {
                                    let left = types.lists.get(a_inputs);
                                    let right = types.lists.get(b_inputs);
                                    left.len() == right.len()
                                        && left
                                            .iter()
                                            .zip(right)
                                            .all(|(&l, &r)| same_c_operand(types, l, r))
                                })
                            || regions.with_erased_callable_binders(|regions| {
                                let erase = |_, _| Region::Erased;
                                let a = regions.rewrite(types, a, 0, &erase);
                                let b = regions.rewrite(types, b, 0, &erase);
                                boundary(types, a) == boundary(types, b)
                            }))
                }
                _ => {
                    graph.mutable_static(def) == graph.mutable_static(canonical)
                        && (a == b
                            || regions.with_erased_callable_binders(|regions| {
                                let erase = |_, _| Region::Erased;
                                regions.rewrite(types, a, 0, &erase)
                                    == regions.rewrite(types, b, 0, &erase)
                            }))
                }
            };
            if !compatible {
                mismatch = Some(mismatch.map_or(def, |old| std::cmp::min(old, def)));
            }
        }
        if let Some(def) = mismatch {
            let message = "incompatible declarations of the same exact symbol";
            let site = graph
                .def(def)
                .site
                .or_else(|| graph.def(self.aliases[&def]).site);
            return Err(site.map_or_else(
                || Error::new(FileId::new(0), 0, message).into(),
                |site| graph.type_diagnostic(site, message),
            ));
        }
        Ok(())
    }

    pub(super) fn alias_weak_imports(&mut self, typed: &TypedCrate) {
        for symbol in ["rust_begin_unwind", "rust_eh_personality"] {
            let mut imported: Vec<_> = typed
                .imported_symbols
                .iter()
                .filter_map(|(&def, name)| {
                    (name.as_ref() == symbol && !typed.templates.contains_key(&def)).then_some(def)
                })
                .collect();
            if imported.is_empty() {
                continue;
            }
            imported.sort_unstable();
            let canonical = self
                .names
                .iter()
                .find_map(|(&def, name)| {
                    (name.as_ref() == symbol && !self.aliases.contains_key(&def)).then_some(def)
                })
                .unwrap_or(imported[0]);
            for def in imported.into_iter().filter(|&def| def != canonical) {
                self.aliases.insert(def, canonical);
                self.pending_alias_checks.push(def);
            }
        }
    }

    pub(super) fn validate_weak_statics(
        graph: &Graph,
        typed: &TypedCrate,
        layouts: &layout::Layouts,
    ) -> Result<()> {
        let invalid = typed.imported_statics.iter().filter_map(|(&def, info)| {
            if !info.weak {
                return None;
            }
            let ty = info.ty;
            let pointer = matches!(typed.types.get(ty), Shape::Pointer(_, pointee) if typed.types.thin_pointee(pointee));
            let nullable = layouts.nullable.get(&ty).is_some_and(|layout| {
                layout.carrier.invalid() == 0 && matches!(typed.types.get(layout.carrier.base), Shape::Function { .. })
            });
            let valid = (pointer || nullable) && layouts.get(ty).is_some_and(|layout| layout.size == 8 && layout.align() == 8);
            (!valid).then_some(def)
        }).min();
        if let Some(def) = invalid {
            let message = "extern_weak static requires a nullable pointer representation";
            return Err(graph.def(def).site.map_or_else(
                || Error::new(FileId::new(0), 0, message).into(),
                |site| graph.type_diagnostic(site, message),
            ));
        }
        Ok(())
    }

    pub(super) fn lowir_collision_sites(
        &self,
        graph: &Graph,
        prefix: Option<&str>,
    ) -> HashMap<DefId, ExpansionError> {
        self.names
            .iter()
            .filter_map(|(&def, name)| {
                let generated = prefix.map_or(name.as_ref(), |prefix| {
                    name.strip_prefix(prefix).unwrap_or("")
                });
                if !matches!(
                    name.as_ref(),
                    "abort" | "_Unwind_Resume" | "memcmp" | "memcpy" | "memmove" | "memset"
                ) && !generated.starts_with("rg.")
                    && !super::ir::lowir::owns_float_symbol(name)
                {
                    return None;
                }
                let message = "conflicting LowIR symbol declarations";
                let error = graph.def(def).site.map_or_else(
                    || Error::new(FileId::new(0), 0, message).into(),
                    |site| graph.type_diagnostic(site, message),
                );
                Some((def, error))
            })
            .collect()
    }

    fn discover_rust_exports(&mut self, graph: &Graph) {
        use super::super::Kind;
        let mut seen = HashSet::from_iter([ROOT_SCOPE]);
        let mut scopes = vec![ROOT_SCOPE];
        while let Some(scope) = scopes.pop() {
            let mut next = graph.scope(scope).first;
            while let Some(id) = next {
                let slot = &graph.slots[id.index()];
                next = slot.next;
                let Some(binding) = slot.binding.filter(|binding| {
                    slot.key.context == 0
                        && !binding.ambiguous
                        && binding.access == super::super::Access::PUBLIC
                }) else {
                    continue;
                };
                let def = graph.def(binding.def);
                match def.kind {
                    Kind::Module
                        if def.site.is_some()
                            && let Some(scope) = def.members
                            && seen.insert(scope) =>
                    {
                        scopes.push(scope);
                    }
                    Kind::Function
                        if def.site.is_some_and(|site| {
                            matches!(
                                item_kind(graph, site),
                                ItemKind::Function { body: Some(_), .. }
                            )
                        }) && (def.scope == ROOT_SCOPE
                            || self.modules.contains_key(&def.scope))
                            && !self.names.contains_key(&binding.def) =>
                    {
                        self.rust_exports.push(binding.def);
                    }
                    Kind::Static
                        if def.site.is_some() && !self.names.contains_key(&binding.def) =>
                    {
                        self.static_exports.push(binding.def);
                    }
                    _ => {}
                }
            }
        }
        self.static_exports.sort_unstable();
        self.static_exports.dedup();
        self.rust_exports.extend(
            graph
                .unwind_runtime_roots()
                .chain(
                    (!graph.source_options.unwind)
                        .then(|| graph.role(crate::names::source_bindings::Role::PanicBoundsCheck))
                        .flatten(),
                )
                .filter(|def| {
                    // Generated bodies in a consumer can call the source bounds
                    // handler even when the provider uses the abort profile.
                    !self.names.contains_key(def)
                        && graph.def(*def).site.is_some_and(|site| {
                            matches!(
                                item_kind(graph, site),
                                ItemKind::Function { body: Some(_), .. }
                            )
                        })
                }),
        );
        self.rust_exports.sort_unstable();
        self.rust_exports.dedup();
    }

    pub(super) fn entries(&self, main: Option<DefId>, typed: &TypedCrate) -> Result<Vec<DefId>> {
        let deferred = |def: &DefId| {
            typed
                .metadata_plan
                .as_ref()
                .is_some_and(|plan| plan.deferred_native.contains(def))
        };
        let mut entries: Vec<_> = main
            .filter(|_| self.executable)
            .into_iter()
            .chain(self.exports.iter().copied())
            .chain(
                self.rust_exports
                    .iter()
                    .copied()
                    .filter(|def| !typed.templates.contains_key(def) && !deferred(def)),
            )
            .collect();
        if let Some(plan) = &typed.metadata_plan {
            for &def in &plan.native {
                if !typed.templates.contains_key(&def)
                    && !deferred(&def)
                    && matches!(
                        typed.types.get(typed.definition_type(def)?),
                        Shape::Item(..)
                    )
                    && self.rust_exports.binary_search(&def).is_err()
                    && !self.names.contains_key(&def)
                {
                    entries.push(def);
                }
            }
        }
        Ok(entries)
    }

    pub(super) fn static_entries(
        &self,
        graph: &Graph,
        typed: &TypedCrate,
    ) -> std::borrow::Cow<'_, [DefId]> {
        // Metadata can expose a private static through a portable body.
        // Its initializer needs native dependencies before symbol emission.
        let mut extra = Self::planned_static_exports(graph, typed, &self.static_imports).peekable();
        if extra.peek().is_none() {
            return std::borrow::Cow::Borrowed(&self.static_exports);
        }
        let mut roots = self.static_exports.clone();
        roots.extend(extra);
        roots.sort_unstable();
        roots.dedup();
        std::borrow::Cow::Owned(roots)
    }

    fn planned_static_exports<'a>(
        graph: &'a Graph,
        typed: &'a TypedCrate,
        imports: &'a HashMap<DefId, StaticImport>,
    ) -> impl Iterator<Item = DefId> + 'a {
        typed.metadata_plan.iter().flat_map(|plan| {
            plan.native.iter().copied().filter(|def| {
                !plan.deferred_native.contains(def)
                    && graph.def(*def).kind == super::super::Kind::Static
                    && !imports.contains_key(def)
            })
        })
    }

    pub(super) fn include_rust_symbols(
        &mut self,
        graph: &Graph,
        identity: Option<&LibraryIdentity>,
        typed: &TypedCrate,
    ) {
        let Some(identity) = identity else { return };
        self.include_static_backing(graph, typed);
        let mut path = Vec::new();
        let prefix = identity.symbol_prefix();
        let portable_statics = graph.bootstrap_library() && graph.source_options.bodies.portable;
        let builtin_macros = if portable_statics {
            builtin_macro_count(graph)
        } else {
            0
        };
        let static_symbol = |def: DefId| {
            format!("{prefix}static${}", def.index() - builtin_macros).into_boxed_str()
        };
        for (tag, def) in self
            .rust_exports
            .iter()
            .map(|&def| ("f$", def))
            .chain(self.static_exports.iter().map(|&def| ("s$", def)))
        {
            if self.names.contains_key(&def)
                || typed
                    .metadata_plan
                    .as_ref()
                    .is_some_and(|plan| plan.deferred_native.contains(&def))
                || graph.role(crate::names::source_bindings::Role::AsyncDropInPlace) == Some(def)
            {
                continue;
            }
            let definition = graph.def(def);
            if portable_statics && definition.kind == super::super::Kind::Static {
                self.names.insert(def, static_symbol(def));
                continue;
            }
            if definition
                .site
                .is_some_and(|site| graph.item_binding_context(site) != 0)
                || definition.kind == super::super::Kind::Static
                    && definition.scope != ROOT_SCOPE
                    && !self.modules.contains_key(&definition.scope)
            {
                self.names
                    .insert(def, format!("{}d{}", identity.prefix(), def.index()).into());
                continue;
            }
            path.push(definition.name);
            let mut scope = definition.scope;
            while let Some(&module) = self.modules.get(&scope) {
                let definition = graph.def(module);
                path.push(definition.name);
                scope = definition.scope;
            }
            self.names
                .insert(def, path_symbol(graph, prefix, tag, path.drain(..).rev()));
        }
        if let Some(plan) = &typed.metadata_plan {
            self.name_portable_bodies(graph, identity, typed, plan, &mut path);
            for &def in &plan.native {
                if plan.deferred_native.contains(&def) {
                    continue;
                }
                self.names.entry(def).or_insert_with(|| {
                    if portable_statics && graph.def(def).kind == super::super::Kind::Static {
                        static_symbol(def)
                    } else {
                        format!("{}d{}", identity.prefix(), def.index()).into()
                    }
                });
            }
        }
    }

    fn include_static_backing(&mut self, graph: &Graph, typed: &TypedCrate) {
        let backing = if typed.metadata_plan.is_some() {
            Self::planned_static_exports(graph, typed, &self.static_imports).collect()
        } else if !self.static_exports.is_empty()
            && let Some(data) = &typed.data
        {
            constants::RuntimeConstants::static_backing(data, &self.static_exports)
        } else {
            return;
        };
        if !backing.is_empty() {
            self.static_exports.extend(backing);
            self.static_exports.sort_unstable();
            self.static_exports.dedup();
        }
    }

    fn name_portable_bodies(
        &mut self,
        graph: &Graph,
        identity: &LibraryIdentity,
        typed: &TypedCrate,
        plan: &metadata::ExportPlan,
        path: &mut Vec<super::super::NameId>,
    ) {
        let prefix = identity.symbol_prefix();
        let portable = graph.source_options.bodies.portable;
        if !portable && typed.traits.method_traits.is_empty() {
            return;
        }
        let builtin_macros = builtin_macro_count(graph);
        let separate_slots: Vec<_> = if portable || graph.source_provider() {
            crate::names::metadata::source_ordinals::separate_source_slots(graph).collect()
        } else {
            Vec::new()
        };
        for (body, function) in typed.functions.iter().enumerate() {
            let def = function.def;
            if self.names.contains_key(&def)
                || plan.deferred_native.contains(&def)
                || !plan.bodies.get(&def).is_some_and(|flavor| flavor.generic)
                || !portable && !typed.traits.method_traits.contains_key(&def)
            {
                continue;
            }
            let name = if plan
                .exports
                .private_module_value_binding(graph, def)
                .is_some()
                || !graph.has_source_sysroot()
                    && graph
                        .def(def)
                        .site
                        .is_some_and(|site| graph.item_binding_context(site) == 0)
                    && (graph.def(def).scope == ROOT_SCOPE
                        || self.modules.contains_key(&graph.def(def).scope))
            {
                let declaration = graph.def(def);
                path.push(declaration.name);
                let mut scope = declaration.scope;
                while let Some(&module) = self.modules.get(&scope) {
                    let declaration = graph.def(module);
                    path.push(declaration.name);
                    scope = declaration.scope;
                }
                path_symbol(graph, prefix, "f$", path.drain(..).rev())
            } else if let Some(&(trait_def, _)) = typed.traits.method_traits.get(&def) {
                path.push(graph.def(def).name);
                path.push(graph.def(trait_def).name);
                let mut scope = graph.def(trait_def).scope;
                while let Some(&module) = self.modules.get(&scope) {
                    let declaration = graph.def(module);
                    path.push(declaration.name);
                    scope = declaration.scope;
                }
                path_symbol(graph, prefix, "f$", path.drain(..).rev())
            } else {
                let declaration = store::declaration_number(def, &typed.generic_parameters)
                    - builtin_macros
                    - separate_slots.partition_point(|&slot| slot < def);
                format!("{prefix}b${body}$d${declaration}").into_boxed_str()
            };
            self.names.insert(def, name);
        }
    }
}

pub(super) fn builtin_macro_count(graph: &Graph) -> usize {
    graph
        .definitions
        .iter()
        .skip(1)
        .take_while(|def| def.kind == super::super::Kind::BuiltinMacro)
        .count()
}

fn path_symbol(
    graph: &Graph,
    prefix: &str,
    tag: &str,
    path: impl Iterator<Item = super::super::NameId>,
) -> Box<str> {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut name = String::from(prefix);
    name.push_str(tag);
    for part in path {
        let part = graph.names.get(part);
        name.push_str(&part.len().to_string());
        name.push('_');
        for byte in part.bytes() {
            name.push(char::from(HEX[usize::from(byte >> 4)]));
            name.push(char::from(HEX[usize::from(byte & 15)]));
        }
        name.push('$');
    }
    name.into_boxed_str()
}

fn item_kind(graph: &Graph, site: Site) -> &ItemKind {
    let file = graph.modules.file(site.file);
    let Syntax::Item(item, _) = file.arena.node(site.node).kind else {
        unreachable!();
    };
    &file.arena.items.records[item.0 as usize].kind
}

struct ExactSymbol {
    canonical: DefId,
    defined: bool,
    function: bool,
}

#[derive(Default)]
struct WeakLinkage {
    external: bool,
    definition: bool,
}

#[derive(Default)]
struct ExactAttributes {
    no_mangle: bool,
    std_internal_symbol: bool,
    panic_handler: bool,
    weak: WeakLinkage,
    export_name: Option<Box<str>>,
    link_name: Option<Box<str>>,
}

impl ExactAttributes {
    fn exported(&self) -> bool {
        self.no_mangle || self.panic_handler || self.export_name.is_some()
    }
}

fn exact_attributes(graph: &Graph) -> Result<HashMap<Site, ExactAttributes>> {
    use LinkageAttribute::{
        ExportName, LinkName, NativeLibrary, NoMangle, PanicHandler, StdInternalSymbol,
        SymbolLinkage,
    };
    let mut names = HashMap::<Site, ExactAttributes>::default();
    for (index, file) in graph.modules.files.iter().enumerate() {
        let file_id = FileId::new(index);
        for &(owner, attribute) in &file.configuration.body_attributes {
            let BodyAttributeKind::Linkage(kind, token) = attribute.kind else {
                continue;
            };
            if kind == NativeLibrary {
                continue;
            }
            if !file.configuration.is_active(owner) {
                continue;
            }
            let fail = |message| graph.project_type_diagnostic(file_id, attribute.offset, message);
            let unsafe_attribute = matches!(kind, NoMangle | ExportName);
            if attribute.unsafe_wrapped && !unsafe_attribute
                || !attribute.unsafe_wrapped
                    && unsafe_attribute
                    && graph.edition_at(file_id, attribute.offset) >= crate::edition::Edition::E2024
            {
                return Err(fail("invalid unsafe wrapper for linkage attribute"));
            }
            let Some(node) = file.unwrap(owner) else {
                continue;
            };
            let site = Site {
                file: file_id,
                node,
            };
            if kind == PanicHandler
                && !matches!(graph.item_kind_at(site), Some(ItemKind::Function { .. }))
            {
                return Err(fail("panic_handler requires a function definition"));
            }
            if !matches!(file.arena.node(node).kind, Syntax::Item(..))
                || !matches!(
                    item_kind(graph, site),
                    ItemKind::Function { .. } | ItemKind::Static { .. }
                )
            {
                continue;
            }
            let entry = names.entry(site).or_default();
            if kind == StdInternalSymbol
                && (!graph.requests_feature("rustc_attrs")
                    || !matches!(item_kind(graph, site), ItemKind::Function { .. }))
            {
                return Err(fail(
                    "rustc_std_internal_symbol requires a function and rustc_attrs",
                ));
            }
            if kind == StdInternalSymbol {
                entry.std_internal_symbol = true;
                continue;
            }
            if kind == NoMangle {
                entry.no_mangle = true;
                continue;
            }
            if kind == PanicHandler {
                if std::mem::replace(&mut entry.panic_handler, true) {
                    return Err(fail("duplicate panic_handler attribute"));
                }
                continue;
            }
            let Some(bytes) = token.and_then(|token| linkage_value(graph, site, token)) else {
                return Err(fail("linkage attribute requires a string literal"));
            };
            if kind == SymbolLinkage {
                match bytes.as_slice() {
                    b"extern_weak" if graph.requests_feature("linkage") => {
                        entry.weak.external = true;
                    }
                    b"weak" if graph.requests_feature("linkage") => entry.weak.definition = true,
                    _ => {
                        return Err(fail(
                            "the linkage attribute requires extern_weak or weak and the linkage feature",
                        ));
                    }
                }
                continue;
            }
            if bytes.is_empty() || bytes.contains(&0) {
                return Err(fail(
                    "external symbol spelling must be nonempty and NUL-free",
                ));
            }
            let name = String::from_utf8(bytes)
                .map_err(|_| Missing("valid UTF-8 in a decoded string literal"))?;
            let selected = if kind == LinkName {
                &mut entry.link_name
            } else {
                &mut entry.export_name
            };
            if selected.is_none() {
                *selected = Some(name.into_boxed_str());
            }
        }
    }
    Ok(names)
}

/// A symbol attribute's string: its written literal, or the literal that a
/// forwarded fragment or macro call in its value expanded to.
fn linkage_value(graph: &Graph, site: Site, token: u32) -> Option<Vec<u8>> {
    let file = graph.modules.file(site.file);
    if let Some(&root) = graph
        .expansion
        .as_ref()
        .and_then(|expansion| expansion.linkage_values.get(&(site, token)))
    {
        let Syntax::Literal(id) = file.arena.node(root).kind else {
            return None;
        };
        return file
            .arena
            .literals
            .with(&file.source, id, |literal| match literal {
                Literal::String(StringKind::Utf8, bytes) => Some(bytes.to_vec()),
                _ => None,
            });
    }
    let token = file.arena.forest.nodes[token as usize].lexed()?;
    match crate::literal::decode(&file.source, token).ok().flatten()? {
        Literal::String(StringKind::Utf8, bytes) => Some(bytes.into_owned()),
        _ => None,
    }
}

pub(super) fn callable_convention(graph: &Graph, site: Site, abi: Option<NodeId>) -> Option<Abi> {
    let Some(abi) = abi else { return Some(Abi::C) };
    let file = graph.modules.file(site.file);
    let Syntax::Literal(id) = file.arena.node(abi).kind else {
        return None;
    };
    file.arena.literals.with(&file.source, id, |literal| {
        let Literal::String(StringKind::Utf8, bytes) = literal else {
            return None;
        };
        match bytes.as_ref() {
            b"Rust" => Some(Abi::Rust),
            b"C" => Some(Abi::C),
            b"C-unwind" => Some(Abi::CUnwind),
            b"sysv64" => Some(Abi::SysV64),
            b"sysv64-unwind" => Some(Abi::SysV64Unwind),
            b"system" => Some(Abi::System),
            b"system-unwind" => Some(Abi::SystemUnwind),
            b"cdecl" => Some(Abi::Cdecl),
            b"cdecl-unwind" => Some(Abi::CdeclUnwind),
            b"win64" => Some(Abi::Win64),
            b"win64-unwind" => Some(Abi::Win64Unwind),
            b"efiapi" => Some(Abi::EfiApi),
            b"rust-call" => Some(Abi::RustCall),
            b"unadjusted" => Some(Abi::Unadjusted),
            b"custom" => Some(Abi::Custom),
            _ => None,
        }
    })
}

pub(super) fn rust_call_inputs(
    types: &Types,
    parameters: super::store::List,
) -> Option<(&[TypeId], &[TypeId])> {
    let (&last, prefix) = types.lists.get(parameters).split_last()?;
    let Shape::Tuple(fields) = types.get(last) else {
        return None;
    };
    Some((prefix, types.lists.get(fields)))
}

impl TypedCrate {
    pub(super) fn tracks_caller(&self, def: DefId) -> bool {
        self.caller_tracking
            .as_ref()
            .is_some_and(|tracked| tracked.contains(&def))
    }

    pub(super) fn set_caller_tracking(&mut self, def: DefId) {
        self.caller_tracking
            .get_or_insert_with(Box::default)
            .insert(def);
    }

    /// Record that `def`'s imported body wraps where this crate's arithmetic
    /// would be checked: its own crate wraps, and the function does not
    /// inherit the overflow checks of the crate instantiating it.
    pub(super) fn set_body_wraps(&mut self, def: DefId) {
        self.wrapping_bodies
            .get_or_insert_with(Box::default)
            .insert(def);
    }

    /// Whether this crate exports `def`'s body as wrapping: its arithmetic
    /// wraps and the function or closure does not inherit a dependent's
    /// checks.
    pub(super) fn exports_wrapping_body(&self, graph: &Graph, def: DefId) -> bool {
        graph.source_options.arithmetic == crate::names::Arithmetic::Wrapping
            && !self.inherit_overflow_checks.as_ref().is_some_and(|sites| {
                self.function_body(def)
                    .is_some_and(|function| sites.contains(&function.source))
            })
    }

    pub(super) fn inherit_caller_tracking(&mut self) {
        if let Some(tracked) = &mut self.caller_tracking {
            for method in &self.traits.methods {
                if method.declaration != method.selected && tracked.contains(&method.declaration) {
                    tracked.insert(method.selected);
                }
            }
        }
    }
}

impl Checker<'_> {
    pub(super) fn reserve_foreign_types(&mut self) -> Result<()> {
        if self.graph.foreign_types.is_empty() {
            return Ok(());
        }
        if !self.graph.requests_feature("extern_types") {
            let site = self.graph.def(self.graph.foreign_types[0]).source_site()?;
            return Err(self.error(
                site,
                "foreign type requires extern_types or exact token allowance",
            ));
        }
        for &def in &self.graph.foreign_types {
            self.typed.definitions[def.index()] =
                Some(self.typed.types.intern(Shape::Foreign(def)));
        }
        Ok(())
    }

    pub(super) fn check_panic_handler(
        &self,
        id: DefId,
        source: Site,
        signature: TypeId,
        qualifiers: &crate::syntax::items::FunctionQualifiers,
    ) -> Result<()> {
        use crate::names::source_bindings::Role;
        if self.library.and_then(|library| library.panic_handler) != Some(id)
            && self.graph.role(Role::PanicImpl) != Some(id)
        {
            return Ok(());
        }
        let types = &self.typed.types;
        let valid = match types.get(signature) {
            Shape::Function {
                abi: Abi::Rust,
                unsafe_: false,
                variadic: false,
                parameters,
                result: super::store::NEVER,
                ..
            } if !qualifiers.constant && !self.parameterized(id) => {
                matches!(types.lists.get(parameters), &[parameter]
                    if matches!(types.get(parameter), Shape::Reference(false, _, pointee)
                        if matches!(types.get(pointee), Shape::Aggregate(def, ..)
                            if self.graph.role(Role::PanicInfo) == Some(def))))
            }
            _ => false,
        };
        if valid {
            Ok(())
        } else {
            Err(self.error(
                source,
                "panic handler requires a Rust function of type fn(&PanicInfo<'_>) -> !",
            ))
        }
    }

    pub(super) fn check_caller_tracking(
        &mut self,
        def: DefId,
        site: Site,
        qualifiers: &crate::syntax::items::FunctionQualifiers,
        abi: Abi,
    ) -> Result<()> {
        let Some(&offset) = self
            .attributes
            .as_ref()
            .and_then(|attrs| attrs.caller_tracking.get(&site))
        else {
            return Ok(());
        };
        if abi != Abi::Rust
            || qualifiers.external()
                && callable_convention(self.graph, site, qualifiers.abi()) != Some(Abi::Rust)
        {
            return Err(self.graph.project_type_diagnostic(
                site.file,
                offset,
                "track_caller requires the Rust ABI",
            ));
        }
        self.typed.set_caller_tracking(def);
        Ok(())
    }

    pub(super) fn check_naked_declaration(
        &mut self,
        def: DefId,
        source: Site,
        item: &crate::syntax::items::Item,
        abi: Abi,
        method: bool,
    ) -> Result<()> {
        let naked = self
            .attributes
            .as_ref()
            .and_then(|attrs| attrs.naked.as_deref())
            .is_some_and(|sites| sites.contains(&source));
        if !naked {
            return if abi == Abi::Custom {
                Err(self.error(source, "a function with the custom ABI must be naked"))
            } else {
                Ok(())
            };
        }
        let ItemKind::Function {
            qualifiers,
            parameters,
            result,
            body: Some(root),
        } = &item.kind
        else {
            unreachable!("checked unsafe(naked) attribute");
        };
        if qualifiers.constant
            || qualifiers.asynchronous
            || method
            || self.children(source, item.generics).len() != 0
            || self
                .children(source, *parameters)
                .any(|param| self.variadic_parameter(param))
        {
            return Err(self.error(
                source,
                "naked assembly requires a non-generic free runtime function",
            ));
        }
        let convention = callable_convention(self.graph, source, qualifiers.abi());
        if !qualifiers.external() || !matches!(convention, Some(Abi::Custom | Abi::C)) {
            return Err(self.error(source, "naked assembly requires the C or custom ABI"));
        }
        if abi == Abi::Custom && (self.children(source, *parameters).len() != 0 || result.is_some())
        {
            return Err(self.error(
                source,
                "custom ABI naked functions require an empty signature",
            ));
        }
        let body = source.child(*root);
        let Syntax::Block(crate::syntax::BlockFlavor::Plain, statements, tail) = self.syntax(body)
        else {
            return Err(self.error(
                body,
                "naked function requires a single naked_asm invocation",
            ));
        };
        let mut parts = self
            .children(body, statements)
            .chain(tail.map(|tail| body.child(tail)))
            .filter_map(|part| self.graph.unwrapped(part));
        let only = parts
            .next()
            .filter(|_| parts.next().is_none())
            .ok_or_else(|| {
                self.error(
                    body,
                    "naked function requires a single naked_asm invocation",
                )
            })?;
        drop(parts);
        let only = match self.syntax(only) {
            Syntax::Statement(value, _) => only.child(value),
            _ => only,
        };
        let Some(only) = self
            .graph
            .unwrapped(only)
            .filter(|&site| matches!(self.syntax(site), Syntax::NakedAssembly(..)))
        else {
            return Err(self.error(
                only,
                "naked function requires a single naked_asm invocation",
            ));
        };
        self.typed
            .naked_assembly
            .get_or_insert_with(Box::default)
            .insert(def, only);
        Ok(())
    }

    pub(super) fn check_callable_abi(
        &self,
        source: Site,
        spelling: Option<NodeId>,
        abi: Abi,
    ) -> Result<()> {
        use crate::syntax::configuration::{ABI_RUST_CALL, ABI_UNADJUSTED};
        let (flag, diagnostic) = match abi {
            Abi::RustCall => (
                ABI_RUST_CALL,
                "rust-call ABI requires unboxed_closures or its actual macro allowance",
            ),
            Abi::Unadjusted => (
                ABI_UNADJUSTED,
                "unadjusted ABI requires abi_unadjusted or its actual macro allowance",
            ),
            Abi::Custom if self.graph.requests_feature("abi_custom") => return Ok(()),
            Abi::Custom => return Err(self.error(source, "custom ABI requires abi_custom")),
            _ => return Ok(()),
        };
        let site = spelling.map_or(source, |node| source.child(node));
        if self.features.callable_abis & flag == 0
            && !self
                .graph
                .expansion
                .as_ref()
                .ok_or(Missing("macro expansion state"))?
                .allows_callable_abi_at(site.file, self.span(site).start, flag)
        {
            return Err(self.error(site, diagnostic));
        }
        Ok(())
    }

    pub(super) fn check_foreign_declaration(
        &self,
        def: DefId,
        source: Site,
        item: &crate::syntax::items::Item,
        qualifiers: &crate::syntax::items::FunctionQualifiers,
    ) -> Result<()> {
        use crate::syntax::items::GenericKind;
        let foreign = self
            .library
            .is_some_and(|lib| lib.imports.contains_key(&def));
        if foreign && (qualifiers.constant || qualifiers.asynchronous || qualifiers.external()) {
            return Err(self.error(source, "invalid foreign function definition or qualifier"));
        }
        if !foreign && qualifiers.is_safe() {
            return Err(self.error(source, "safe qualifier requires a foreign declaration"));
        }
        let exported = self
            .library
            .is_some_and(|lib| lib.exports.binary_search(&def).is_ok());
        if (foreign || exported)
            && self
                .children(source, item.generics)
                .filter_map(|param| self.graph.unwrapped(param))
                .any(|param| {
                    let Syntax::Generic(index) = self.syntax(param) else {
                        return false;
                    };
                    !matches!(
                        self.graph.modules.file(param.file).arena.items.generics[index as usize]
                            .kind,
                        GenericKind::Lifetime
                    )
                })
        {
            return Err(self.error(
                source,
                if foreign {
                    "foreign functions cannot have type or const parameters"
                } else {
                    "generic function exports require a stable external argument identity"
                },
            ));
        }
        Ok(())
    }

    pub(super) fn variadic_parameter(&self, site: Site) -> bool {
        let syntax = self.syntax(site);
        match syntax {
            Syntax::Variadic => true,
            Syntax::Parameter(_, Some(ty)) => {
                matches!(self.syntax(site.child(ty)), Syntax::Variadic)
            }
            _ => syntax
                .field()
                .is_some_and(|(_, _, ty)| matches!(self.syntax(site.child(ty)), Syntax::Variadic)),
        }
    }

    pub(super) fn check_variadic_signature(&self, site: Site, abi: Abi, body: bool) -> Result<()> {
        if !abi.permits_variadic() {
            return Err(self.error(site, "variadic signatures require the C calling convention"));
        }
        if body {
            return Err(self.error(
                site,
                "variadic definition requires its actual language feature request",
            ));
        }
        Ok(())
    }
}
