use super::{
    Annotation, Associated, Checker, DefId, HashMap, HashSet, InherentMethods, ItemKind, Kind,
    MethodSet, NameId, OwnerKind, Result, Shape, Site, Syntax, Term, Terms, TypeId, closed_shape,
};

#[derive(Default)]
pub(super) struct InherentTypes {
    members: HashMap<(TypeId, NameId), (DefId, DefId)>,
    owners: HashMap<DefId, DefId>,
    names: HashSet<NameId>,
}

impl InherentMethods {
    pub(in crate::names::types) fn inherent_type_definitions(&self) -> Vec<(DefId, DefId)> {
        let mut definitions: Vec<_> = self
            .types
            .iter()
            .flat_map(|types| types.owners.iter().map(|(&def, &owner)| (def, owner)))
            .collect();
        definitions.sort_unstable_by_key(|&(def, _)| def);
        definitions
    }
}

impl Associated {
    pub(super) fn prepare_inherent_types(&mut self, checker: &mut Checker<'_>) -> Result<()> {
        if self.inherent_types.is_empty() {
            return Ok(());
        }
        let mut aliases = Box::<InherentTypes>::default();
        for &(_, def) in &self.inherent_types {
            let site = checker.graph.def(def).source_site()?;
            if !checker.features.traits.inherent_associated_types {
                return Err(checker.error(
                    site,
                    "inherent associated types require their actual feature request",
                ));
            }
            let item = checker.item(site);
            let ItemKind::TypeAlias(bounds, result) = item.kind else {
                unreachable!()
            };
            if result.is_none() || checker.children(site, bounds).len() != 0 {
                return Err(checker.error(
                    site,
                    "inherent associated type definitions require a type and cannot declare bounds",
                ));
            }
            aliases.names.insert(checker.graph.def(def).name);
        }

        // The coherence owner compares headers across both namespaces. Only
        // names shared with an alias require this additional declaration pass.
        let mut buckets = HashMap::<(DefId, NameId), MethodSet>::default();
        for (index, &def) in checker.graph.definitions.locals() {
            if !matches!(def.kind, Kind::Alias | Kind::Function)
                || !aliases.names.contains(&def.name)
            {
                continue;
            }
            let Some(&index_of_owner) = self.scopes.get(&def.scope) else {
                continue;
            };
            let owner = self.inventory.owners[index_of_owner as usize];
            if !matches!(owner.kind, OwnerKind::Inherent) {
                continue;
            }
            let member = DefId::new(index);
            let target = checker.typed.definition_type(owner.self_def)?;
            let Shape::Aggregate(nominal, ..) = checker.typed.types.get(target) else {
                unreachable!()
            };
            let closed = closed_shape(&checker.typed.types, target);
            let key = (nominal, def.name);
            let candidates = buckets.entry(key).or_default();
            self.coherence.inherent(
                checker,
                owner.self_def,
                checker.graph.def(owner.self_def).source_site()?,
                target,
                candidates,
                closed,
            )?;
            checker.inherent.methods.insert(member, owner.self_def);
            candidates.insert(member, closed);
        }

        for &(owner, def) in &self.inherent_types {
            let site = checker.graph.def(def).source_site()?;
            let item = checker.item(site);
            let owner_site = checker.graph.def(owner.self_def).source_site()?;
            let owner_item = checker.item(owner_site);
            let target = checker.typed.definition_type(owner.self_def)?;
            if closed_shape(&checker.typed.types, target).is_none()
                || checker.children(owner_site, owner_item.generics).len() != 0
                || checker.children(owner_site, owner_item.where_clause).len() != 0
                || checker.children(site, item.generics).len() != 0
                || checker.children(site, item.where_clause).len() != 0
            {
                return Err(checker.error(
                    site,
                    "inherent associated type requires a closed owner and member",
                ));
            }
            aliases
                .members
                .insert((target, checker.graph.def(def).name), (def, owner.self_def));
            aliases.owners.insert(def, owner.self_def);
        }
        checker.inherent.types = Some(aliases);
        Ok(())
    }
}

