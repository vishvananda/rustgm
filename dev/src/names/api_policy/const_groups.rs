//! Constant stability belongs to the declaring group. It is independent of
//! whether an ordinary call to a member needs a library feature.
use super::{Access, COMPTIME, CONST_IMPL, DefId, Graph, HashMap, Kind, Result, Site};
use crate::syntax::items::ItemKind;

impl Graph {
    pub(in crate::names) fn const_trait_permission(&self, site: Site) -> bool {
        let offset = self.modules.file(site.file).span(site.node).start;
        self.permits_policy(site, offset, "const_trait_impl")
    }

    fn derived_const_traits(&self) -> HashMap<Site, DefId> {
        let mut traits = HashMap::default();
        let Some(expansion) = self.expansion.as_ref() else {
            return traits;
        };
        let mut paths = HashMap::default();
        for (&source, items) in &expansion.derived_items {
            for &node in items {
                if let Some(site) = self.unwrapped(Site { node, ..source })
                    && let Some(ItemKind::Impl {
                        constant: true,
                        trait_path: Some(path),
                        ..
                    }) = self.item_kind_at(site)
                {
                    paths.insert(
                        Site {
                            node: *path,
                            ..site
                        },
                        site,
                    );
                }
            }
        }
        if paths.is_empty() {
            return traits;
        }
        for reference in &self.references {
            if let super::Target::Def(def) = reference.target
                && let Some(&site) = paths.get(&reference.site)
            {
                traits.insert(site, def);
            }
        }
        traits
    }

    pub(super) fn collect_const_groups(&mut self) -> Result {
        let derived = self.derived_const_traits();
        let mut owners = HashMap::default();
        let mut members = Vec::new();
        for (index, definition) in self.definitions.locals() {
            let Some(site) = definition.site else {
                continue;
            };
            let def = DefId::new(index);
            let declared = self.policy(def).and_then(|p| p.const_availability.as_ref());
            match (definition.kind, self.item_kind_at(site)) {
                (Kind::SelfType, Some(ItemKind::Impl { constant, .. })) => {
                    if *constant && declared.is_some_and(|api| !api.unstable) {
                        return Err(self.error(site, "const impls cannot be marked const-stable"));
                    }
                    owners.insert(definition.scope, def);
                }
                (Kind::SelfType, Some(ItemKind::Trait { .. })) => {
                    owners.insert(definition.scope, def);
                }
                (Kind::Function, Some(ItemKind::Function { qualifiers, .. })) => {
                    // Compiler-supplied comptime declarations can only be
                    // called during constant evaluation, even without the
                    // syntactic qualifier on an ordinary const function.
                    let explicit = qualifiers.constant || self.policy_flag(def, COMPTIME);
                    if declared.is_some() && !explicit {
                        return Err(
                            self.error(site, "const stability requires a const declaration")
                        );
                    }
                    members.push((def, definition.scope, site, explicit));
                }
                (_, Some(ItemKind::Struct(..) | ItemKind::Enum(..) | ItemKind::Union(..)))
                    if declared.is_some() =>
                {
                    return Err(self.error(site, "const stability cannot annotate a data type"));
                }
                _ => {}
            }
        }

        // Built-in const derives have no written impl attribute. Their
        // generated methods use the const policy of the resolved trait.
        for &owner in owners.values() {
            if let Some(&trait_def) = derived.get(&self.def(owner).source_site()?)
                && let Some(policy) = self
                    .policy(trait_def)
                    .and_then(|p| p.const_availability.clone())
            {
                self.api_policies
                    .entry(owner)
                    .or_default()
                    .const_availability
                    .get_or_insert(policy);
            }
        }
        for (method, scope, site, explicit) in members {
            // Never walk outward past the immediate associated-item scope.
            if let Some(&owner) = owners.get(&scope)
                && (explicit
                    || self.policy_flag(owner, CONST_IMPL)
                    || matches!(
                        self.item_kind_at(self.def(owner).source_site()?),
                        Some(ItemKind::Trait { constant: true, .. })
                    ))
                && let Some(inherited) = self
                    .policy(owner)
                    .and_then(|policy| policy.const_availability.clone())
            {
                self.api_policies
                    .entry(method)
                    .or_default()
                    .const_availability
                    .get_or_insert(inherited);
            }
            if let Some(policy) = self.policy(method) {
                self.check_declared_const_stability(method, site, policy)?;
            }
        }
        Ok(())
    }

    pub(in crate::names) fn check_const_trait_stability(
        &self,
        owner: DefId,
        trait_def: DefId,
        site: Site,
    ) -> Result {
        if !self.source_provider() && !self.requests_feature("staged_api") {
            return Ok(());
        }
        if let Some(policy) = self
            .policy(trait_def)
            .and_then(|p| p.const_availability.as_ref())
        {
            let implementation = self
                .policy(owner)
                .and_then(|p| p.const_availability.as_ref());
            if policy.unstable != implementation.is_some_and(|api| api.unstable) {
                return Err(self.error(
                    site,
                    "const stability on the impl does not match the const stability on the trait",
                ));
            }
        }
        Ok(())
    }

    pub(in crate::names) fn needs_type_stability(&self, def: DefId) -> bool {
        let definition = self.def(def);
        if definition.access != Access::PUBLIC
            || !matches!(definition.kind, Kind::Struct | Kind::Enum)
            || self.policy(def).is_some_and(|p| p.availability.is_some())
        {
            return false;
        }
        // An enclosing unstable module supplies an inherited policy. A
        // stable module still requires its public types to be annotated.
        let mut cursor = Some(self.scope(definition.scope).module);
        while let Some(module) = cursor {
            let current = self.modules.get(module);
            if let Some(api) = current
                .definition
                .and_then(|id| self.policy(id))
                .and_then(|p| p.availability.as_ref())
            {
                return !api.unstable;
            }
            // A file module's inner attributes are attached to the new
            // file's crate node, separate from the mod item in its parent.
            if current
                .declaration
                .is_none_or(|site| site.file != current.file)
                && let Some(stable) =
                    self.module_file_attributes(module)
                        .find_map(|attr| match attr {
                            super::NameAttribute::Api(super::ApiAttribute::Stable, ..) => {
                                Some(true)
                            }
                            super::NameAttribute::Api(super::ApiAttribute::Unstable, ..) => {
                                Some(false)
                            }
                            _ => None,
                        })
            {
                return stable;
            }
            cursor = current.parent;
        }
        false
    }

    pub(in crate::names) fn needs_impl_const_stability(&self, method: DefId, owner: DefId) -> bool {
        self.policy_flag(owner, CONST_IMPL)
            && self.def(method).access == Access::PUBLIC
            && self.policy(method).is_some_and(|policy| {
                policy
                    .availability
                    .as_ref()
                    .is_some_and(|api| !api.unstable)
                    && policy.const_availability.is_none()
                    && !policy.const_indirect
            })
            && self.def(owner).site.is_some_and(|site| {
                matches!(
                    self.item_kind_at(site),
                    Some(ItemKind::Impl {
                        trait_path: None,
                        ..
                    })
                )
            })
    }
}
