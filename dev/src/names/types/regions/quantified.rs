use super::substitute::{Substituter, shift};
use super::{
    DefId, Graph, HashMap, NonZeroU32, Predicate, Region, Result, Site, TypedCrate, Types,
};
use crate::names::types::declarations::generics::{Argument, substitute::Substitute};

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(in crate::names::types) struct Id(pub u32);

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(in crate::names::types) struct Clause {
    pub regions: u32,
    pub predicate: Predicate,
}

#[derive(Default)]
pub(in crate::names::types) struct Arena {
    pub clauses: Vec<Clause>,
    ids: HashMap<Clause, Id>,
}

impl TypedCrate {
    pub(in crate::names::types) fn quantified(&self, id: Id) -> Clause {
        self.contracts.quantifiers.as_ref().unwrap().clauses[id.0 as usize]
    }

    pub(in crate::names::types) fn quantified_id(&self, clause: Clause) -> Option<Id> {
        self.contracts
            .quantifiers
            .as_ref()?
            .ids
            .get(&clause)
            .copied()
    }

    pub(in crate::names::types) fn intern_quantified(&mut self, clause: Clause) -> Predicate {
        let arena = self.contracts.quantifiers.get_or_insert_with(Box::default);
        let id = *arena.ids.entry(clause).or_insert_with(|| {
            self.types.publication_revision += 1;
            let id = Id(arena.clauses.len() as u32);
            arena.clauses.push(clause);
            id
        });
        Predicate::ForAll(id)
    }
}

#[derive(Default)]
pub(in crate::names::types) struct Instantiation {
    len: usize,
    inline: [Option<Region>; 4],
    overflow: Vec<Option<Region>>,
}

impl Instantiation {
    pub(in crate::names::types) fn copy_from(&mut self, other: &Self) {
        self.reset(other.len as u32);
        self.inline
            .get_mut(..self.len)
            .unwrap_or(&mut self.overflow)
            .copy_from_slice(other.bindings());
    }

    pub(in crate::names::types) fn bindings(&self) -> &[Option<Region>] {
        self.inline.get(..self.len).unwrap_or(&self.overflow)
    }

    pub(in crate::names::types) fn reset(&mut self, count: u32) {
        self.len = count as usize;
        if let Some(slots) = self.inline.get_mut(..self.len) {
            slots.fill(None);
        } else {
            self.overflow.clear();
            self.overflow.resize(self.len, None);
        }
    }

    pub(in crate::names::types) fn bind(&mut self, formal: Region, actual: Region) -> Region {
        self.bind_at(formal, actual, 0)
    }

    pub(in crate::names::types) fn bind_at(
        &mut self,
        formal: Region,
        actual: Region,
        ambient: u32,
    ) -> Region {
        match formal {
            Region::Bound { depth: 0, index } => {
                let slots = self
                    .inline
                    .get_mut(..self.len)
                    .unwrap_or(&mut self.overflow);
                *slots[index as usize].get_or_insert(actual)
            }
            Region::Bound { depth, index } => Region::Bound {
                depth: depth - 1 + ambient,
                index,
            },
            _ => formal,
        }
    }

    pub(in crate::names::types) fn result_region(
        &self,
        region: Region,
        (nested, ambient): (u32, u32),
    ) -> Region {
        match region {
            Region::Bound { depth, index } if depth == nested => shift(
                self.bindings()[index as usize].unwrap_or(Region::Static),
                nested,
            ),
            Region::Bound { depth, index } if depth > nested => Region::Bound {
                depth: depth - 1 + ambient,
                index,
            },
            _ => region,
        }
    }
}

impl Clause {
    pub(in crate::names::types) fn retain_declaration_instances(
        self,
        types: &mut Types,
        scratch: &mut Substituter,
        lifetimes: &mut Vec<Region>,
    ) {
        // The declaration's canonical and static views are local to the
        // written binder. The conformance proof opens its own rigid slots.
        lifetimes.clear();
        lifetimes.extend(
            (1..=self.regions).map(|index| Region::Pending(NonZeroU32::new(index).unwrap())),
        );
        self.open(types, scratch, lifetimes);
        self.static_instance(types, scratch, &[]);
    }

    pub(in crate::names::types) fn application_key(
        self,
        types: &mut Types,
        scratch: &mut Substituter,
        slots: &mut Vec<Option<u32>>,
    ) -> Self {
        slots.clear();
        slots.resize(self.regions as usize, None);
        let slots = std::cell::RefCell::new(slots);
        let next = std::cell::Cell::new(0);
        let predicate = rewrite(
            types,
            scratch,
            self.predicate,
            &|region, nesting| match region {
                Region::Bound { depth, index } if depth == nesting => {
                    let mut slots = slots.borrow_mut();
                    let index = *slots[index as usize].get_or_insert_with(|| {
                        let index = next.get();
                        next.set(index + 1);
                        index
                    });
                    Region::Bound { depth, index }
                }
                _ => region,
            },
        );
        Self {
            regions: next.get(),
            predicate,
        }
    }

    pub(in crate::names::types) fn projects_result(self, types: &Types) -> bool {
        match self.predicate {
            Predicate::Type(ty, _) => types.contains_projection(ty),
            Predicate::ProjectionEq(..) => true,
            _ => false,
        }
    }

