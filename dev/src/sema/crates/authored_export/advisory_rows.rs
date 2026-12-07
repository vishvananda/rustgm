//! One actual selected-header collector owns source advisory completion.
use super::{Declarations, Report, Stage, collected_provider::CollectedScope, s};
use crate::{
    resolve::{
        model::{DefId, DefKind, Namespace},
        package::Error,
        unit::NodeKey,
    },
    sema::header_attributes::{ContractKnowledge, HeaderAttributeView},
    syntax::{ast::Kind, item::ItemKind},
};

#[derive(Clone, Copy)]
enum Collection {
    Headers,
    FormalScopes,
    ProvidedContracts,
}

impl Stage {
    pub(crate) fn collect_header_columns(
        &mut self,
        report: &Report,
        facts: &Declarations,
    ) -> Result<s::HeaderAttributeColumns, Error> {
        self.collect_header_columns_checked(report, facts, |_, _| Ok(()))
    }
    pub(crate) fn collect_header_columns_checked(
        &mut self,
        report: &Report,
        facts: &Declarations,
        mut check: impl FnMut(&mut Stage, NodeKey) -> Result<(), Error>,
    ) -> Result<s::HeaderAttributeColumns, Error> {
        self.collect_columns(report, facts, Collection::Headers, |stage, _, source| {
            check(stage, source)
        })
    }
    pub(super) fn collect_formal_columns(
        &mut self,
        report: &Report,
        facts: &Declarations,
        check: impl FnMut(&mut Stage, DefId, NodeKey) -> Result<(), Error>,
    ) -> Result<s::HeaderAttributeColumns, Error> {
        self.collect_columns(report, facts, Collection::FormalScopes, check)
    }
    pub(super) fn collect_provided_columns(
        &mut self,
        report: &Report,
        facts: &Declarations,
        check: impl FnMut(&mut Stage, DefId, NodeKey) -> Result<(), Error>,
    ) -> Result<s::HeaderAttributeColumns, Error> {
        self.collect_columns(report, facts, Collection::ProvidedContracts, check)
    }
    fn collect_columns(
        &mut self,
        report: &Report,
        facts: &Declarations,
        mode: Collection,
        mut check: impl FnMut(&mut Stage, DefId, NodeKey) -> Result<(), Error>,
    ) -> Result<s::HeaderAttributeColumns, Error> {
        self.require_attribute_context(report, facts)?;
        crate::sema::compiler_items::pointee::require_transport(
            report,
            facts,
            self.declaration_policies(),
        )?;
        crate::sema::compiler_items::discriminant::require_transport(
            report,
            facts,
            self.declaration_policies(),
        )?;
        let count = self.rows.declarations.len();
        self.reserve(
            count.saturating_mul(size_of::<Option<s::HeaderContract>>())
                + size_of::<s::HeaderAttributeColumns>(),
        )
        .map_err(Error::unlocated)?;
        let mut completed: Vec<Option<s::HeaderContract>> = (0..count).map(|_| None).collect();
        let mut optimizations = 0;
        for index in 0..self.definitions.len() {
            self.charge(1).map_err(Error::unlocated)?;
            if let Some(contract) = self.generated_header_contract(report, facts, index)? {
                let row = contract.declaration.0 as usize;
                completed[row] = Some(contract);
                continue;
            }
            let selected = match mode {
                Collection::Headers => self
                    .selected_header(report, facts, index)?
                    .map(|(definition, source)| CollectedScope::header_source(definition, source)),
                Collection::FormalScopes | Collection::ProvidedContracts => {
                    self.collected_scope(report, facts, index)?
                }
            };
            let Some(selected) = selected else {
                continue;
            };
            let definition = selected.definition();
            let declaration = selected.source();
            if matches!(mode, Collection::ProvidedContracts) {
                require_defaultness_transport(report, declaration)?;
            }
            check(self, definition, declaration)?;
            if !selected.header() {
                continue;
            }
            let policy = if matches!(mode, Collection::ProvidedContracts) {
                None
            } else {
                publication_method_policy(report, declaration, self.declaration_policies())?
            };
            let row = self.definitions[index]
                .ok_or_else(|| Error::unlocated("selected attribute declaration disappeared"))?;
            let contract = self.complete_header_contract(report, facts, &selected, row, policy)?;
            optimizations += usize::from(contract.optimization.is_some());
            if completed[row.0 as usize].replace(contract).is_some() {
                return Err(Error::at(
                    declaration.file,
                    0,
                    "source header contract emitted twice",
                ));
            }
        }
        if self.declaration_policies()
            && optimizations != facts.named_optimization_count().map_err(Error::unlocated)?
        {
            return Err(Error::unlocated(
                "checked optimization intent has no exported function header",
            ));
        }
        self.finish_columns(completed)
    }

