use super::{
    Associated, Checker, DefId, HashMap, HashSet, Header, Kind, Member, Missing, NameId, Owner,
    OwnerKind, Result, Shape, Site, Terms, TypeId, closed_shape, inherent_head,
};

type Key = (DefId, NameId);

#[derive(Clone, Copy)]
struct Candidate {
    def: DefId,
    owner: u32,
}

#[derive(Default)]
pub(in crate::names::types) struct EarlyMethods {
    pending: HashMap<Key, Vec<Candidate>>,
    keys: HashMap<DefId, Key>,
    headers: HashMap<u32, (Owner, Header)>,
    published: Vec<Key>,
    active: HashSet<Key>,
    members: HashMap<DefId, Member>,
    declared: Vec<DefId>,
}

impl Associated {
    // A type-level constant of any crate can call an inherent const method
    // before the associated tables are finished, as in
    // `Range<{ Date::MIN.day() }>`. Reserve the methods whenever those
    // constants are formed during declaration.
    pub(in crate::names::types::declarations) fn reserve_early_methods(
        &self,
        checker: &mut Checker<'_>,
        const_formation: bool,
    ) {
        if !checker.for_lowir || !const_formation {
            return;
        }
        let mut work = EarlyMethods::default();
        for (index, def) in checker.graph.definitions.locals() {
            if def.kind != Kind::Function {
                continue;
            }
            let Some(&slot) = self.scopes.get(&def.scope) else {
                continue;
            };
            let owner = self.inventory.owners[slot as usize];
            if owner.kind != OwnerKind::Inherent {
                continue;
            }
            let Some(header) = &self.headers[slot as usize] else {
                continue;
            };
            let types = &checker.typed.types;
            let Some(head) = inherent_head(checker.graph, types, types.get(header.target)) else {
                continue;
            };
            work.headers
                .entry(slot)
                .or_insert_with(|| (owner, header.clone()));
            work.keys.insert(DefId::new(index), (head, def.name));
            work.pending
                .entry((head, def.name))
                .or_default()
                .push(Candidate {
                    def: DefId::new(index),
                    owner: slot,
                });
        }
        if !work.pending.is_empty() {
            checker.early_inherent = Some(Box::new(work));
        }
    }

    pub(super) fn finish_early_methods(&mut self, checker: &mut Checker<'_>) -> bool {
        let Some(work) = checker.early_inherent.take() else {
            return false;
        };
        for key in work.published {
            checker.inherent.names.remove(&key);
        }
        let early = !work.declared.is_empty();
        self.inventory
            .members
            .extend(work.declared.into_iter().map(|def| work.members[&def]));
        early
    }
}

impl Checker<'_> {
    pub(in crate::names::types) fn early_method_receiver(
        &self,
        def: DefId,
    ) -> Option<(TypeId, u32)> {
        self.early_inherent.as_ref()?.members.get(&def)?.receiver
    }

    /// A path such as `Self::new` names an inherent function directly.
    /// Declare it with the other methods of its name.
    pub(in crate::names::types) fn require_early_method(
        &mut self,
        site: Site,
        def: DefId,
    ) -> Result<()> {
        let Some(key) = self
            .early_inherent
            .as_ref()
            .and_then(|work| work.keys.get(&def).copied())
        else {
            return Ok(());
        };
        self.require_early_methods(site, key)
    }

    pub(in crate::names::types) fn require_early_methods(
        &mut self,
        site: Site,
        key: Key,
    ) -> Result<()> {
        let Some(work) = &mut self.early_inherent else {
            return Ok(());
        };
        if work.active.contains(&key) {
            return Err(self.error(site, "cycle in inherent method signature requirements"));
        }
        let Some(candidates) = work.pending.remove(&key) else {
            return Ok(());
        };
        work.active.insert(key);
        work.published.push(key);
        let mut terms = Terms::default();
        let mut facts = Vec::new();
        let mut syntax = Vec::new();
        let mut dependencies = Vec::new();
        for Candidate { def, owner: slot } in candidates {
            let (owner, header) = self
                .early_inherent
                .as_ref()
                .ok_or(Missing("early inherent method table"))?
                .headers[&slot]
                .clone();
            let source = self.graph.def(def).source_site()?;
            let item = self.item(source).clone();
            let declared = self.typed.definitions[def.index()].is_some();
            let receiver = if declared {
                let Shape::Item(_, signature, ..) =
                    self.typed.types.get(self.typed.definition_type(def)?)
                else {
                    unreachable!()
                };
                self.method_receiver(source, &item, header.target)?
                    .map(|(param, ..)| {
                        self.validate_receiver(
                            def,
                            param,
                            signature,
                            (owner.self_def, header.target),
                        )
                    })
                    .transpose()?
            } else {
                dependencies.clear();
                self.function_alias_dependencies(source, &item, &mut syntax, &mut dependencies);
                for &dependency in &dependencies {
                    self.complete_alias(dependency, &mut terms, &mut facts)?;
                }
                let receiver = self.declare_associated_function(
                    def,
                    source,
                    &item,
                    (owner, &header),
                    (&mut terms, &mut facts),
                )?;
                self.note_early_function_declaration();
                receiver
            };
            let work = self
                .early_inherent
                .as_mut()
                .ok_or(Missing("early inherent method table"))?;
            work.members.insert(
                def,
                Member {
                    def,
                    owner: slot,
                    receiver,
                },
            );
            if !declared {
                work.declared.push(def);
            }
            let closed = closed_shape(&self.typed.types, header.target);
            self.inherent
                .names
                .entry(key)
                .or_default()
                .insert(def, closed);
        }
        self.early_inherent
            .as_mut()
            .ok_or(Missing("early inherent method table"))?
            .active
            .remove(&key);
        Ok(())
    }
}
