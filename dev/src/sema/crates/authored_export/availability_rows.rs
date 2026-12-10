//! Actual completed policy owners join the emitted declaration and binding census.
use super::{AuthoredModules, Declarations, DefId, Report, Stage, g, s};
use crate::{
    resolve::{
        model::DefKind,
        stability::{Inventory, Level, Policy, PolicyKind, Since},
        unit::NodeKey,
    },
    support::{crates::owner_catalog::DeclarationRef, hash::HashMap, retained},
    syntax::ast::Kind,
};

#[derive(Clone, Copy)]
struct SourceOwner {
    owner: DeclarationRef,
    interval: [u32; 2],
}
struct Origins {
    sources: HashMap<NodeKey, Vec<SourceOwner>>,
    ancestry: s::AvailabilityAncestry,
    definitions: Vec<Option<DefId>>,
    source_vec_bytes: usize,
}
impl Origins {
    fn scratch_bytes(&self) -> usize {
        size_of::<Self>()
            .saturating_add(retained::vector(&self.definitions))
            .saturating_add(retained::map(&self.sources))
            .saturating_add(self.source_vec_bytes)
    }
}
#[derive(Clone, Copy)]
enum Subject {
    Declaration(DeclarationRef),
    Binding {
        owner: DeclarationRef,
        index: u32,
        site: u32,
    },
}
impl Subject {
    const fn owner(self) -> DeclarationRef {
        match self {
            Self::Declaration(owner) | Self::Binding { owner, .. } => owner,
        }
    }
}
#[derive(Default)]
struct Policies {
    rows: Vec<s::AvailabilityPolicy>,
    index: HashMap<(usize, s::AvailabilityOrigin), s::AvailabilityRef>,
}
impl Stage {
    pub(crate) fn availability_rows(
        &mut self,
        report: &Report,
        facts: &Declarations,
        modules: &AuthoredModules,
    ) -> Result<s::AvailabilityRows, &'static str> {
        let inventory = report
            .package
            .library_policy()
            .and_then(crate::resolve::stability::Library::staged_inventory)
            .ok_or("availability collection requires its completed source inventory")?;
        self.availability_inventory(report, facts, modules, inventory)
    }

    /// Version nine also exports authenticated ordinary stability absence.
    pub(crate) fn conversion_availability_rows(
        &mut self,
        report: &Report,
        facts: &Declarations,
        modules: &AuthoredModules,
    ) -> Result<s::AvailabilityRows, &'static str> {
        let mut rows = if let Some(library) = report.package.library_policy() {
            let inventory = library
                .inventory()
                .ok_or("conversion availability lacks its completed source inventory")?;
            self.availability_inventory(report, facts, modules, inventory)?
        } else {
            self.unstaged_availability(report, facts, modules.rows())?
        };
        if self.declaration_policies() {
            rows.deprecations = self.deprecations(report, facts)?;
        }
        Ok(rows)
    }

    /// Successful reservation capture has checked every active stability
    /// attribute. With no Library request, each such attribute is a hard error;
    /// absence follows from that completed current producer, never an import.
    fn unstaged_availability(
        &mut self,
        report: &Report,
        facts: &Declarations,
        modules: &s::ModuleContractRows,
    ) -> Result<s::AvailabilityRows, &'static str> {
        self.require_attribute_context(report, facts)
            .map_err(|_| "unstaged availability lost its completed source capture")?;
        let count = self.rows.declarations.len();
        let bindings = modules.namespace.bindings.len();
        self.charge(count.saturating_add(bindings))?;
        self.reserve(
            count
                .saturating_mul(size_of::<s::DeclarationAvailability>())
                .saturating_add(bindings.saturating_mul(size_of::<s::BindingAvailability>())),
        )?;
        let mut rows = s::AvailabilityRows {
            const_bodies: None,
            deprecations: None,
            policies: Vec::new(),
            declarations: Vec::with_capacity(count),
            bindings: Vec::with_capacity(bindings),
        };
        for index in 0..count {
            rows.declarations.push(s::DeclarationAvailability {
                declaration: DeclarationRef(
                    u32::try_from(index).map_err(|_| "unstaged declaration identity overflow")?,
                ),
                regular: None,
                constant: None,
            });
        }
        for (index, binding) in modules.namespace.bindings.iter().enumerate() {
            if !self.bootstrap_bindings() && binding.target.artifact != self.rows.policy.provider {
                return Err("foreign binding requires its actual availability producer");
            }
            rows.bindings.push(s::BindingAvailability {
                binding: u32::try_from(index).map_err(|_| "unstaged binding identity overflow")?,
                regular: None,
            });
        }
        Ok(rows)
    }

    fn availability_inventory(
        &mut self,
        report: &Report,
        facts: &Declarations,
        modules: &AuthoredModules,
        inventory: &Inventory,
    ) -> Result<s::AvailabilityRows, &'static str> {
        self.require_attribute_context(report, facts)
            .map_err(|_| "availability collection lost its actual source owner")?;
        if !self.declaration_policies() && inventory.has_default_body_policies() {
            return Err("source default-body stability requires complete policy transport");
        }
        if !self.declaration_policies() && inventory.has_relationships() {
            return Err("source feature relationships require complete wider policy transport");
        }
        let namespace = &modules.rows().namespace;
        let census = self
            .rows
            .declarations
            .len()
            .saturating_mul(2)
            .saturating_add(namespace.bindings.len());
        self.charge(census)?;
        self.reserve(
            self.rows
                .declarations
                .len()
                .saturating_mul(4 * size_of::<s::DeclarationAvailability>())
                .saturating_add(
                    namespace
                        .bindings
                        .len()
                        .saturating_mul(4 * size_of::<s::BindingAvailability>()),
                ),
        )?;
        let origins =
            self.availability_origins(report, modules.rows(), inventory.policies().len())?;
        let mut policies = Policies::default();
        let mut declarations = vec![None; self.rows.declarations.len()];
        for index in 0..self.definitions.len() {
            self.charge(1)?;
            let Some(declaration) = self.definitions[index] else {
                continue;
            };
            let actual =
                DefId(u32::try_from(index).map_err(|_| "availability declaration overflow")?);
            declarations[declaration.0 as usize] = Some(self.availability_declaration(
                report,
                inventory,
                &origins,
                &mut policies,
                actual,
                declaration,
            )?);
        }
        let mut bindings = Vec::with_capacity(namespace.bindings.len());
        for (index, binding) in namespace.bindings.iter().enumerate() {
            self.charge(1)?;
            let regular = if binding.source == s::BindingSource::Declaration {
                if binding.target.artifact != self.rows.policy.provider {
                    return Err("direct availability binding is foreign");
                }
                declarations
                    .get(binding.target.declaration.0 as usize)
                    .copied()
                    .flatten()
                    .ok_or("availability binding has no completed target declaration")?
                    .regular
            } else {
                let policy = modules.import_policy(index)?;
                self.availability_policy(
                    report,
                    inventory,
                    &origins,
                    &mut policies,
                    Subject::Binding {
                        owner: binding.module,
                        index: u32::try_from(index).map_err(|_| "availability binding overflow")?,
                        site: binding.source_site,
                    },
                    policy,
                )?
            };
            bindings.push(s::BindingAvailability {
                binding: u32::try_from(index).map_err(|_| "availability binding overflow")?,
                regular,
            });
        }
        let declarations = declarations
            .into_iter()
            .collect::<Option<Vec<_>>>()
            .ok_or("availability declaration census is incomplete")?;
        self.default_body_policy(report, inventory, &origins, &mut policies)?;
        let const_bodies = self.const_body_contracts(inventory, &origins.definitions)?;
        Ok(s::AvailabilityRows {
            const_bodies,
            deprecations: None,
            policies: policies.rows,
            declarations,
            bindings,
        })
    }
    fn default_body_policy(
        &mut self,
        report: &Report,
        inventory: &Inventory,
        origins: &Origins,
        policies: &mut Policies,
    ) -> Result<(), &'static str> {
        if !self.declaration_policies() {
            return Ok(());
        }
        self.charge(inventory.policies().len())?;
        let mut defaults = inventory
            .policies()
            .iter()
            .enumerate()
            .filter(|(_, policy)| policy.kind == PolicyKind::DefaultBody);
        let Some((index, policy)) = defaults.next() else {
            return Ok(());
        };
        if defaults.next().is_some() {
            return Err("source default-body stability needs its wider policy profile");
        }
        let Some([origin]) = origins.sources.get(&policy.origin).map(Vec::as_slice) else {
            return Err("source default-body stability lacks its single actual declaration");
        };
        self.availability_policy(
            report,
            inventory,
            origins,
            policies,
            Subject::Declaration(origin.owner),
            Some(index),
        )?;
        Ok(())
    }

    fn const_body_contracts(
        &mut self,
        inventory: &Inventory,
        definitions: &[Option<DefId>],
    ) -> Result<Option<Box<s::ConstBodyContracts>>, &'static str> {
        if !inventory.has_const_body_contracts() {
            return Ok(None);
        }
        let mut contracts = s::ConstBodyContracts::default();
        let implicit = inventory.implicit_const_functions();
        let depth =
            usize::try_from(usize::BITS - definitions.len().leading_zeros()).unwrap_or(usize::MAX);
        self.charge(definitions.len().saturating_mul(depth + 1))?;
        for (index, definition) in definitions.iter().enumerate() {
            let Some(definition) = definition else {
                continue;
            };
            let owner = DeclarationRef(
                u32::try_from(index).map_err(|_| "const body declaration overflow")?,
            );
            if implicit
                .binary_search_by_key(&definition.0, |id| id.0)
                .is_ok()
            {
                self.reserve(4 * size_of::<DeclarationRef>())?;
                contracts.implicit.push(owner);
            }
            for feature in inventory
                .const_body_features(*definition)
                .into_iter()
                .flatten()
            {
                self.charge(feature.len().saturating_add(1))?;
                self.reserve(4 * size_of::<s::ConstBodyGrant>() + feature.len())?;
                contracts.grants.push(s::ConstBodyGrant {
                    owner,
                    feature: feature.to_string(),
                });
            }
        }
        if contracts.implicit.is_empty() && contracts.grants.is_empty() {
            return Ok(None);
        }
        self.reserve(size_of::<s::ConstBodyContracts>())?;
        Ok(Some(Box::new(contracts)))
    }
    fn availability_declaration(
        &mut self,
        report: &Report,
        inventory: &Inventory,
        origins: &Origins,
        policies: &mut Policies,
        actual: DefId,
        declaration: DeclarationRef,
    ) -> Result<s::DeclarationAvailability, &'static str> {
        let (regular, constant) = inventory.declaration_ids(actual)?;
        let regular = self.availability_policy(
            report,
            inventory,
            origins,
            policies,
            Subject::Declaration(declaration),
            regular,
        )?;
        let constant = self.availability_policy(
            report,
            inventory,
            origins,
            policies,
            Subject::Declaration(declaration),
            constant,
        )?;
        Ok(s::DeclarationAvailability {
            declaration,
            regular,
            constant,
        })
    }
    fn availability_origins(
        &mut self,
        report: &Report,
        modules: &s::ModuleContractRows,
        policies: usize,
    ) -> Result<Origins, &'static str> {
        let count = self
            .rows
            .declarations
            .len()
            .saturating_mul(2)
            .saturating_add(modules.namespace.bindings.len())
            .saturating_add(policies);
        self.charge(count.saturating_mul(4))?;
        let base_scratch = size_of::<Origins>().saturating_add(
            self.rows
                .declarations
                .len()
                .saturating_mul(size_of::<Option<DefId>>()),
        );
        self.scratch(base_scratch)?;
        let mut work = g::Work {
            steps: self.budget.steps,
            ..g::Work::default()
        };
        let ancestry = s::AvailabilityAncestry::new(
            &self.rows.declarations,
            modules.namespace.root,
            self.budget.bytes.saturating_add(self.budget.scratch),
            &mut work,
        );
        self.charge(work.steps.saturating_sub(self.budget.steps))?;
        let mut result = Origins {
            sources: HashMap::default(),
            ancestry: ancestry?,
            definitions: vec![None; self.rows.declarations.len()],
            source_vec_bytes: 0,
        };
        for (index, definition) in report.resolution.definitions.iter().enumerate() {
            self.availability_source(report, &mut result, index, definition)?;
        }
        for origins in result.sources.values_mut() {
            self.charge(
                origins
                    .len()
                    .saturating_mul(origins.len().max(1).ilog2() as usize + 2),
            )?;
            origins.sort_unstable_by_key(|origin| origin.interval[0]);
            origins.dedup_by_key(|origin| origin.owner);
            if origins
                .windows(2)
                .any(|pair| pair[0].interval[1] > pair[1].interval[0])
            {
                return Err("availability source incarnation has ambiguous nested owners");
            }
        }
        Ok(result)
    }
    fn availability_source(
        &mut self,
        report: &Report,
        result: &mut Origins,
        index: usize,
        definition: &crate::resolve::model::Definition,
    ) -> Result<(), &'static str> {
        self.charge(1)?;
        let Some(owner) = self.definitions[index] else {
            return Ok(());
        };
        result.definitions[owner.0 as usize] = Some(DefId(
            u32::try_from(index).map_err(|_| "availability definition overflow")?,
        ));
        if let Some(source) = definition.node {
            let actual = matches!(
                definition.kind,
                DefKind::Module
                    | DefKind::Trait
                    | DefKind::TraitAlias
                    | DefKind::ForeignType
                    | DefKind::Struct
                    | DefKind::Enum
                    | DefKind::Variant
                    | DefKind::Function
                    | DefKind::Const
                    | DefKind::Static
            ) || self.rows.declarations[owner.0 as usize].definition.kind
                == s::DefinitionKind::TypeAlias
                || (self.declaration_policies()
                    && definition.kind == DefKind::TypeAlias
                    && self.rows.declarations[owner.0 as usize].definition.kind
                        == s::DefinitionKind::AssociatedType)
                || (definition.kind == DefKind::SelfType
                    && matches!(report.package.unit(source.file).configured.ast.node(source.node).kind,Kind::Item(item) if matches!(report.package.unit(source.file).configured.ast.items[item as usize].kind,crate::syntax::item::ItemKind::Impl {..})));
            if actual {
                self.source_origin(report, result, source, owner)?;
            }
        }
        if definition.kind == DefKind::Module {
            let actual = DefId(u32::try_from(index).map_err(|_| "availability module overflow")?);
            let module = crate::resolve::impl_restrictions::module(
                &report.package,
                &report.resolution,
                actual,
            )
            .map_err(|_| "availability module has no actual source owner")?;
            let module = &report.package.modules[module.0 as usize];
            self.source_origin(
                report,
                result,
                NodeKey {
                    file: module.file,
                    node: module.root,
                },
                owner,
            )?;
        }
        Ok(())
    }
    fn source_origin(
        &mut self,
        report: &Report,
        result: &mut Origins,
        mut source: NodeKey,
        owner: DeclarationRef,
    ) -> Result<(), &'static str> {
        while let Kind::Attributed { value, .. } = report
            .package
            .unit(source.file)
            .configured
            .ast
            .node(source.node)
            .kind
        {
            self.charge(1)?;
            source.node = value;
        }
        let interval = result
            .ancestry
            .interval(owner)
            .ok_or("availability owner has no actual ancestry interval")?;
        if !result.sources.contains_key(&source)
            && result.sources.len() == result.sources.capacity()
        {
            let planned = result
                .sources
                .len()
                .saturating_add(1)
                .saturating_mul(2)
                .max(4)
                .saturating_sub(result.sources.capacity())
                .saturating_mul(size_of::<(NodeKey, Vec<SourceOwner>)>());
            self.scratch(result.scratch_bytes().saturating_add(planned))?;
            result
                .sources
                .try_reserve(1)
                .map_err(|_| "source export retained and scratch budget exceeded")?;
        }
        let scratch_base = result.scratch_bytes();
        let entries = result.sources.entry(source).or_default();
        let before_vec = retained::vector(entries);
        if entries.len() == entries.capacity() {
            let planned = entries
                .len()
                .saturating_add(1)
                .saturating_mul(2)
                .max(4)
                .saturating_sub(entries.capacity())
                .saturating_mul(size_of::<SourceOwner>());
            self.scratch(scratch_base.saturating_add(planned))?;
            entries
                .try_reserve(1)
                .map_err(|_| "source export retained and scratch budget exceeded")?;
        }
        entries.push(SourceOwner { owner, interval });
        let after_vec = retained::vector(entries);
        result.source_vec_bytes = result
            .source_vec_bytes
            .saturating_add(after_vec.saturating_sub(before_vec));
        self.scratch(result.scratch_bytes())?;
        Ok(())
    }
    fn availability_policy(
        &mut self,
        report: &Report,
        inventory: &Inventory,
        origins: &Origins,
        policies: &mut Policies,
        subject: Subject,
        reference: Option<usize>,
    ) -> Result<Option<s::AvailabilityRef>, &'static str> {
        let Some(reference) = reference else {
            return Ok(None);
        };
        self.charge(1)?;
        let policy = inventory
            .policies()
            .get(reference)
            .ok_or("availability source policy disappeared")?;
        let origin = self.policy_origin(report, origins, subject, policy)?;
        if let Some(found) = policies.index.get(&(reference, origin)) {
            return Ok(Some(*found));
        }
        self.charge(policy.feature.len())?;
        self.grow_vec(&mut policies.rows, 1)?;
        self.grow_map(&mut policies.index, 1)?;
        self.reserve(policy.feature.len())?;
        let level = match &policy.level {
            Level::Stable(since) => s::AvailabilityLevel::Stable(since_value(*since)),
            Level::StableWithCompatibility { since, note } => {
                self.charge(note.message.len())?;
                self.reserve(note.message.len())?;
                s::AvailabilityLevel::StableWithCompatibility {
                    since: since_value(*since),
                    message: note.message.to_string(),
                }
            }
            Level::Unstable { issue, reason } => {
                self.unstable_availability(inventory, reference, *issue, reason.as_deref())?
            }
        };
        let id = s::AvailabilityRef(
            u32::try_from(policies.rows.len())
                .map_err(|_| "availability policy inventory overflow")?,
        );
        policies.rows.push(s::AvailabilityPolicy {
            kind: match policy.kind {
                PolicyKind::Regular => s::AvailabilityKind::Regular,
                PolicyKind::Const => s::AvailabilityKind::Const,
                PolicyKind::DefaultBody => s::AvailabilityKind::DefaultBody,
            },
            feature: policy.feature.to_string(),
            level,
            origin,
        });
        policies.index.insert((reference, origin), id);
        Ok(Some(id))
    }

    fn unstable_availability(
        &mut self,
        inventory: &Inventory,
        reference: usize,
        issue: Option<std::num::NonZeroU32>,
        reason: Option<&str>,
    ) -> Result<s::AvailabilityLevel, &'static str> {
        let mut steps = reason.map_or(0, str::len);
        let (implied_by, old_name) = inventory.policy_relationships(reference, &mut steps);
        self.charge(steps)?;
        self.reserve(reason.map_or(0, str::len))?;
        if implied_by.is_none() && old_name.is_none() {
            return Ok(s::AvailabilityLevel::Unstable {
                issue,
                reason: reason.map(str::to_owned),
            });
        }
        let names = implied_by
            .map_or(0, str::len)
            .saturating_add(old_name.map_or(0, str::len));
        self.charge(names)?;
        self.reserve(size_of::<s::RelatedAvailability>().saturating_add(names))?;
        Ok(s::AvailabilityLevel::RelatedUnstable(Box::new(
            s::RelatedAvailability {
                issue,
                reason: reason.map(str::to_owned),
                implied_by: implied_by.map(str::to_owned),
                old_name: old_name.map(str::to_owned),
            },
        )))
    }
    fn policy_origin(
        &mut self,
        report: &Report,
        origins: &Origins,
        subject: Subject,
        policy: &Policy,
    ) -> Result<s::AvailabilityOrigin, &'static str> {
        let owner = subject.owner();
        if let Some(candidates) = origins.sources.get(&policy.origin) {
            let interval = origins
                .ancestry
                .interval(owner)
                .ok_or("availability subject has no actual owner")?;
            let mut start = 0;
            let mut end = candidates.len();
            while start < end {
                self.charge(1)?;
                let middle = start + (end - start) / 2;
                if candidates[middle].interval[0] <= interval[0] {
                    start = middle + 1;
                } else {
                    end = middle;
                }
            }
            if let Some(origin) = start
                .checked_sub(1)
                .and_then(|index| candidates.get(index))
                .filter(|origin| interval[1] <= origin.interval[1])
            {
                let site = self.site(origin.owner, policy.origin)?;
                return Ok(s::AvailabilityOrigin::Declaration {
                    owner: origin.owner,
                    site,
                });
            }
        }
        if let Subject::Binding { index, site, .. } = subject
            && policy.kind == PolicyKind::Regular
            && let Kind::Item(item) = report
                .package
                .unit(policy.origin.file)
                .configured
                .ast
                .node(policy.origin.node)
                .kind
            && matches!(
                report.package.unit(policy.origin.file).configured.ast.items[item as usize].kind,
                crate::syntax::item::ItemKind::Use(_)
            )
        {
            return Ok(s::AvailabilityOrigin::Binding {
                binding: index,
                site,
            });
        }
        Err("availability policy has no actual emitted declaration/import origin")
    }
}
fn since_value(since: Since) -> s::AvailabilitySince {
    match since {
        Since::Current => s::AvailabilitySince::Current,
        Since::Version {
            major,
            minor,
            patch,
        } => s::AvailabilitySince::Version {
            major,
            minor,
            patch,
        },
    }
}