    fn generated_header_contract(
        &mut self,
        report: &Report,
        facts: &Declarations,
        index: usize,
    ) -> Result<Option<s::HeaderContract>, Error> {
        let Some(declaration) = self.definitions[index] else {
            return Ok(None);
        };
        let actual = &report.resolution.definitions[index];
        if !self.generated_bodies()
            || !matches!(actual.kind, DefKind::AsyncBlock | DefKind::GeneratorBlock)
        {
            return Ok(None);
        }
        let owner = DefId(
            u32::try_from(index)
                .map_err(|_| Error::unlocated("source definition index overflow"))?,
        );
        let source = actual
            .node
            .ok_or_else(|| Error::unlocated("source async block has no defining expression"))?;
        let generated = if actual.kind == DefKind::AsyncBlock {
            facts
                .authored_async_block_constructor(owner)
                .map_err(Error::unlocated)?
        } else {
            facts.generator_block(source).is_some_and(|block| {
                block.body.owner == owner && block.body.origin == source.into()
            })
        };
        if !generated {
            return Err(Error::unlocated(
                "source resumable body lacks its actual generated constructor",
            ));
        }
        // A generated constructor has no written callable-header attributes.
        Ok(Some(s::HeaderContract {
            declaration,
            declaration_site: self.site(declaration, source).map_err(Error::unlocated)?,
            must_use: None,
            inline: None,
            advisories: s::AdvisoryFlags::default(),
            caller_tracking: false,
            format_panic: false,
            promotable: None,
            callable: None,
            optimization: None,
        }))
    }

    fn complete_header_contract(
        &mut self,
        report: &Report,
        facts: &Declarations,
        selected: &CollectedScope,
        row: super::DeclarationRef,
        policy: Option<crate::syntax::gate_sites::Kind>,
    ) -> Result<s::HeaderContract, Error> {
        let definition = selected.definition();
        let declaration = selected.source();
        let (pointer_lint_marker, legacy_const_positions) = facts.publication_source_advisories(
            report,
            definition,
            self.body_nodes(),
            self.declaration_policies(),
        )?;
        let view = facts.profiled_publication_header_contracts(
            report,
            definition,
            self.declaration_policies(),
        )?;
        if view
            .origin
            .source()
            .is_none_or(|source| source.declaration != declaration)
        {
            return Err(Error::at(
                declaration.file,
                0,
                "source contract completion belongs to another actual header",
            ));
        }
        let mut contract = self.header_contract(row, view)?;
        if self.body_nodes() {
            self.callable_advisories(
                report,
                facts,
                definition,
                pointer_lint_marker,
                &mut contract,
            )?;
        }
        if !legacy_const_positions.is_empty() {
            self.charge(legacy_const_positions.len())
                .map_err(Error::unlocated)?;
            self.reserve(
                legacy_const_positions
                    .len()
                    .saturating_mul(size_of::<u32>()),
            )
            .map_err(Error::unlocated)?;
            self.callable_attributes(&mut contract)?
                .legacy_const_positions = legacy_const_positions
                .iter()
                .map(|&position| {
                    u32::try_from(position)
                        .map_err(|_| Error::unlocated("legacy const argument position overflow"))
                })
                .collect::<Result<_, _>>()?;
        }
        contract.advisories = contract
            .advisories
            .with_final_trait_method(policy == Some(crate::syntax::gate_sites::Kind::FinalFunction))
            .with_default_impl_method(policy == Some(crate::syntax::gate_sites::Kind::Function));
        Ok(contract)
    }

