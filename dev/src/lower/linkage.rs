//! One symbol selector separates canonical Rust identity from explicit foreign spelling.
use crate::{
    resolve::model::DefId,
    sema::foreign::Function,
    support::linkage::{Naming, SymbolNames},
    types::{Kind, Store, TypeId, callable::Convention, instance::Instance},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Identity {
    Callable(Instance),
    Static(DefId),
}

/// Rust naming is supplied lazily by the compilation's linkage context.
/// Exact spellings never enter that callback or its crate-name encoding.
///
/// # Errors
/// Rejects missing exact-name pools, invalid local identities, spellings outside
/// the pinned `LowIR` symbol vocabulary, and Rust-name provider failures.
pub fn select(
    names: Option<&SymbolNames>,
    naming: Naming,
    identity: Identity,
    rust_name: impl FnOnce(Identity) -> Result<String, &'static str>,
) -> Result<String, &'static str> {
    let Naming::Exact(id) = naming else {
        return rust_name(identity);
    };
    let spelling = names
        .and_then(|names| names.get(id))
        .ok_or("missing exact symbol spelling in its owning pool")?;
    if spelling.starts_with("llvm.") {
        return Err("LLVM intrinsic identity cannot use ordinary native linkage");
    }
    if !spelling
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'$'))
    {
        return Err("exact symbol spelling is outside the pinned LowIR vocabulary");
    }
    Ok(spelling.to_owned())
}

impl super::context::Context<'_> {
    // The panic runtime declares `__rust_abort` as diverging. Std defines the
    // same native symbol with a unit result and terminates the process in its
    // body. Use that definition's ABI; the call retains its own signature and
    // unreachable continuation. An external declaration still stands alone
    // when the export is absent.
    pub(super) fn runtime_abort_export(
        &self,
        import: Function,
    ) -> Result<Option<DefId>, &'static str> {
        let (Some(registry), Naming::Exact(name)) = (self.foreign, import.naming) else {
            return Ok(None);
        };
        let Some(spelling) = registry.names().get(name) else {
            return Ok(None);
        };
        if !spelling.ends_with("__rust_abort")
            || spelling != crate::support::linkage::internal_symbol("__rust_abort")?
            || !rust_nullary(self.types, import.signature, TypeId::NEVER)
        {
            return Ok(None);
        }
        let Some(owner) = registry.exporter(name) else {
            return Ok(None);
        };
        let compatible = registry
            .function(owner)
            .is_some_and(|export| rust_nullary(self.types, export.signature, TypeId::UNIT))
            && !self.constants.caller_tracking(owner)?;
        Ok(compatible.then_some(owner))
    }
    pub(super) fn internal_name(&self, legacy: String) -> Result<String, &'static str> {
        let name = if let Some(prefix) = self.crates.and_then(crate::sema::crates::Linkage::prefix)
        {
            format!("{prefix}internal${legacy}")
        } else {
            legacy
        };
        let Some(names) = self
            .foreign
            .map(crate::sema::foreign::Registry::names)
            .filter(|names| !names.is_empty())
        else {
            return Ok(name);
        };
        if !names.contains_exact(&name) {
            return Ok(name);
        }
        // This prefix is outside the ordinary generated spellings. Including
        // the full name also keeps fallback names for different owners distinct.
        for ordinal in 0..=names.len() {
            let renamed = format!("rg.internal.{ordinal}.{name}");
            if !names.contains_exact(&renamed) {
                return Ok(renamed);
            }
        }
        Err("internal LowIR symbol name space exhausted")
    }
    pub(super) fn rust_name(
        &self,
        identity: Identity,
        specialization: Option<usize>,
    ) -> Result<String, &'static str> {
        let definition = match identity {
            Identity::Callable(instance) => {
                let Some(crate::types::Kind::FunctionItem { item, .. }) =
                    self.types.kind(instance.ty())
                else {
                    return Err("invalid callable Rust symbol identity");
                };
                DefId(item.0)
            }
            Identity::Static(definition) => definition,
        };
        if let Some(base) = self
            .crates
            .and_then(|crates| crates.rust_symbol(definition))
        {
            return Ok(
                specialization.map_or_else(|| base.to_owned(), |index| format!("{base}.i{index}"))
            );
        }
        if self
            .foreign
            .and_then(|registry| registry.function(definition))
            .is_some_and(|function| function.linkage == crate::support::linkage::Linkage::Import)
            || self
                .foreign
                .is_some_and(|registry| registry.imports_global(definition))
        {
            return Err("Rust import is missing external symbol identity");
        }
        let legacy = specialization.map_or_else(
            || format!("rg.{}", definition.0),
            |index| format!("rg.{}.i{index}", definition.0),
        );
        self.internal_name(legacy)
    }
}

fn rust_nullary(types: &Store, signature: TypeId, expected_result: TypeId) -> bool {
    matches!(types.kind(signature), Some(Kind::Function {
        bound_regions: 0,
        convention: Convention::RUST,
        parameters,
        result,
        ..
    }) if result == expected_result && types.list(parameters).is_some_and(<[_]>::is_empty))
}
