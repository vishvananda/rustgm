use crate::fasthash::{HashMap, HashSet};
use crate::source::{Missing, output_index};

use crate::names::{DefId, ExpansionError, native_symbol::lowir_token};

use super::*;

type ExactDeclarations<'a> = HashMap<&'a str, (DefId, Option<SignatureId>)>;

pub(in crate::names::types::ir::lowir) struct VtableName<'a>(
    pub(in crate::names::types::ir::lowir) &'a Program,
    pub(in crate::names::types::ir::lowir) u32,
);

impl Display for VtableName<'_> {
    fn fmt(&self, out: &mut Formatter<'_>) -> fmt::Result {
        if let Some(name) = self.0.renamed(GeneratedSymbol::Vtable(self.1)) {
            return write!(out, "@{name}");
        }
        let prefix = self.0.prefix();
        let number = self.0.vtable_numbers[self.1 as usize];
        write!(out, "@{prefix}rg.vtable.{number}")
    }
}

impl Program {
    pub(super) fn renamed(&self, symbol: GeneratedSymbol) -> Option<&str> {
        self.renamed_symbols.as_ref()?.get(&symbol).map(Box::as_ref)
    }

    pub(in crate::names::types) fn reconcile_exact_symbols(
        &mut self,
        candidates: &mut HashMap<DefId, ExpansionError>,
    ) -> Result<(), ExpansionError> {
        if candidates.is_empty() {
            return Ok(());
        }
        let mut emitted =
            HashMap::with_capacity_and_hasher(candidates.len(), crate::fasthash::Build);
        for &(def, _) in self.named_globals.values() {
            if candidates.contains_key(&def) {
                emitted.insert(self.linkage_symbols[&def].as_ref(), (def, None));
            }
        }
        for procedure in &self.procedures {
            if let Symbol::Rust(def) = procedure.symbol
                && candidates.contains_key(&def)
            {
                emitted.insert(
                    self.linkage_symbols[&def].as_ref(),
                    (def, Some(procedure.signature)),
                );
            }
        }
        let mut duplicates = Vec::new();
        for (index, procedure) in self.procedures.iter().enumerate() {
            let name = match procedure.symbol {
                Symbol::Abort => "abort",
                Symbol::UnwindResume => "_Unwind_Resume",
                Symbol::Memory(op) => op.name(),
                Symbol::FloatRuntime(operation) => operation.symbol(),
                _ => continue,
            };
            if let Some((def, signature)) = emitted.remove(name) {
                let compatible = signature.is_some_and(|id| {
                    let existing = &self.signatures[id.index()];
                    let builtin = &self.signatures[procedure.signature.index()];
                    self.params(existing) == self.params(builtin)
                        && existing.never == builtin.never
                        && existing.result == builtin.result
                        && !existing.variadic
                });
                if !compatible {
                    return Err(candidates
                        .remove(&def)
                        .ok_or(Missing("symbol collision site"))?);
                }
                duplicates.push(index);
            }
        }
        self.renamed_symbols = self.disambiguate_generated(&emitted)?.map(Box::new);
        for index in duplicates.into_iter().rev() {
            // Shared body indexes refer to positions in this vector.
            self.procedures.remove(index);
            if let Some(bodies) = &mut self.shared_bodies {
                for body in bodies.values_mut() {
                    *body -= usize::from(*body > index);
                }
            }
        }
        Ok(())
    }

    fn disambiguate_generated(
        &self,
        exact: &ExactDeclarations<'_>,
    ) -> Result<Option<HashMap<GeneratedSymbol, Box<str>>>, Missing> {
        if exact.is_empty() {
            return Ok(None);
        }
        let procedures = self.procedures.iter().filter_map(|procedure| {
            let symbol = procedure.symbol;
            match symbol {
                Symbol::Rust(def) if self.native_procedure_name(def).is_some() => None,
                Symbol::Abort | Symbol::Memory(_) | Symbol::FloatRuntime(_) | Symbol::Entry => None,
                _ => Some(GeneratedSymbol::Procedure(symbol)),
            }
        });
        let data = (0..output_index(self.constants.len())?)
            .filter(|index| !self.named_globals.contains_key(index))
            .map(GeneratedSymbol::Data);
        let tables = (0..output_index(self.vtable_numbers.len())?).map(GeneratedSymbol::Vtable);
        let prefix = self.prefix();
        let mut spelling = String::new();
        let mut renamed = HashMap::default();
        for symbol in procedures.chain(data).chain(tables) {
            match symbol {
                GeneratedSymbol::Procedure(symbol) => {
                    write!(spelling, "{}", SymbolName(self, symbol))
                }
                GeneratedSymbol::Data(index) => write!(spelling, "{}", GlobalName(self, index)),
                GeneratedSymbol::Vtable(index) => write!(spelling, "{}", VtableName(self, index)),
            }
            .map_err(|_| Missing("generated symbol spelling"))?;
            if exact.contains_key(&spelling[1..]) {
                let stem = spelling[1..].strip_prefix(prefix).unwrap_or(&spelling[1..]);
                let name = available_name(
                    |name| exact.contains_key(name),
                    |ordinal| format!("{prefix}rg.internal.{ordinal}.{stem}"),
                )?;
                renamed.insert(symbol, name);
            }
            spelling.clear();
        }
        Ok((!renamed.is_empty()).then_some(renamed))
    }

