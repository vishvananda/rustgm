use crate::names::types::FactResult;
use std::hash::BuildHasher;
use std::ops::Range;

use super::{
    AggregateOp, Body, ClosureId, DefId, HashMap, HashSet, Kind, Missing, NonZeroU32, Operation,
    PendingOp, Region, Result, Scope, Site, Syntax, Term, UNIT, UnaryOp, Value, signature,
};
use crate::arena_index::ArenaIndex;

pub(in crate::names::types::body) struct Lexical<'a> {
    pub(super) id: ClosureId,
    pub(super) source: Site,
    pub(super) body: Site,
    pub(super) locals: &'a HashMap<DefId, Term>,
    pub(super) enclosing: Option<&'a Self>,
    pub(super) inherited_slots: u32,
    pub(super) signature: &'a Scope,
    pub(super) regions: &'a signature::CapturedRegions,
    pub(super) result_slots: Range<NonZeroU32>,
}

#[derive(Default)]
pub(in crate::names::types) struct WildcardCaptures {
    formations: HashMap<Site, Mentions>,
    fields: Vec<AggregateOp>,
    routes: HashMap<Site, Vec<Route>>,
    routed: crate::fasthash::HashSet<(Site, Route)>,
    elided_places: HashSet<Site>,
    hash: crate::fasthash::Build,
}

#[derive(Default)]
struct Mentions {
    places: Vec<Mention>,
    index: Option<Box<ArenaIndex<usize>>>,
}

#[derive(Clone, Eq, Hash, PartialEq)]
pub(super) struct Route {
    pub(super) formation: Site,
    pub(super) root: DefId,
    pub(super) fields: Range<u32>,
}

struct Mention {
    root: DefId,
    fields: Range<u32>,
}

impl Mention {
    fn fields<'a>(&self, storage: &'a [AggregateOp]) -> &'a [AggregateOp] {
        &storage[self.fields.start as usize..self.fields.end as usize]
    }
}

impl WildcardCaptures {
    pub(super) fn elide_place(&mut self, site: Site) -> bool {
        self.elided_places.insert(site)
    }

    pub(in crate::names::types) fn elides_place(&self, site: Site) -> bool {
        self.elided_places.contains(&site)
    }

    pub(super) fn insert(
        &mut self,
        source: Site,
        root: DefId,
        fields: &[AggregateOp],
    ) -> FactResult<Range<u32>> {
        const INDEX_THRESHOLD: usize = 7;
        let mentions = self.formations.entry(source).or_default();
        let same = |place: &Mention| place.root == root && place.fields(&self.fields) == fields;
        let hash = |place: &Mention| self.hash.hash_one((place.root, place.fields(&self.fields)));
        if let Some(index) = &mut mentions.index {
            let key = self.hash.hash_one((root, fields));
            if let Some(&i) = index.find(key, |&i| same(&mentions.places[i])) {
                return Ok(mentions.places[i].fields.clone());
            }
            index.insert_unique(key, mentions.places.len(), |&i| hash(&mentions.places[i]));
        } else {
            if let Some(found) = mentions.places.iter().find(|place| same(place)) {
                return Ok(found.fields.clone());
            }
            if mentions.places.len() == INDEX_THRESHOLD {
                let mut index = ArenaIndex::new();
                for (i, place) in mentions.places.iter().enumerate() {
                    index.insert_unique(hash(place), i, |&i| hash(&mentions.places[i]));
                }
                let key = self.hash.hash_one((root, fields));
                index.insert_unique(key, mentions.places.len(), |&i| hash(&mentions.places[i]));
                mentions.index = Some(Box::new(index));
            }
        }
        let first = crate::source::output_index(self.fields.len())?;
        self.fields.extend_from_slice(fields);
        let range = first..crate::source::output_index(self.fields.len())?;
        mentions.places.push(Mention {
            root,
            fields: range.clone(),
        });
        Ok(range)
    }

    pub(in crate::names::types) fn places(
        &self,
        source: Site,
    ) -> impl Iterator<Item = (DefId, &[AggregateOp])> {
        self.formations
            .get(&source)
            .into_iter()
            .flat_map(|mentions| &mentions.places)
            .map(|place| (place.root, place.fields(&self.fields)))
    }

    pub(super) fn take_routes(&mut self, owner: Site) -> Vec<Route> {
        self.routes.remove(&owner).unwrap_or_default()
    }

    pub(in crate::names::types) fn stored_fields(&self, range: Range<u32>) -> &[AggregateOp] {
        &self.fields[range.start as usize..range.end as usize]
    }

