//! Fixed course target facts plus explicit, repeatable custom cfg options,
//! the session's and those of bring-up guest crates that have their own.
use crate::support::{
    hash::{HashMap, HashSet},
    runtime_checks::PanicStrategy,
};
use crate::{
    lex::{
        keyword,
        token::{LexError, Punctuation},
    },
    syntax::token_tree::{Forest, TreeRange, error},
};
use std::borrow::Cow;
mod predicates;
mod resource_limits;
pub use resource_limits::SourceContractLimits;

pub(crate) use crate::syntax::configuration::Evaluation;
pub use crate::syntax::configuration::{CfgGate, CfgUse};

const TARGET_VALUES: &[(&str, &str)] = &[
    ("target_abi", ""),
    ("target_arch", "x86_64"),
    ("target_endian", "little"),
    ("target_env", "gnu"),
    ("target_family", "unix"),
    ("target_feature", "fxsr"),
    ("target_feature", "sse"),
    ("target_feature", "sse2"),
    ("target_os", "linux"),
    ("target_pointer_width", "64"),
    ("target_vendor", "unknown"),
];

/// Borrow enabled CPU facts from the same fixed target owner used by cfg.
pub(crate) fn target_features() -> impl Iterator<Item = &'static str> {
    TARGET_VALUES
        .iter()
        .filter_map(|&(name, value)| (name == "target_feature").then_some(value))
}

#[derive(Default, Debug)]
pub struct Config {
    source_contract_limits: SourceContractLimits,
    edition: crate::support::edition::Edition,
    runtime_checks: crate::support::runtime_checks::RuntimeCheckConfig,
    lint_cap: crate::support::diagnostics::LintCap,
    flags: HashSet<String>,
    values: HashMap<String, HashSet<String>>,
    /// A procedural-macro crate: `cfg(proc_macro)` holds and its root declares
    /// the entries of a host executable.
    proc_macro: bool,
    /// Additional crate roots and their cfg options stay out of line, as does
    /// a crate scope's own environment.
    crates: Option<Box<GuestScopes>>,
}

#[derive(Default, Debug)]
struct GuestScopes {
    roots: Vec<crate::support::crates::Guest>,
    scopes: Vec<(String, Config)>,
    /// The procedural-macro crates the session names, in host order.
    procedural: Vec<super::procedural::Extern>,
    /// Environment variables declared for this scope's crate alone, as Cargo
    /// sets a build script's `rustc-env` and `OUT_DIR` for its own crate's
    /// compile. Only a few sysroot crates have any.
    variables: Vec<(String, String)>,
}

impl Config {
    /// Give the guest crate `name` cfg options of its own, as rustc
    /// gives each crate its own `--cfg` set: its source sees the fixed target
    /// facts and only the options added to the returned scope, never the
    /// session's. Every other setting is copied from the session as it stands,
    /// so the driver scopes crates once the session's settings are complete.
    pub fn crate_scope(&mut self, name: &str) -> &mut Self {
        let scope = Self {
            source_contract_limits: self.source_contract_limits,
            edition: self.edition,
            runtime_checks: self.runtime_checks,
            lint_cap: self.lint_cap,
            ..Self::default()
        };
        let crates = &mut self.crates.get_or_insert_with(Box::default).scopes;
        let index = crates
            .iter()
            .position(|(seen, _)| seen == name)
            .unwrap_or_else(|| {
                crates.push((name.to_owned(), scope));
                crates.len() - 1
            });
        &mut crates[index].1
    }
    /// Make this scope's crate a procedural-macro crate, as rustc's
    /// `--crate-type proc-macro` does: the compiler-controlled `proc_macro`
    /// cfg holds for it alone.
    pub const fn set_proc_macro(&mut self) {
        self.proc_macro = true;
    }
    #[must_use]
    pub const fn proc_macro(&self) -> bool {
        self.proc_macro
    }
    /// Declare `name` for this scope's crate; a later declaration replaces an
    /// earlier one, as a later `rustc-env` directive does.
    pub fn set_variable(&mut self, name: &str, value: &str) {
        let variables = &mut self.crates.get_or_insert_with(Box::default).variables;
        if let Some(seen) = variables.iter_mut().find(|(seen, _)| seen == name) {
            value.clone_into(&mut seen.1);
        } else {
            variables.push((name.to_owned(), value.to_owned()));
        }
    }
    /// A variable declared for this scope's crate. `env!` reads it before the
    /// session's environment.
    #[must_use]
    pub fn variable(&self, name: &str) -> Option<&str> {
        self.crates
            .as_deref()?
            .variables
            .iter()
            .find(|(seen, _)| seen == name)
            .map(|(_, value)| value.as_str())
    }
    /// Name the procedural-macro crates whose hosts the driver runs, in the
    /// order its transport indexes them.
    pub fn set_procedural_crates(&mut self, crates: Vec<super::procedural::Extern>) {
        self.crates.get_or_insert_with(Box::default).procedural = crates;
    }
    #[must_use]
    pub fn procedural_crates(&self) -> &[super::procedural::Extern] {
        self.crates
            .as_deref()
            .map_or(&[], |crates| crates.procedural.as_slice())
    }
    /// Supply the additional crate roots in the session's dependency order.
    pub fn set_guest_crates(&mut self, guests: Vec<crate::support::crates::Guest>) {
        self.crates.get_or_insert_with(Box::default).roots = guests;
    }