    fn finish_columns(
        &mut self,
        mut completed: Vec<Option<s::HeaderContract>>,
    ) -> Result<s::HeaderAttributeColumns, Error> {
        self.reserve(
            self.rows
                .functions
                .len()
                .saturating_add(self.rows.traits.len())
                .saturating_mul(4 * size_of::<s::HeaderContract>()),
        )
        .map_err(Error::unlocated)?;
        let take = |declaration: crate::support::crates::owner_catalog::DeclarationRef,
                    completed: &mut Vec<Option<s::HeaderContract>>| {
            completed
                .get_mut(declaration.0 as usize)
                .and_then(Option::take)
                .ok_or_else(|| {
                    Error::unlocated("source header lacks positive attribute completion")
                })
        };
        let functions = self
            .rows
            .functions
            .iter()
            .map(|header| take(header.declaration, &mut completed))
            .collect::<Result<_, _>>()?;
        let traits = self
            .rows
            .traits
            .iter()
            .map(|header| take(header.declaration, &mut completed))
            .collect::<Result<_, _>>()?;
        if completed.iter().any(Option::is_some) {
            return Err(Error::unlocated(
                "source attribute completion has no admitted header",
            ));
        }
        Ok(s::HeaderAttributeColumns { functions, traits })
    }
    pub(super) fn header_contract(
        &mut self,
        declaration: crate::support::crates::owner_catalog::DeclarationRef,
        view: HeaderAttributeView<'_>,
    ) -> Result<s::HeaderContract, Error> {
        let source = view
            .origin
            .source()
            .ok_or_else(|| Error::unlocated("source contract completion lost its local origin"))?;
        let declaration_site = self
            .site(declaration, source.declaration)
            .map_err(Error::unlocated)?;
        let must_use = match view.must_use {
            ContractKnowledge::Unknown => {
                return Err(Error::at(
                    source.owner.file,
                    source.span.start,
                    "source must_use contract producer is incomplete",
                ));
            }
            ContractKnowledge::KnownAbsent => None,
            ContractKnowledge::KnownPresent(value) => {
                let owner = value
                    .origin
                    .source()
                    .ok_or_else(|| Error::unlocated("source must_use origin is imported"))?;
                if value
                    .reason
                    .is_some_and(|reason| reason.len() > s::MAX_REASON_BYTES)
                {
                    return Err(Error::at(
                        owner.owner.file,
                        owner.span.start,
                        "source must_use reason exceeds transport profile limit",
                    ));
                }
                self.reserve(value.reason.map_or(0, str::len))
                    .map_err(Error::unlocated)?;
                self.charge(value.reason.map_or(1, str::len))
                    .map_err(Error::unlocated)?;
                Some(s::MustUseContract {
                    owner_site: self
                        .site(declaration, owner.owner)
                        .map_err(Error::unlocated)?,
                    reason: value.reason.map(str::to_owned),
                })
            }
        };
        let inline = match view.inline {
            ContractKnowledge::Unknown => {
                return Err(Error::at(
                    source.owner.file,
                    source.span.start,
                    "source inline contract producer is incomplete",
                ));
            }
            ContractKnowledge::KnownAbsent => None,
            ContractKnowledge::KnownPresent(value) => {
                let owner = value
                    .origin
                    .source()
                    .ok_or_else(|| Error::unlocated("source inline origin is imported"))?;
                Some(s::InlineContract {
                    owner_site: self
                        .site(declaration, owner.owner)
                        .map_err(Error::unlocated)?,
                    hint: match value.hint {
                        crate::sema::inlining::Hint::Hint => s::InlineHint::Hint,
                        crate::sema::inlining::Hint::Always => s::InlineHint::Always,
                        crate::sema::inlining::Hint::Never => s::InlineHint::Never,
                    },
                    applicability: value.applicability,
                })
            }
        };
        Ok(s::HeaderContract {
            declaration,
            declaration_site,
            must_use,
            inline,
            advisories: s::AdvisoryFlags::default(),
            caller_tracking: false,
            format_panic: false,
            promotable: None,
            callable: None,
            optimization: if self.declaration_policies() {
                match view.optimization {
                    ContractKnowledge::KnownPresent(preference) => Some(preference),
                    ContractKnowledge::KnownAbsent | ContractKnowledge::Unknown => None,
                }
            } else {
                None
            },
        })
    }
}