impl Annotation<'_, '_> {
    pub(in crate::names::types) fn shorthand_inherent_type(
        &mut self,
        site: Site,
        depth: usize,
    ) -> Result<Option<Term>> {
        let Some(aliases) = &self.checker.inherent.types else {
            return Ok(None);
        };
        let Syntax::Path(_, segments) = self.checker.syntax(site) else {
            return Ok(None);
        };
        let mut segments = self.checker.children(site, segments).rev();
        let Some(member) = segments.next() else {
            return Ok(None);
        };
        let Some(prefix) = segments.next() else {
            return Ok(None);
        };
        drop(segments);
        let Some(name) = self.inherent_type_name(member) else {
            return Ok(None);
        };
        if !aliases.names.contains(&name) {
            return Ok(None);
        }
        let resolved = self.checker.references.get(&site).and_then(|def| {
            aliases
                .owners
                .get(def)
                .copied()
                .map(|owner| (owner, self.checker.graph.def(owner).scope))
        });
        let Some((owner, scope)) =
            resolved.or_else(|| self.checker.associated_types.get(&site).copied())
        else {
            return Ok(None);
        };
        let kind = self.checker.graph.def(owner).kind;
        if !matches!(
            kind,
            Kind::Struct | Kind::Enum | Kind::SelfType | Kind::Alias
        ) {
            return Ok(None);
        }
        let module = self.checker.graph.scope(scope).module;
        let mut terms = Terms::default();
        let mut facts = Vec::new();
        if kind == Kind::Alias {
            self.checker.complete_alias(owner, &mut terms, &mut facts)?;
        }
        let Some(ty) = self.checker.typed.definitions[owner.index()] else {
            return Ok(None);
        };
        let ty = if kind == Kind::SelfType {
            self.checker.check_self_arguments(prefix)?;
            ty.into()
        } else if self.checker.parameterized(owner) {
            self.apply_generic_type(prefix, owner, ty, depth, false)?
        } else {
            self.applied_type(prefix, owner, ty, false)?
        };
        self.select_inherent_type(site, (prefix, member), ty, module, false)
    }

    pub(in crate::names::types) fn qualified_inherent_type(
        &mut self,
        site: Site,
        prefix: Site,
        member: Site,
        depth: usize,
    ) -> Result<Term> {
        if let Some(ty) = self.shorthand_trait_projection(site, Some((prefix, member)), depth)? {
            return Ok(ty);
        }
        let ty = self.lower(prefix, depth + 1)?;
        let Some(&scope) = self.checker.graph.method_scopes.get(&site) else {
            return Err(self
                .checker
                .error(site, "no applicable inherent associated type"));
        };
        let module = self.checker.graph.scope(scope).module;
        self.select_inherent_type(site, (prefix, member), ty, module, true)?
            .ok_or_else(|| {
                self.checker
                    .error(site, "no applicable inherent associated type")
            })
    }

    fn inherent_type_name(&self, mut member: Site) -> Option<NameId> {
        if let Syntax::Applied(name, ..) = self.checker.syntax(member) {
            member = member.child(name);
        }
        matches!(self.checker.syntax(member), Syntax::Name).then(|| {
            self.checker
                .graph
                .modules
                .file(member.file)
                .name(member.node)
        })
    }

    fn select_inherent_type(
        &mut self,
        site: Site,
        (prefix, member): (Site, Site),
        ty: Term,
        module: crate::names::ModuleId,
        annotation: bool,
    ) -> Result<Option<Term>> {
        let Some(owner) = ty
            .concrete()
            .filter(|&ty| matches!(self.checker.typed.types.get(ty), Shape::Aggregate(..)))
        else {
            if annotation {
                return Err(self.checker.error(
                    site,
                    "inherent associated type requires an actual nominal owner",
                ));
            }
            return Ok(None);
        };
        let Some(name) = self.inherent_type_name(member) else {
            return Ok(None);
        };
        let Some((def, owner)) = self
            .checker
            .inherent
            .types
            .as_ref()
            .and_then(|aliases| aliases.members.get(&(owner, name)).copied())
        else {
            return Ok(None);
        };
        if !self
            .checker
            .graph
            .allows(self.checker.graph.def(def).access, module)
        {
            return Err(self
                .checker
                .error(site, "no applicable inherent associated type"));
        }
        if !matches!(self.checker.syntax(member), Syntax::Name) {
            return Err(self.checker.error(
                member,
                "associated type arguments require advanced generic relationships",
            ));
        }
        let ty = self.checker.complete_selected_type(site, def)?;
        if self.checker.inspect_traits {
            self.checker
                .typed
                .associated
                .paths
                .push((site, def, owner, prefix, annotation));
        }
        Ok(Some(ty.into()))
    }
}