    pub(in crate::names::types) fn apply_projection_bound<'a>(
        self,
        substitute: Substitute<'a, impl Fn(DefId) -> Option<Argument>>,
        scratch: &mut crate::names::types::declarations::generics::substitute::Scratch,
        lifetimes: &'a [Region],
    ) -> Result<Predicate> {
        substitute
            .with_region_arguments(lifetimes)
            .with_reversed_tuples(true)
            .reuse(scratch, |substitute| {
                let apply = |substitute: &mut Substitute<'_, _>, ty| {
                    let term = substitute.apply(ty)?;
                    substitute.finish_term(term)
                };
                match self.predicate {
                    Predicate::Type(ty, target) => {
                        let region = super::substitute::Substitution {
                            arguments: lifetimes,
                            captures: &[],
                            remove_binder: true,
                        };
                        Ok(Predicate::Type(
                            apply(substitute, ty)?,
                            region.region(target, 0),
                        ))
                    }
                    Predicate::ProjectionEq(left, right) => {
                        let right = apply(substitute, right)?;
                        let left = apply(substitute, left)?;
                        Ok(Predicate::ProjectionEq(left, right))
                    }
                    Predicate::Capability(ty, capability, cause) => Ok(Predicate::Capability(
                        apply(substitute, ty)?,
                        capability,
                        cause,
                    )),
                    _ => unreachable!(),
                }
            })
    }

    pub(in crate::names::types) fn independent(
        self,
        types: &mut Types,
        scratch: &mut Substituter,
    ) -> Option<Predicate> {
        let checkpoint = types.checkpoint();
        let local = std::cell::Cell::new(false);
        let predicate = rewrite(
            types,
            scratch,
            self.predicate,
            &|region, nesting| match region {
                Region::Bound { depth, .. } if depth == nesting => {
                    local.set(true);
                    region
                }
                Region::Bound { depth, index } if depth > nesting => Region::Bound {
                    depth: depth - 1,
                    index,
                },
                _ => region,
            },
        );
        if local.get() {
            types.rewind(checkpoint);
            None
        } else {
            Some(predicate)
        }
    }

    pub(in crate::names::types) fn open(
        self,
        types: &mut Types,
        scratch: &mut Substituter,
        lifetimes: &[Region],
    ) -> Predicate {
        self.open_with_captures(types, scratch, lifetimes, false)
    }

    pub(in crate::names::types) fn static_instance(
        self,
        types: &mut Types,
        scratch: &mut Substituter,
        captures: &[Region],
    ) -> Predicate {
        rewrite(
            types,
            scratch,
            self.predicate,
            &|region, nesting| match region {
                Region::Bound { depth, .. } if depth == nesting => Region::Static,
                Region::Bound { depth, index } if depth > nesting => {
                    if depth == nesting + 1
                        && let Some(&capture) = captures.get(index as usize)
                    {
                        shift(capture, nesting)
                    } else {
                        Region::Bound {
                            depth: depth - 1,
                            index,
                        }
                    }
                }
                _ => region,
            },
        )
    }

    pub(in crate::names::types) fn open_with_captures(
        self,
        types: &mut Types,
        scratch: &mut Substituter,
        lifetimes: &[Region],
        retain_captures: bool,
    ) -> Predicate {
        debug_assert_eq!(self.regions as usize, lifetimes.len());
        rewrite(
            types,
            scratch,
            self.predicate,
            &|region, nesting| match region {
                Region::Bound { depth, index } if depth == nesting => {
                    shift(lifetimes[index as usize], nesting)
                }
                Region::Bound { depth, index } if depth > nesting && !retain_captures => {
                    Region::Bound {
                        depth: depth - 1,
                        index,
                    }
                }
                _ => region,
            },
        )
    }

    pub(in crate::names::types) fn substitute_outer(
        &mut self,
        types: &mut Types,
        scratch: &mut Substituter,
        lifetimes: &[Region],
    ) {
        if lifetimes.is_empty() {
            return;
        }
        self.predicate = rewrite(
            types,
            scratch,
            self.predicate,
            &|region, nesting| match region {
                Region::Bound { depth, index } if depth == nesting + 1 => lifetimes
                    .get(index as usize)
                    .map_or(region, |&value| shift(value, depth)),
                _ => region,
            },
        );
    }

    pub(in crate::names::types) fn substitute_arguments(
        &mut self,
        types: &mut Types,
        terms: &mut super::super::terms::Terms,
        graph: &Graph,
        source: Site,
        argument: impl Fn(DefId) -> Option<Argument>,
    ) -> Result<()> {
        self.predicate = Substitute::new(types, terms, graph, source, argument)
            .apply_quantified_predicate(self.predicate)?;
        Ok(())
    }
}

pub(in crate::names::types) fn rewrite(
    types: &mut Types,
    scratch: &mut Substituter,
    predicate: Predicate,
    map: &impl Fn(Region, u32) -> Region,
) -> Predicate {
    scratch.reset();
    let result = match predicate {
        Predicate::Trait(goal) => Predicate::Trait(scratch.application(types, goal, map)),
        Predicate::Region(left, right) => Predicate::Region(map(left, 0), map(right, 0)),
        Predicate::Type(ty, region) => {
            Predicate::Type(scratch.rewrite(types, ty, 0, map), map(region, 0))
        }
        Predicate::Capability(ty, cap, cause) => {
            Predicate::Capability(scratch.rewrite(types, ty, 0, map), cap, cause)
        }
        Predicate::ProjectionEq(left, right) => Predicate::ProjectionEq(
            scratch.rewrite(types, left, 0, map),
            scratch.rewrite(types, right, 0, map),
        ),
        Predicate::WellFormed(ty) => Predicate::WellFormed(scratch.rewrite(types, ty, 0, map)),
        Predicate::ForAll(_) => unreachable!(),
    };
    scratch.reset();
    result
}