impl Stage {
    pub(crate) fn require_attribute_context(
        &self,
        report: &Report,
        facts: &Declarations,
    ) -> Result<(), Error> {
        if self.bootstrap_bindings() {
            super::require_bootstrap_bindings(report, facts).map_err(Error::unlocated)?;
        } else {
            let provider = report.package.source_core().ok_or_else(|| {
                Error::unlocated(
                    "source attribute publication requires its actual own-provider report",
                )
            })?;
            if provider.current != provider.provider {
                return Err(Error::unlocated(
                    "source attribute publication belongs to another provider",
                ));
            }
            facts
                .source_bindings
                .as_deref()
                .ok_or_else(|| {
                    Error::unlocated(
                        "source attribute publication lacks its actual provider catalog",
                    )
                })?
                .require_provider_report(report)
                .map_err(Error::unlocated)?;
        }
        if self.definitions.len() != report.resolution.definitions.len() {
            return Err(Error::unlocated(
                "source attribute stage belongs to another declaration arena",
            ));
        }
        Ok(())
    }
    pub(crate) fn selected_header(
        &self,
        report: &Report,
        facts: &Declarations,
        index: usize,
    ) -> Result<Option<(DefId, NodeKey)>, Error> {
        let Some(row) = self.definitions[index] else {
            return Ok(None);
        };
        let actual = &report.resolution.definitions[index];
        let expected = match actual.kind {
            DefKind::Function => s::DefinitionKind::Function,
            DefKind::Trait => s::DefinitionKind::Trait,
            _ => return Ok(None),
        };
        let definition = DefId(
            u32::try_from(index)
                .map_err(|_| Error::unlocated("source attribute definition index overflow"))?,
        );
        let declaration = actual.node.ok_or_else(|| {
            Error::unlocated("source attribute publication cannot infer imported contract absence")
        })?;
        let staged = self
            .rows
            .declarations
            .get(row.0 as usize)
            .ok_or_else(|| Error::unlocated("source attribute declaration row is missing"))?;
        let namespace = if actual.kind == DefKind::Function {
            Namespace::Value
        } else {
            Namespace::Type
        };
        if staged.definition.kind != expected
            || staged.name.as_deref() != Some(report.package.names.get(actual.name))
            || actual.namespace != namespace
        {
            return Err(Error::at(
                declaration.file,
                0,
                "source attribute header differs from its staged declaration",
            ));
        }
        source_header(report, facts, definition, declaration, actual.kind)?;
        if actual.kind == DefKind::Function && facts.checked_caller_tracking(report, definition)? {
            if !self.body_nodes() {
                return Err(Error::at(
                    declaration.file,
                    0,
                    "source caller tracking policy transport is not implemented",
                ));
            }
            // A tracked trait method makes every implementation tracked; version
            // thirteen fences trait members, while version fourteen transports them.
            if !self.declaration_policies()
                && facts
                    .associated
                    .owner(definition)
                    .and_then(|owner| facts.associated.get(owner))
                    .is_some_and(|owner| {
                        !matches!(
                            owner.kind,
                            crate::sema::associated::OwnerKind::Impl {
                                trait_type: None,
                                ..
                            }
                        )
                    })
            {
                return Err(Error::at(
                    declaration.file,
                    0,
                    "source trait member caller tracking requires its trait implementation transport",
                ));
            }
        }
        Ok(Some((definition, declaration)))
    }
    /// Version thirteen: the written cold advisory and caller ABI policy of a
    /// function row, from the completed current source header.
    fn callable_advisories(
        &mut self,
        report: &Report,
        facts: &Declarations,
        definition: DefId,
        pointer_lint_marker: bool,
        contract: &mut s::HeaderContract,
    ) -> Result<(), Error> {
        if report.resolution.definitions[definition.0 as usize].kind != DefKind::Function {
            return Ok(());
        }
        self.charge(2).map_err(Error::unlocated)?;
        let cold = match facts.cold_advisory(report, definition)? {
            ContractKnowledge::Unknown => {
                return Err(Error::unlocated(
                    "source cold advisory producer is incomplete",
                ));
            }
            ContractKnowledge::KnownAbsent => false,
            ContractKnowledge::KnownPresent(()) => true,
        };
        contract.advisories = s::AdvisoryFlags::new(cold, pointer_lint_marker);
        contract.caller_tracking = facts.checked_caller_tracking(report, definition)?;
        if self.declaration_policies()
            && let ContractKnowledge::KnownPresent(origin) =
                facts.promotable_contract(report, definition)?
        {
            let site = origin.source().ok_or_else(|| {
                Error::unlocated("source promotion promise lost its actual owner")
            })?;
            let owner = self
                .site(contract.declaration, site.owner)
                .map_err(Error::unlocated)?;
            contract.promotable =
                Some(s::HeaderContract::pack_promotion_site(owner).map_err(Error::unlocated)?);
        }

        contract.format_panic = self.declaration_policies()
            && crate::sema::compiler_items::runtime_panic_declaration(facts, definition)
                .map_err(Error::unlocated)?;
        // The export gate has admitted only a free or inherent Rust-ABI
        // function; its explicitly named features and safety are replayed, not re-parsed.
        if let Some(names) = crate::sema::target_features::declared_names(facts, definition) {
            let names: Box<[Box<str>]> = names.map(Box::from).collect();
            let safe = !crate::sema::target_features::declared_unsafe(facts, definition);
            let bytes = names.iter().map(|name| name.len()).sum::<usize>();
            self.charge(1 + names.len() + bytes)
                .map_err(Error::unlocated)?;
            self.reserve(names.len() * size_of::<Box<str>>() + bytes)
                .map_err(Error::unlocated)?;
            self.callable_attributes(contract)?.target_features =
                Some(s::DeclaredFeatures { names, safe });
        }
        Ok(())
    }