    pub(crate) fn guest_crates(&self) -> &[crate::support::crates::Guest] {
        self.crates.as_deref().map_or(&[], |crates| &crates.roots)
    }

    /// The cfg scope and configuration of one crate of this session: a guest
    /// crate with options of its own has its scope, numbered from one; every
    /// other crate shares the session's, scope zero.
    #[must_use]
    pub fn for_crate(&self, guest: Option<&str>) -> (usize, &Self) {
        let scoped = guest
            .zip(self.crates.as_deref())
            .and_then(|(name, crates)| {
                crates
                    .scopes
                    .iter()
                    .zip(1..)
                    .find(|((seen, _), _)| seen == name)
            });
        scoped.map_or((0, self), |((_, scope), index)| (index, scope))
    }
    #[must_use]
    pub const fn source_contract_limits(&self) -> SourceContractLimits {
        self.source_contract_limits
    }
    /// Fix contract resource policy before loading this compilation's source.
    pub fn set_source_contract_limits(&mut self, limits: SourceContractLimits) {
        self.source_contract_limits = limits;
    }

    #[must_use]
    pub const fn lint_cap(&self) -> crate::support::diagnostics::LintCap {
        self.lint_cap
    }
    /// Select diagnostic policy before loading this compilation's source.
    pub fn set_lint_cap(&mut self, cap: crate::support::diagnostics::LintCap) {
        self.lint_cap = cap;
    }
    /// Select the physical source edition; this does not enable a driver profile.
    #[must_use]
    pub fn in_edition(edition: crate::support::edition::Edition) -> Self {
        Self {
            edition,
            ..Self::default()
        }
    }

    #[must_use]
    pub const fn edition(&self) -> crate::support::edition::Edition {
        self.edition
    }

    /// Select source-token semantics without resetting cfg or runtime inputs.
    /// Source publication profiles retain their own independent edition checks.
    pub fn set_edition(&mut self, edition: crate::support::edition::Edition) {
        self.edition = edition;
    }

    #[must_use]
    pub const fn panic_strategy(&self) -> PanicStrategy {
        self.runtime_checks.panic_strategy()
    }

    /// Select the panic strategy before loading the crate and its guests.
    pub const fn set_panic_strategy(&mut self, strategy: PanicStrategy) {
        self.runtime_checks = self.runtime_checks.with_panic_strategy(strategy);
    }

    #[must_use]
    pub const fn runtime_checks(&self) -> crate::support::runtime_checks::RuntimeCheckConfig {
        self.runtime_checks
    }

    /// Set an explicit compilation input before loading immutable source packages.
    pub fn set_runtime_checks(
        &mut self,
        config: crate::support::runtime_checks::RuntimeCheckConfig,
    ) {
        self.runtime_checks = config.with_panic_strategy(self.panic_strategy());
    }

