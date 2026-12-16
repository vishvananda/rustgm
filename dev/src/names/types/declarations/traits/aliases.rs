use std::sync::Arc;

use super::{
    Annotation, Checker, DefId, HashMap, HashSet, ItemKind, Missing, Predicate, Region, Result,
    Shape, Site, Syntax, Terms, TypeEnvironment, TypeId, TypedCrate,
};

type Clauses = Arc<[(Site, Predicate)]>;

struct Alias {
    self_def: DefId,
    clauses: Option<Clauses>,
    forming: bool,
}

#[derive(Default)]
pub(in crate::names::types) struct Aliases {
    definitions: HashMap<DefId, Alias>,
    depth: u16,
}

impl Checker<'_> {
    pub(in crate::names::types::declarations) fn reserve_trait_alias(
        &mut self,
        definition: DefId,
        self_def: DefId,
    ) -> Result<()> {
        let source = self.graph.def(definition).source_site()?;
        if !self.features.traits.trait_alias
            && !self
                .graph
                .expansion
                .as_ref()
                .ok_or(Missing("macro expansion state"))?
                .allows_trait_alias_at(source.file, self.span(source).start)
        {
            return Err(self.error(
                source,
                "trait alias requires trait_alias or exact item allowance",
            ));
        }
        let item = self.item(source).clone();
        let ItemKind::TraitAlias(bounds) = item.kind else {
            unreachable!()
        };
        if self.children(source, item.generics).len() != 0
            || self
                .children(source, bounds)
                .any(|bound| matches!(self.syntax(bound), Syntax::Bound(_, Some(_), _, _)))
            || self
                .children(source, item.where_clause)
                .any(|clause| matches!(self.syntax(clause), Syntax::Where(Some(_), ..)))
        {
            return Err(self.error(
                source,
                "trait alias contract expansion is not implemented for all consumers and export",
            ));
        }
        let subject = self.trait_self_type(definition, self_def, source, &item)?;
        self.typed.definitions[self_def.index()] = Some(subject);
        self.typed
            .trait_aliases
            .get_or_insert_with(Box::default)
            .definitions
            .insert(
                definition,
                Alias {
                    self_def,
                    clauses: None,
                    forming: false,
                },
            );
        Ok(())
    }

    pub(super) fn trait_alias_clauses(&mut self, definition: DefId) -> Result<(DefId, Clauses)> {
        let aliases = self
            .typed
            .trait_aliases
            .as_mut()
            .ok_or(Missing("trait aliases"))?;
        let alias = aliases
            .definitions
            .get_mut(&definition)
            .ok_or(Missing("resolved definition"))?;
        let self_def = alias.self_def;
        if let Some(clauses) = &alias.clauses {
            return Ok((self_def, Arc::clone(clauses)));
        }
        let source = self.graph.def(definition).source_site()?;
        if alias.forming {
            return Err(self.error(source, "cycle in trait alias declarations"));
        }
        if aliases.depth >= 128 {
            return Err(self.error(source, "trait alias expansion work budget exhausted"));
        }
        alias.forming = true;
        aliases.depth += 1;
        let result = self.form_trait_alias(definition, self_def, source);
        let aliases = self
            .typed
            .trait_aliases
            .as_mut()
            .ok_or(Missing("trait aliases"))?;
        aliases.depth -= 1;
        let alias = aliases
            .definitions
            .get_mut(&definition)
            .ok_or(Missing("resolved definition"))?;
        alias.forming = false;
        let clauses: Clauses = result?.into();
        alias.clauses = Some(Arc::clone(&clauses));
        Ok((self_def, clauses))
    }

    fn form_trait_alias(
        &mut self,
        definition: DefId,
        self_def: DefId,
        source: Site,
    ) -> Result<Vec<(Site, Predicate)>> {
        let item = self.item(source).clone();
        let ItemKind::TraitAlias(bounds) = item.kind else {
            unreachable!()
        };
        let subject = self.typed.definition_type(self_def)?;
        let binder = self.nominal_binder(source, item.generics)?;
        let mut terms = Terms::default();
        let mut facts = Vec::new();
        let mut lower = Annotation::new(self, &mut terms, &mut facts, None, None);
        lower.frames.push(binder);
        lower.projection_owner = Some(definition);
        lower.lower_outlives(
            source,
            bounds,
            Predicate::Type(subject, Region::Static),
            (false, false),
            None,
        )?;
        lower.predicates = lower.checker.predicates_with_binder(
            definition,
            source,
            &item,
            lower.frames.pop().ok_or(Missing("active frame"))?,
            lower.predicates,
        )?;
        lower.checker.publish_type_facts(lower.facts)?;
        let mut predicates = lower.predicates;
        if predicates.len() > 1 {
            let mut seen = HashSet::default();
            predicates.retain(|&(_, predicate)| seen.insert(predicate));
        }
        Ok(predicates)
    }

    pub(in crate::names::types::declarations) fn finish_trait_alias(
        &mut self,
        definition: DefId,
    ) -> Result<()> {
        let (_, clauses) = self.trait_alias_clauses(definition)?;
        if !clauses.is_empty() {
            self.typed
                .associated
                .predicates
                .insert(definition, clauses.to_vec());
        }
        Ok(())
    }

    pub(in crate::names::types) fn retain_trait_alias_parameters(
        &mut self,
    ) -> crate::names::types::FactResult<()> {
        if let Some(aliases) = &self.typed.trait_aliases {
            for alias in aliases.definitions.values() {
                let def = alias.self_def;
                let ty = self.typed.definition_type(def)?;
                self.typed
                    .associated
                    .parameters
                    .push((def, def, ty.into(), None));
            }
        }
        Ok(())
    }
}