    fn callable_attributes<'a>(
        &mut self,
        contract: &'a mut s::HeaderContract,
    ) -> Result<&'a mut s::CallableAttributes, Error> {
        if contract.callable.is_none() {
            self.reserve(size_of::<s::CallableAttributes>())
                .map_err(Error::unlocated)?;
        }
        Ok(contract.callable.get_or_insert_with(Box::default))
    }
}

fn source_header(
    report: &Report,
    facts: &Declarations,
    definition: DefId,
    declaration: NodeKey,
    kind: DefKind,
) -> Result<(), Error> {
    let unit = report
        .package
        .units
        .get(declaration.file.0 as usize)
        .ok_or_else(|| Error::unlocated("source attribute header unit is absent"))?;
    let node = unit
        .configured
        .ast
        .nodes
        .get(declaration.node.get() as usize)
        .ok_or_else(|| Error::unlocated("source attribute header syntax is absent"))?;
    let valid = match node.kind {
        Kind::Item(item) => unit
            .configured
            .ast
            .items
            .get(item as usize)
            .is_some_and(|item| {
                matches!(
                    (kind, item.kind),
                    (DefKind::Function, ItemKind::Function { .. })
                        | (DefKind::Trait, ItemKind::Trait { .. })
                )
            }),
        _ => false,
    };
    if !valid || unit.include_context.is_some() {
        return Err(Error::at(
            declaration.file,
            node.span.start,
            "source attribute header lost its actual local declaration",
        ));
    }
    if kind == DefKind::Function {
        let header = facts
            .declaration_header(definition)
            .map_err(Error::unlocated)?
            .ok_or_else(|| Error::unlocated("source attribute function has no semantic header"))?;
        if header.declaration.source() != Some(declaration) {
            return Err(Error::at(
                declaration.file,
                node.span.start,
                "source attribute function belongs to another actual declaration",
            ));
        }
    }
    Ok(())
}

/// Defaultness is a semantic implementation contract, absent from both v0/v1.
pub(crate) fn require_defaultness_transport(
    report: &Report,
    declaration: NodeKey,
) -> Result<(), Error> {
    publication_method_policy(report, declaration, false).map(|_| ())
}

fn publication_method_policy(
    report: &Report,
    declaration: NodeKey,
    extended: bool,
) -> Result<Option<crate::syntax::gate_sites::Kind>, Error> {
    use crate::syntax::gate_sites::Kind;
    let Some(modifier) = report.active_method_modifier(declaration)? else {
        return Ok(None);
    };
    if modifier.node != declaration.node {
        return Err(Error::at(
            declaration.file,
            modifier.span.start,
            "source method policy names another declaration",
        ));
    }
    if extended && matches!(modifier.kind, Kind::FinalFunction | Kind::Function) {
        return Ok(Some(modifier.kind));
    }
    let message = if modifier.kind == Kind::FinalFunction {
        "source final trait method contract transport is not implemented"
    } else {
        "source defaultness contract transport is not implemented"
    };
    Err(report.diagnostic(Error::at(declaration.file, modifier.span.start, message)))
}
