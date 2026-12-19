use super::{
    Associated, Checker, DefId, HashMap, HashSet, Header, Kind, Member, Missing, NameId, Owner,
    OwnerKind, Result, Shape, Site, Terms, TypeId, closed_shape, inherent_head,
    readiness::written_nominal,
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
    /// Methods of impls whose written target does not name its type, as
    /// `impl Alias` does. Forming the target gives their key.
    unkeyed: HashMap<NameId, Vec<Candidate>>,
    keys: HashMap<DefId, Key>,
    /// Formed headers. While headers are being prepared, a header comes
    /// from the readiness table instead.
    headers: HashMap<u32, (Owner, Header)>,
    published: Vec<Key>,
    active: HashSet<Key>,
    members: HashMap<DefId, Member>,
    declared: Vec<DefId>,
}

impl EarlyMethods {
    fn insert(&mut self, key: Key, candidate: Candidate) {
        self.keys.insert(candidate.def, key);
        self.pending.entry(key).or_default().push(candidate);
    }
}

impl Associated {
    fn inherent_functions<'a>(
        &'a self,
        checker: &'a Checker<'_>,
    ) -> impl Iterator<Item = (Candidate, NameId)> + 'a {
        checker
            .graph
            .definitions
            .locals()
            .filter(|(_, def)| def.kind == Kind::Function)
            .filter_map(|(index, def)| {
                let &owner = self.scopes.get(&def.scope)?;
                let kind = self.inventory.owners[owner as usize].kind;
                matches!(kind, OwnerKind::Inherent).then_some((
                    Candidate {
                        def: DefId::new(index),
                        owner,
                    },
                    def.name,
                ))
            })
    }

    /// Whether a constant formed by an impl header can call one of the
    /// crate's inherent methods, so that headers must be formed on demand.
    pub(super) fn needs_early_methods(&self, checker: &Checker<'_>, const_formation: bool) -> bool {
        checker.for_lowir && const_formation && self.inherent_functions(checker).next().is_some()
    }

    // An impl header can itself need a constant that calls an inherent const
    // method, as `impl Iso8601<DEFAULT>` does after
    // `const DEFAULT: u128 = Config::DEFAULT.encode();`. Key each method by its
    // impl's written target, and form that impl's header when it is called.
    pub(super) fn reserve_header_methods(&self, checker: &mut Checker<'_>) -> Result<()> {
        let mut work = EarlyMethods::default();
        for (candidate, name) in self.inherent_functions(checker) {
            let owner = self.inventory.owners[candidate.owner as usize];
            if let Some(head) = written_nominal(checker, owner.self_def)? {
                work.insert((head, name), candidate);
            } else {
                work.unkeyed.entry(name).or_default().push(candidate);
            }
        }
        checker.early_inherent = Some(Box::new(work));
        Ok(())
    }

    // A type-level constant of any crate can call an inherent const method
    // before the associated tables are finished, as in
    // `Range<{ Date::MIN.day() }>`. Once every header is formed, key the
    // methods that no header constant has declared by their impl's target.
    pub(super) fn reserve_early_methods(&self, checker: &mut Checker<'_>) {
        let Some(mut work) = checker.early_inherent.take() else {
            return;
        };
        work.pending.clear();
        work.unkeyed.clear();
        work.keys.clear();
        let types = &checker.typed.types;
        for (candidate, name) in self.inherent_functions(checker) {
            let Some(header) = &self.headers[candidate.owner as usize] else {
                continue;
            };
            let Some(head) = inherent_head(checker.graph, types, types.get(header.target)) else {
                continue;
            };
            work.keys.insert(candidate.def, (head, name));
            if work.members.contains_key(&candidate.def) {
                continue;
            }
            let owner = self.inventory.owners[candidate.owner as usize];
            work.headers
                .entry(candidate.owner)
                .or_insert_with(|| (owner, header.clone()));
            work.pending
                .entry((head, name))
                .or_default()
                .push(candidate);
        }
        if !work.pending.is_empty() || !work.members.is_empty() {
            checker.early_inherent = Some(work);
        }
    }

    pub(super) fn finish_early_methods(&mut self, checker: &mut Checker<'_>) {
        let Some(work) = checker.early_inherent.take() else {
            return;
        };
        for key in work.published {
            checker.inherent.names.remove(&key);
        }
        self.inventory
            .members
            .extend(work.declared.into_iter().map(|def| work.members[&def]));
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
        self.key_early_methods(site, self.graph.def(def).name)?;
        let Some(key) = self
            .early_inherent
            .as_ref()
            .and_then(|work| work.keys.get(&def).copied())
        else {
            return Ok(());
        };
        self.require_early_methods(site, key)
    }

    /// Forms the target of every impl that may define a method `name` but
    /// whose written target does not name its type.
    fn key_early_methods(&mut self, site: Site, name: NameId) -> Result<()> {
        let Some(candidates) = self
            .early_inherent
            .as_mut()
            .and_then(|work| work.unkeyed.remove(&name))
        else {
            return Ok(());
        };
        for candidate in candidates {
            let target = self.require_method_target(site, candidate.owner as usize)?;
            let types = &self.typed.types;
            let head =
                target.and_then(|target| inherent_head(self.graph, types, types.get(target)));
            let work = self
                .early_inherent
                .as_mut()
                .ok_or(Missing("early inherent method table"))?;
            // The header being formed has no target yet.
            if let Some(head) = head {
                work.insert((head, name), candidate);
            } else {
                work.unkeyed.entry(name).or_default().push(candidate);
            }
        }
        Ok(())
    }

    pub(in crate::names::types) fn require_early_methods(
        &mut self,
        site: Site,
        key: Key,
    ) -> Result<()> {
        self.key_early_methods(site, key.1)?;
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
            let formed = self
                .early_inherent
                .as_ref()
                .ok_or(Missing("early inherent method table"))?
                .headers
                .get(&slot)
                .cloned();
            let Some((owner, header)) = (match formed {
                Some(formed) => Some(formed),
                None => self.require_method_header(site, slot as usize)?,
            }) else {
                continue;
            };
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