    #[must_use]
    pub fn contains(&self, name: &str, value: Option<&str>) -> bool {
        let Some(value) = value else {
            return if name == "ub_checks" {
                self.runtime_checks.ub_checks()
            } else if name == "proc_macro" {
                self.proc_macro
            } else {
                matches!(
                    name,
                    "unix"
                        | "target_has_atomic"
                        | "target_has_atomic_load_store"
                        | "target_thread_local"
                ) || self.flags.contains(name)
            };
        };
        if name == "panic" {
            return value == self.panic_strategy().name();
        }
        TARGET_VALUES.contains(&(name, value))
            || (matches!(
                name,
                "target_has_atomic"
                    | "target_has_atomic_primitive_alignment"
                    | "target_has_atomic_load_store"
            ) && matches!(value, "8" | "16" | "32" | "64" | "ptr"))
            || self
                .values
                .get(name)
                .is_some_and(|values| values.contains(value))
    }

    /// Add one --cfg setting. Built-in target/profile facts cannot be replaced.
    ///
    /// # Errors
    /// Rejects non-option syntax, malformed strings and compiler-controlled keys.
    pub fn add(&mut self, setting: &str) -> Result<(), LexError> {
        let forest = Forest::parse(setting)?;
        let range = forest.roots();
        let name = forest
            .name(setting, 0)
            .ok_or_else(|| error(0, "expected cfg option name"))?;
        if !forest
            .token(0)
            .is_some_and(|token| keyword::identifier_in(token.kind, name, self.edition))
        {
            return Err(error(0, "expected cfg option identifier"));
        }
        if name.starts_with("target_")
            || CfgGate::named(name) == Some(CfgGate::SanitizerCfi)
            || matches!(
                name,
                "unix" | "windows" | "panic" | "debug_assertions" | "ub_checks" | "proc_macro"
            )
        {
            return Err(error(0, "compiler-controlled cfg option"));
        }
        if range.end == 1 {
            self.flags.insert(name.to_owned());
        } else if range.end == 3 && forest.punctuation(1, Punctuation::Equal) {
            self.values
                .entry(name.to_owned())
                .or_default()
                .insert(string(&forest, setting, 2)?.into_owned());
        } else {
            return Err(error(0, "expected cfg name or name = string"));
        }
        Ok(())
    }
}

pub(super) fn string<'source>(
    forest: &Forest,
    source: &'source str,
    index: u32,
) -> Result<Cow<'source, str>, LexError> {
    crate::syntax::configuration::string(forest, source, index)
}

/// Validate every operand, even when its truth value cannot change the result.
/// Depth is explicitly bounded; token tree nesting itself is iterative.
///
/// # Errors
/// Rejects malformed predicates and nesting beyond 128 levels.
pub fn predicate(
    forest: &Forest,
    source: &str,
    range: TreeRange,
    config: &Config,
) -> Result<bool, LexError> {
    predicate_with_inputs(forest, source, range, config, &config.edition())
}

/// Evaluate demanded cfg syntax in its original token edition.
/// # Errors
/// Rejects malformed predicates and missing demanded provenance.
pub fn predicate_with_inputs(
    forest: &Forest,
    source: &str,
    range: TreeRange,
    config: &Config,
    inputs: &dyn crate::syntax::interpolation::Inputs,
) -> Result<bool, LexError> {
    predicate_checked(forest, source, range, config, inputs).map(|answer| answer.value)
}

pub(crate) fn comma_item(forest: &Forest, range: TreeRange) -> (TreeRange, u32) {
    let mut end = range.start;
    while end < range.end && !forest.punctuation(end, Punctuation::Comma) {
        end = forest.after(end);
    }
    (
        TreeRange {
            start: range.start,
            end,
        },
        if end < range.end { end + 1 } else { end },
    )
}

/// Keep demanded feature uses from the same typed predicate walk.
pub(crate) fn predicate_checked(
    forest: &Forest,
    source: &str,
    range: TreeRange,
    config: &Config,
    inputs: &dyn crate::syntax::interpolation::Inputs,
) -> Result<Evaluation, LexError> {
    predicates::evaluate(forest, source, range, config, inputs, 0)
}
