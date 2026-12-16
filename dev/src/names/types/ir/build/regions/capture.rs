use super::{HashMap, Range, Region, RegionFact, Shape, Site, TypedCrate};
use crate::names::types::declarations::generics::Argument;
use crate::names::types::{RegionCoercion, regions::nominals::INVARIANT};

#[derive(Default)]
pub(super) struct Origins {
    captures: HashMap<Site, Captures>,
    children: Vec<Site>,
}

impl Origins {
    pub(super) fn collect(&mut self, fact: RegionFact) {
        if let RegionFact::ClosureCapture {
            body,
            enclosing,
            slot,
            origin,
        } = fact
        {
            self.captures
                .entry(body)
                .or_insert_with(|| {
                    self.children.push(body);
                    Captures {
                        enclosing,
                        origins: Vec::new(),
                    }
                })
                .origins
                .push((slot, RegionFact::unpack_region(origin)));
        }
    }
    pub(super) fn inherited_equalities(
        self,
        typed: &TypedCrate,
        bodies: &HashMap<Site, (u32, Range<usize>)>,
    ) -> HashMap<Site, Vec<RegionFact>> {
        let mut work = Work {
            typed,
            bodies,
            captures: self.captures,
            owners: HashMap::default(),
            inherited: HashMap::default(),
        };
        for child in self.children {
            work.import(child);
        }
        work.inherited
    }
}

struct Captures {
    enclosing: Site,
    origins: Vec<(u32, Region)>,
}

struct Work<'a> {
    typed: &'a TypedCrate,
    bodies: &'a HashMap<Site, (u32, Range<usize>)>,
    captures: HashMap<Site, Captures>,
    owners: HashMap<Site, Equations>,
    inherited: HashMap<Site, Vec<RegionFact>>,
}

impl Work<'_> {
    fn import(&mut self, body: Site) {
        let Some(Captures { enclosing, origins }) = self.captures.remove(&body) else {
            return;
        };
        let equations = if let Some(equations) = self.owners.get_mut(&enclosing) {
            equations
        } else {
            self.import(enclosing);
            let mut equations = Equations::default();
            let facts = self
                .bodies
                .get(&enclosing)
                .map_or(&[][..], |(_, range)| &self.typed.regions[range.clone()]);
            let variables = facts
                .iter()
                .filter(|fact| matches!(fact, RegionFact::Variable { .. }))
                .count();
            // Only the parent's lexical and body-local lifetimes can
            // identify captured storage. Exclude nested binders and witnesses.
            let local = |region| match region {
                Region::Bound { depth: 0, .. } => true,
                Region::Pending(id) => id.get() as usize <= variables,
                _ => false,
            };
            let mut pairs = Vec::new();
            let mut seen = crate::fasthash::HashSet::default();
            for &fact in facts
                .iter()
                .chain(self.inherited.get(&enclosing).into_iter().flatten())
            {
                match fact {
                    RegionFact::Equal { regions, .. } => {
                        let [left, right] = RegionFact::equality_regions(regions);
                        if local(left) && local(right) {
                            equations.join(left, right);
                        }
                    }
                    RegionFact::Coercion {
                        actual,
                        expected,
                        kind:
                            RegionCoercion::CallInput
                            | RegionCoercion::SameShape
                            | RegionCoercion::ArrayToSlice
                            | RegionCoercion::Reborrow
                            | RegionCoercion::LocalInput,
                        ..
                    } => {
                        if actual != expected {
                            pairs.push((actual, expected));
                        }
                    }
                    RegionFact::ClosureReceiver { lexical, input, .. } => {
                        let bound = |index| Region::Bound { depth: 0, index };
                        equations.join(bound(lexical), bound(input));
                    }
                    _ => {}
                }
            }
            // A nested type can carry its own invariant lifetime even
            // through a covariant container. Visit each distinct pair once.
            let types = &self.typed.types;
            while let Some((left, right)) = pairs.pop() {
                if left == right || !types.has_regions(left) || !types.has_regions(right) {
                    continue;
                }
                let (def, a, b, args, other_args) = match (types.get(left), types.get(right)) {
                    (Shape::Reference(_, _, x), Shape::Reference(_, _, y))
                    | (
                        Shape::Slice(x) | Shape::Array(x, _) | Shape::DependentArray(x, _),
                        Shape::Slice(y),
                    )
                    | (Shape::Array(x, _), Shape::Array(y, _))
                    | (Shape::DependentArray(x, _), Shape::DependentArray(y, _)) => {
                        pairs.push((x, y));
                        continue;
                    }
                    (
                        Shape::Aggregate(definition, _, left_regions, left_args),
                        Shape::Aggregate(other, _, right_regions, right_args),
                    ) if definition == other => (
                        definition,
                        left_regions,
                        right_regions,
                        left_args,
                        right_args,
                    ),
                    _ => continue,
                };
                let Some(nominal) = self.typed.contracts.nominals.get(&def) else {
                    continue;
                };
                if a != b {
                    for ((&x, &y), &variance) in types
                        .region_lists
                        .get(a)
                        .iter()
                        .zip(types.region_lists.get(b))
                        .zip(&nominal.variance)
                    {
                        if variance == INVARIANT && local(x) && local(y) {
                            equations.join(x, y);
                        }
                    }
                }
                if args != other_args && seen.insert((left, right)) {
                    for ((&x, &y), &variance) in types
                        .arguments
                        .get(args)
                        .iter()
                        .zip(types.arguments.get(other_args))
                        .zip(&nominal.argument_variance)
                    {
                        if variance != 0
                            && let (Argument::Type(x), Argument::Type(y)) = (x, y)
                        {
                            pairs.push((x.canonical_type(), y.canonical_type()));
                        }
                    }
                }
            }
            self.owners.entry(enclosing).or_insert(equations)
        };
        let mut representatives = HashMap::default();
        for (input, origin) in origins {
            let Some(origin) = equations.root(origin) else {
                continue;
            };
            match representatives.entry(origin) {
                std::collections::hash_map::Entry::Vacant(entry) => {
                    entry.insert(input);
                }
                std::collections::hash_map::Entry::Occupied(entry) => {
                    // The enclosing proof checks these equations. Each
                    // imported slot is universal only within this child.
                    self.inherited
                        .entry(body)
                        .or_default()
                        .push(RegionFact::ClosureReceiver {
                            body,
                            lexical: *entry.get(),
                            input,
                        });
                }
            }
        }
    }
}

#[derive(Default)]
struct Equations(HashMap<Region, (Region, u8)>);

impl Equations {
    fn root(&mut self, region: Region) -> Option<Region> {
        let mut current = region;
        let mut parent = self.0.get(&current)?.0;
        while parent != current {
            let next = self.0[&parent].0;
            self.0.get_mut(&current)?.0 = next;
            current = next;
            parent = self.0[&current].0;
        }
        Some(current)
    }

    fn join(&mut self, left: Region, right: Region) {
        let left = self.root(left).unwrap_or(left);
        let right = self.root(right).unwrap_or(right);
        if left == right {
            return;
        }
        let rank = |region| self.0.get(&region).map_or(0, |entry| entry.1);
        let (mut a, mut b) = (rank(left), rank(right));
        let (mut left, mut right) = (left, right);
        if a < b {
            std::mem::swap(&mut a, &mut b);
            std::mem::swap(&mut left, &mut right);
        }
        self.0.insert(left, (left, a + u8::from(a == b)));
        self.0.insert(right, (left, b));
    }
}