    pub(in crate::names::types) fn select_object_spellings(&mut self) -> Result<(), Missing> {
        const HEX_PREFIX: &str = "rg.elf.";
        let portable = self.library_prefix.is_some()
            || self.linkage.has_dependency_metadata
            || self.weak_globals.is_some();
        let needs_alias =
            |name: &str| !lowir_token(name) || portable && name.starts_with(HEX_PREFIX);
        if !self.linkage_symbols.values().any(|name| needs_alias(name)) {
            return Ok(());
        }
        let mut aliases = Vec::new();
        if portable {
            for (&def, name) in &self.linkage_symbols {
                if needs_alias(name) {
                    // Joined units use a shared spelling for the same external symbol.
                    let mut alias = String::with_capacity(HEX_PREFIX.len() + name.len() * 2);
                    alias.push_str(HEX_PREFIX);
                    for byte in name.bytes() {
                        write!(alias, "{byte:02x}")
                            .map_err(|_| Missing("object symbol spelling"))?;
                    }
                    aliases.push((def, alias.into_boxed_str()));
                }
            }
        } else {
            let reserved: HashSet<_> = self.linkage_symbols.values().map(Box::as_ref).collect();
            for (index, procedure) in self.procedures.iter().enumerate() {
                if let Symbol::Rust(def) = procedure.symbol
                    && self.native_procedure_name(def).is_some_and(needs_alias)
                {
                    let alias = available_name(
                        |name| reserved.contains(name),
                        |ordinal| format!("rg.object.f.{index}.{ordinal}"),
                    )?;
                    aliases.push((def, alias));
                }
            }
            for (&index, &(def, _)) in &self.named_globals {
                if needs_alias(&self.linkage_symbols[&def]) {
                    let alias = available_name(
                        |name| reserved.contains(name),
                        |ordinal| format!("rg.object.g.{index}.{ordinal}"),
                    )?;
                    aliases.push((def, alias));
                }
            }
        }
        let mut objects = HashMap::with_capacity_and_hasher(aliases.len(), crate::fasthash::Build);
        for (def, alias) in aliases {
            let name = self
                .linkage_symbols
                .get_mut(&def)
                .ok_or(Missing("object linkage symbol"))?;
            objects.insert(def, std::mem::replace(name, alias));
        }
        self.object_symbols = Some(Box::new(objects));
        Ok(())
    }
}

fn available_name(
    occupied: impl Fn(&str) -> bool,
    candidate: impl Fn(u32) -> String,
) -> Result<Box<str>, Missing> {
    (0..=u32::MAX)
        .map(candidate)
        .find(|name| !occupied(name))
        .map(String::into_boxed_str)
        .ok_or(Missing("available generated symbol name"))
}

pub(super) fn write_object_spelling(out: &mut impl Write, name: &str) -> io::Result<()> {
    write!(out, " [object=\"")?;
    let mut remaining = name;
    while let Some(index) = remaining.find(['\\', '"', '\n', '\r', '\t']) {
        out.write_all(&remaining.as_bytes()[..index])?;
        out.write_all(match remaining.as_bytes()[index] {
            b'\\' => b"\\\\",
            b'"' => b"\\\"",
            b'\n' => b"\\n",
            b'\r' => b"\\r",
            b'\t' => b"\\t",
            _ => unreachable!(),
        })?;
        remaining = &remaining[index + 1..];
    }
    out.write_all(remaining.as_bytes())?;
    write!(out, "\"]")
}