    pub(super) fn route(
        &mut self,
        mut current: &Lexical<'_>,
        owner: Site,
        root: DefId,
        fields: Range<u32>,
    ) {
        while current.source != owner {
            let Some(enclosing) = current.enclosing else {
                break;
            };
            if !self.route_between(enclosing.source, current.source, root, fields.clone()) {
                break;
            }
            current = enclosing;
        }
    }

    fn route_between(
        &mut self,
        owner: Site,
        formation: Site,
        root: DefId,
        fields: Range<u32>,
    ) -> bool {
        let route = Route {
            formation,
            root,
            fields,
        };
        if !self.routed.insert((owner, route.clone())) {
            return false;
        }
        self.routes.entry(owner).or_default().push(route);
        true
    }

    pub(in crate::names::types) fn release_indexes(&mut self) {
        self.routes = HashMap::default();
        self.routed = crate::fasthash::HashSet::default();
        for mentions in self.formations.values_mut() {
            mentions.index = None;
        }
    }
}

impl Body<'_, '_> {
    pub(super) fn record_resumable_mention(&mut self, root: DefId) -> FactResult<()> {
        let (current, _) = self
            .suspension
            .block_capture()
            .ok_or(Missing("resumable block capture"))?;
        let graph = self.checker.graph;
        let boundaries = self
            .enclosing_resumables
            .get()
            .into_iter()
            .flatten()
            .copied();
        let mut sites = boundaries
            .filter(|&def| Self::outside_resumable(graph, root, def))
            .chain([current])
            .map(|def| graph.def(def).source_site());
        let outer = sites.next().ok_or(Missing("resumable capture site"))??;
        let lexical = self
            .closure_lexical
            .as_ref()
            .filter(|_| !self.scratch.locals.contains_key(&root));
        let mut owner = lexical;
        while let Some(enclosing) = owner.and_then(|body| {
            (!body.locals.contains_key(&root))
                .then_some(body.enclosing)
                .flatten()
        }) {
            owner = Some(enclosing);
        }
        let mentions = self
            .checker
            .typed
            .closure_mentions
            .get_or_insert_with(Box::default);
        let fields = mentions.insert(
            owner.map_or(outer, |body| body.source),
            root,
            &self.scratch.wildcard_fields,
        )?;
        if let (Some(lexical), Some(owner)) = (lexical, owner) {
            mentions.route(lexical, owner.source, root, fields.clone());
            mentions.route_between(lexical.source, outer, root, fields.clone());
        }
        let mut parent = outer;
        for site in sites {
            let site = site?;
            mentions.route_between(parent, site, root, fields.clone());
            parent = site;
        }
        Ok(())
    }

    fn wildcard_root(&self, initializer: Site) -> Option<(Site, DefId)> {
        if self.closure_lexical.is_none() && self.suspension.block_capture().is_none() {
            return None;
        }
        // Before disjoint captures, even a wildcard mention captures
        // the whole outer binding. Keep it in normal capture analysis.
        if let Some(lexical) = self.closure_lexical.as_ref()
            && self
                .checker
                .graph
                .edition_at(lexical.source.file, self.checker.span(lexical.source).start)
                < crate::edition::Edition::E2021
        {
            return None;
        }
        let mut place = self.transparent(initializer);
        loop {
            place = match self.checker.syntax(place) {
                Syntax::Field(base, _) | Syntax::Unary(UnaryOp::Deref, base) => {
                    self.transparent(place.child(base))
                }
                Syntax::Name | Syntax::Path(..) => break,
                _ => return None,
            };
        }
        let &root = self.checker.references.get(&place)?;
        let kind = self.checker.graph.def(root).kind;
        matches!(kind, Kind::Local | Kind::Parameter).then_some((place, root))
    }