impl TypedCrate {
    pub(in crate::names::types) fn trait_alias_contract(
        &self,
        definition: DefId,
    ) -> Option<(DefId, &[(Site, Predicate)])> {
        let alias = self.trait_aliases.as_ref()?.definitions.get(&definition)?;
        Some((alias.self_def, alias.clauses.as_deref()?))
    }

    pub(in crate::names::types) fn import_trait_alias(
        &mut self,
        definition: DefId,
        self_def: DefId,
        clauses: Vec<(Site, Predicate)>,
    ) {
        self.trait_aliases
            .get_or_insert_with(Box::default)
            .definitions
            .insert(
                definition,
                Alias {
                    self_def,
                    clauses: Some(clauses.into()),
                    forming: false,
                },
            );
    }
}

impl Annotation<'_, '_> {
    pub(in crate::names::types::declarations) fn lower_trait_alias_bound(
        &mut self,
        path: Site,
        subject: TypeId,
        definition: DefId,
        template: Option<(DefId, TypeId)>,
    ) -> Result<()> {
        if matches!(self.checker.typed.types.get(subject), Shape::Opaque(..)) {
            return Err(self
                .checker
                .error(path, "trait aliases require a complete clause consumer"));
        }
        let ((lifetimes, arguments), constraints) = self.trait_path_arguments(path)?;
        if !lifetimes.is_empty() {
            return Err(self
                .checker
                .error(path, "incorrect number of lifetime arguments"));
        }
        if !arguments.is_empty() {
            return Err(self.checker.error(path, "too many generic arguments"));
        }
        let (self_def, clauses) = self.checker.trait_alias_clauses(definition)?;
        self.checker.charge_trait_work(path, clauses.len())?;
        let start = self.predicates.len();
        let mut environment = TypeEnvironment::new(
            self.checker,
            path,
            (self_def, subject),
            definition,
            &[],
            &[],
        );
        for &(_, clause) in clauses.iter() {
            self.predicates.push((path, environment.predicate(clause)?));
        }
        if let Some((owner, original)) = template {
            environment.self_type.1 = original;
            for (index, &(_, clause)) in (start..).zip(clauses.iter()) {
                let predicate = environment.predicate(clause)?;
                environment
                    .checker
                    .typed
                    .traits
                    .normalized_predicates
                    .get_or_insert_with(Box::default)
                    .insert((owner, index), predicate);
            }
        }
        if !constraints.is_empty() {
            let applications: Vec<_> = self.predicates[start..]
                .iter()
                .filter_map(|&(_, clause)| match clause {
                    Predicate::Trait(goal) if goal.subject == subject => Some(goal),
                    _ => None,
                })
                .collect();
            self.lower_member_constraints(constraints, &applications, subject)?;
        }
        Ok(())
    }
}