    pub(in crate::names::types::body) fn capture_wildcard_mention(
        &mut self,
        statement: Site,
        initializer: Site,
        annotation: Option<Site>,
        reachable: bool,
    ) -> Result<Option<Value>> {
        let Some((place, root)) = self.wildcard_root(initializer) else {
            return Ok(None);
        };
        let resumable = self.resumable_capture(root);
        let (term, source, inherited_slots) = if resumable.is_some()
            && let Some(&term) = self.scratch.locals.get(&root)
        {
            (term, None, u32::MAX)
        } else if !self.scratch.locals.contains_key(&root)
            && let Some((term, source, slots)) = self.lexical_mention(root)
        {
            (term, Some(source), slots)
        } else {
            return Ok(None);
        };
        let annotation = annotation
            .map(|site| self.mention_annotation(site, initializer))
            .transpose()?;
        let first = self.scratch.operations.len();
        let deref_steps = self.scratch.deref_steps.len();
        if source.is_some()
            && self.checker.for_lowir
            && self
                .checker
                .graph
                .role(crate::names::source_bindings::Role::Deref)
                .is_some()
        {
            // A dereference method evaluates its receiver even if the pattern
            // discards the place. Prepare a view without requiring a capture.
            self.lexical_capture(place, root)?;
        }
        self.wildcard_upvar = Some((root, term));
        let value = self.expression_in_context(initializer, annotation, reachable, true);
        self.wildcard_upvar = None;
        let value = value?;
        if value.diverges {
            return Ok(Some(value));
        }
        if let Some(expected) = annotation {
            self.check_mention_annotation(initializer, value.term, expected, inherited_slots)?;
        }
        if self.scratch.deref_steps.len() != deref_steps {
            return Ok(Some(Value::new(UNIT)));
        }
        // Only the projected place is checked at formation. Following a
        // reference for a wildcard requires its initialized pointer, but
        // produces no value from the referent.
        let fields = &mut self.scratch.wildcard_fields;
        fields.clear();
        for &(site, operation) in &self.scratch.operations[first..] {
            if self.checker.typed.autoderefs.contains_key(&site)
                || matches!(operation, PendingOp::Known(Operation::Dereference(_)))
            {
                break;
            }
            if let PendingOp::Known(Operation::Aggregate(field)) = operation {
                fields.push(field);
            }
        }
        if resumable.is_some() {
            self.record_resumable_mention(root)?;
        } else {
            let source = source.ok_or(Missing("closure capture source"))?;
            let mentions = self
                .checker
                .typed
                .closure_mentions
                .get_or_insert_with(Box::default);
            let fields = mentions.insert(source, root, fields)?;
            mentions.route(
                self.closure_lexical
                    .as_ref()
                    .ok_or(Missing("closure lexical scope"))?,
                source,
                root,
                fields,
            );
        }
        self.scratch
            .operations
            .push((statement, PendingOp::Known(Operation::ClosureMention)));
        Ok(Some(Value::new(UNIT)))
    }

    fn lexical_mention(&self, root: DefId) -> Option<(Term, Site, u32)> {
        let mut lexical = self.closure_lexical.as_ref()?;
        let mut slots = lexical.inherited_slots;
        loop {
            if let Some(&term) = lexical.locals.get(&root) {
                return Some((term, lexical.source, slots));
            }
            if let Some(enclosing) = lexical.enclosing {
                lexical = enclosing;
                slots = slots.min(lexical.inherited_slots);
            } else {
                return self.checker.typed.definitions[root.index()]
                    .map(|ty| (ty.into(), lexical.source, slots));
            }
        }
    }

    fn mention_annotation(&mut self, site: Site, initializer: Site) -> Result<Term> {
        let first = self.scratch.local_projections.pending.as_deref().map_or(
            0,
            crate::names::types::declarations::traits::projections::LocalProjections::request_count,
        );
        let ty = self.local_annotation(site)?;
        if let Some(work) = &mut self.scratch.local_projections.pending {
            work.record_initializer(first, initializer)?;
        }
        Ok(ty)
    }

    fn check_mention_annotation(
        &mut self,
        source: Site,
        actual: Term,
        expected: Term,
        inherited_slots: u32,
    ) -> Result<()> {
        let typed = &mut self.checker.typed;
        let terms = &mut self.scratch.terms;
        let expected_ty = terms.root(expected).concrete();
        if !expected_ty
            .is_some_and(|ty| !typed.types.has_regions(ty) && !typed.types.contains_projection(ty))
        {
            let actual_ty = terms
                .finish_known(&mut typed.types, actual)
                .map_err(|failure| self.checker.error(source, failure.message()))?;
            // Inference slots on the mentioned place belong to the body
            // that owns it. Only imported universals are usable here.
            let walk = &mut self.scratch.region_types;
            if actual_ty.is_none_or(|ty| {
                walk.any_free_region(&self.checker.typed, ty, |region| match region {
                    Region::Static | Region::Erased => false,
                    Region::Bound { depth: 0, index } => index >= inherited_slots,
                    _ => true,
                })
            }) || walk.exhausted
            {
                return Err(self.checker.error(
                    source,
                    "closure wildcard annotation requires a lifetime from its enclosing body",
                ));
            }
        }
        self.coerce(actual, expected, source, source)
    }
}
