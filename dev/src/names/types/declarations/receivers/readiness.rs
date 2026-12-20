use super::super::traits::{
    Application, Goal, HeaderPredicateShapes, HeaderResultInputs, compatible_arguments,
    selection::{Head, closed_arguments, exact_arguments},
};
use super::{
    Argument, Associated, Checker, DefId, HashMap, HashSet, Header, ItemKind, Kind, List, Missing,
    NEVER, NameId, Owner, OwnerKind, Result, Shape, Site, Syntax, Term, Terms, TypeFlavor, TypeId,
    Types, closed_shape,
};
use crate::names::source_bindings::Role;
use crate::names::types::FactResult;
use std::collections::BTreeSet;
use std::ops::Bound::{Excluded, Unbounded};

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Bucket {
    Trait(DefId, Head),
    TraitTarget(DefId, TypeId),
    TraitApplication(Application),
    TraitBySubject(DefId, TypeId),
    TraitByHead(DefId, Head),
    TraitByHeadArguments(DefId, Head, List, bool),
    TraitByHeadOpen(DefId, Head, bool),
    Inherent(Head, NameId),
    InherentTarget(TypeId, NameId),
    InherentByNominal(Head, NameId),
}

#[derive(Clone, Copy)]
enum HeadIndex {
    All,
    Arguments,
    OpenSubjectArguments,
}

impl HeadIndex {
    const ALL: [Self; 3] = [Self::All, Self::Arguments, Self::OpenSubjectArguments];
}

pub(in crate::names::types) struct Readiness {
    owners: Vec<Entry>,
    headers: Vec<Option<Header>>,
    pending: Option<HashMap<Bucket, Pending>>,
    indexed_heads: [bool; 3],
    constants: HashSet<DefId>,
    inherent: HashMap<DefId, Vec<(NameId, DefId)>>,
    inherent_exact: HashSet<(TypeId, NameId)>,
    prepared_inherent_targets: HashSet<(DefId, NameId)>,
    depth: u8,
    revision: usize,
    pub(in crate::names::types::declarations) predicate_shapes: Option<Box<HeaderPredicateShapes>>,
}

struct Entry {
    owner: Owner,
    state: State,
    head: Head,
    target: Option<TypeId>,
    application: Option<Application>,
}

enum Pending {
    One(DefId),
    Many(BTreeSet<DefId>),
}

impl Pending {
    fn insert(&mut self, owner: DefId) {
        match self {
            Self::One(first) => *self = Self::Many(BTreeSet::from([*first, owner])),
            Self::Many(owners) => {
                owners.insert(owner);
            }
        }
    }

    fn remove(&mut self, owner: DefId) -> bool {
        match self {
            Self::One(only) => *only == owner,
            Self::Many(owners) => {
                owners.remove(&owner);
                if let Some(&only) = owners.first().filter(|_| owners.len() == 1) {
                    *self = Self::One(only);
                }
                false
            }
        }
    }

    fn after(&self, after: Option<DefId>) -> Option<DefId> {
        match self {
            Self::One(owner) => after.is_none_or(|after| after < *owner).then_some(*owner),
            Self::Many(owners) => owners
                .range((after.map_or(Unbounded, Excluded), Unbounded))
                .next()
                .copied(),
        }
    }
}

// Lowering can demand another header at any phase. Only Complete owners
// have published both the application and its predicates to trait proof.
enum State {
    TargetPending,
    TargetActive,
    Target,
    ApplicationActive,
    Application(Option<Application>, List),
    PredicatesActive(Option<Application>),
    Complete,
}

impl Readiness {
    fn new(checker: &Checker<'_>, owners: &[Owner], constants: &[(Owner, DefId)]) -> Self {
        let mut result = Self {
            owners: owners
                .iter()
                .map(|&owner| Entry {
                    owner,
                    head: Head::Parameter,
                    target: None,
                    application: None,
                    state: State::TargetPending,
                })
                .collect(),
            headers: (0..owners.len()).map(|_| None).collect(),
            pending: None,
            indexed_heads: [false; 3],
            constants: HashSet::default(),
            inherent: HashMap::default(),
            inherent_exact: HashSet::default(),
            prepared_inherent_targets: HashSet::default(),
            depth: 0,
            revision: 0,
            predicate_shapes: None,
        };
        for &(owner, def) in constants {
            result.constants.insert(owner.self_def);
            if matches!(owner.kind, OwnerKind::Inherent) {
                let name = checker.graph.def(def).name;
                result
                    .inherent
                    .entry(owner.self_def)
                    .or_default()
                    .push((name, def));
            }
        }
        result
    }

    // Most crates finish headers in order. Build the pending index only
    // when a projection or constant asks for one before that pass finishes.
    fn index(&mut self, checker: &Checker<'_>) -> FactResult<()> {
        if self.pending.is_some() {
            return Ok(());
        }
        let mut index = HashMap::default();
        for entry in &mut self.owners {
            let owner = entry.owner;
            if matches!(entry.state, State::Complete)
                || matches!(owner.kind, OwnerKind::Trait(_) | OwnerKind::Inherent)
                    && !self.inherent.contains_key(&owner.self_def)
                || matches!(owner.kind, OwnerKind::TraitImpl(definition) if Some(definition) == checker.graph.language_drop)
            {
                continue;
            }
            let source = checker.graph.def(owner.self_def).source_site()?;
            let ItemKind::Impl { target, .. } = checker.item(source).kind else {
                unreachable!();
            };
            let head = match checker.typed.definitions[owner.self_def.index()] {
                Some(subject) => Head::of(&checker.typed.types, subject),
                None => written_head(checker, source.child(target))?,
            };
            entry.head = head;
            entry.target = checker.typed.definitions[owner.self_def.index()]
                .and_then(|ty| closed_shape(&checker.typed.types, ty));
            if let State::Application(Some(app), _) | State::PredicatesActive(Some(app)) =
                entry.state
            {
                entry.application = Some(app);
            }
            for key in entry.buckets(
                &checker.typed.types,
                self.inherent.get(&owner.self_def).map(Vec::as_slice),
            ) {
                Self::insert_pending(&mut index, key, owner.self_def);
            }
        }
        self.pending = Some(index);
        Ok(())
    }

    fn insert_pending(index: &mut HashMap<Bucket, Pending>, key: Bucket, owner: DefId) {
        use std::collections::hash_map::Entry;
        match index.entry(key) {
            Entry::Vacant(entry) => {
                entry.insert(Pending::One(owner));
            }
            Entry::Occupied(mut entry) => entry.get_mut().insert(owner),
        }
    }

    fn index_heads(&mut self, checker: &Checker<'_>, kind: HeadIndex) -> FactResult<()> {
        let indexed = &mut self.indexed_heads[kind as usize];
        if *indexed {
            return Ok(());
        }
        *indexed = true;
        let index = self
            .pending
            .as_mut()
            .ok_or(Missing("pending receiver heads"))?;
        for entry in &self.owners {
            if !matches!(entry.state, State::Complete)
                && !matches!(entry.owner.kind, OwnerKind::TraitImpl(definition)
                    if Some(definition) == checker.graph.language_drop)
                && let Some(key) = entry.head_bucket(&checker.typed.types, kind)
            {
                Self::insert_pending(index, key, entry.owner.self_def);
            }
        }
        Ok(())
    }

    fn remove_pending(index: &mut HashMap<Bucket, Pending>, key: Bucket, owner: DefId) {
        if let Some(bucket) = index.get_mut(&key)
            && bucket.remove(owner)
        {
            index.remove(&key);
        }
    }

    // Once an application is formed, its exact inputs can exclude it from
    // unrelated demands before its predicates are elaborated.
    fn update_candidate(
        &mut self,
        types: &Types,
        index: usize,
        (head, target): (Head, Option<TypeId>),
        application: Option<Application>,
        complete: bool,
    ) {
        let entry = &mut self.owners[index];
        let def = entry.owner.self_def;
        let updated = Entry {
            owner: entry.owner,
            head,
            target,
            application,
            state: State::TargetPending,
        };
        if let Some(index) = &mut self.pending {
            let members = self.inherent.get(&def).map(Vec::as_slice);
            if complete
                || entry.head != updated.head
                || entry.target != updated.target
                || entry.closed_application(types) != updated.closed_application(types)
            {
                for key in entry.buckets(types, members) {
                    Self::remove_pending(index, key, def);
                }
                if !complete {
                    for key in updated.buckets(types, members) {
                        Self::insert_pending(index, key, def);
                    }
                }
            }
            for (kind, active) in HeadIndex::ALL.into_iter().zip(self.indexed_heads) {
                if !active {
                    continue;
                }
                let old = entry.head_bucket(types, kind);
                let new = (!complete)
                    .then(|| updated.head_bucket(types, kind))
                    .flatten();
                if old != new {
                    if let Some(key) = old {
                        Self::remove_pending(index, key, def);
                    }
                    if let Some(key) = new {
                        Self::insert_pending(index, key, def);
                    }
                }
            }
        }
        entry.head = updated.head;
        entry.target = updated.target;
        entry.application = application;
    }

    fn owner_index(&self, owner: DefId) -> FactResult<usize> {
        self.owners
            .binary_search_by_key(&owner, |entry| entry.owner.self_def)
            .map_err(|_| Missing("implementation header owner"))
    }

    fn next_candidate(&self, buckets: &[Option<Bucket>], after: Option<DefId>) -> Option<DefId> {
        let index = self.pending.as_ref()?;
        buckets
            .iter()
            .flatten()
            .filter_map(|key| index.get(key))
            .filter_map(|bucket| bucket.after(after))
            .min()
    }

    fn should_index_open_arguments(&self, definition: DefId, head: Head) -> bool {
        // A first demand often moves the entire coarse bucket to exact Self
        // keys. Build the extra index only if a large open bucket remains.
        self.indexed_heads[HeadIndex::OpenSubjectArguments as usize]
            || self.pending.as_ref().is_some_and(|pending| {
                [head, Head::Parameter].into_iter().any(|head| {
                    matches!(pending.get(&Bucket::Trait(definition, head)),
                        Some(Pending::Many(owners)) if owners.len() > 4)
                })
            })
    }
}

impl Entry {
    fn head_bucket(&self, types: &Types, kind: HeadIndex) -> Option<Bucket> {
        let OwnerKind::TraitImpl(definition) = self.owner.kind else {
            return None;
        };
        if matches!(kind, HeadIndex::All) {
            return Some(Bucket::TraitByHead(definition, self.head));
        }
        let open_subject = matches!(kind, HeadIndex::OpenSubjectArguments);
        if open_subject && self.target.is_some() {
            return None;
        }
        Some(match self.application {
            Some(application) if exact_arguments(types, application.arguments) => {
                Bucket::TraitByHeadArguments(
                    definition,
                    self.head,
                    application.arguments,
                    open_subject,
                )
            }
            _ => Bucket::TraitByHeadOpen(definition, self.head, open_subject),
        })
    }

    fn closed_application(&self, types: &Types) -> Option<Application> {
        self.application
            .filter(|&app| closed_application(types, app))
    }

    fn buckets<'a>(
        &'a self,
        types: &Types,
        members: Option<&'a [(NameId, DefId)]>,
    ) -> impl Iterator<Item = Bucket> + 'a {
        let keys = match self.owner.kind {
            OwnerKind::TraitImpl(definition) => match (self.closed_application(types), self.target)
            {
                (Some(application), Some(target)) => [
                    Some(Bucket::TraitApplication(application)),
                    Some(Bucket::TraitBySubject(definition, target)),
                ],
                (_, Some(target)) => [Some(Bucket::TraitTarget(definition, target)), None],
                _ => [Some(Bucket::Trait(definition, self.head)), None],
            },
            _ => [None, None],
        };
        let head = self.head;
        let target = self.target;
        keys.into_iter()
            .flatten()
            .chain(members.into_iter().flatten().flat_map(move |&(name, _)| {
                match target {
                    Some(target) => [
                        Some(Bucket::InherentTarget(target, name)),
                        Some(Bucket::InherentByNominal(head, name)),
                    ],
                    None => [Some(Bucket::Inherent(head, name)), None],
                }
                .into_iter()
                .flatten()
            }))
    }
}

fn trait_argument_buckets(
    definition: DefId,
    head: Head,
    arguments: List,
    open_subject: bool,
) -> [Option<Bucket>; 4] {
    let blanket = (head != Head::Parameter).then_some(Head::Parameter);
    [
        Some(Bucket::TraitByHeadArguments(
            definition,
            head,
            arguments,
            open_subject,
        )),
        Some(Bucket::TraitByHeadOpen(definition, head, open_subject)),
        blanket.map(|head| Bucket::TraitByHeadArguments(definition, head, arguments, open_subject)),
        blanket.map(|head| Bucket::TraitByHeadOpen(definition, head, open_subject)),
    ]
}

fn written_head(checker: &Checker<'_>, mut source: Site) -> FactResult<Head> {
    loop {
        match checker.syntax(source) {
            Syntax::Group(child)
            | Syntax::Attributed(_, _, child)
            | Syntax::Expansion(_, Some(child)) => source = source.child(child),
            Syntax::Type(flavor, _) => {
                return Ok(match flavor {
                    TypeFlavor::Tuple => Head::Tuple,
                    TypeFlavor::Slice => Head::Slice,
                    TypeFlavor::Array => Head::Array,
                    TypeFlavor::Ref => Head::Reference(false),
                    TypeFlavor::RefMut => Head::Reference(true),
                    TypeFlavor::PointerConst => Head::Pointer(false),
                    TypeFlavor::PointerMut => Head::Pointer(true),
                    TypeFlavor::Pattern => Head::Pattern,
                });
            }
            Syntax::FunctionType(_) => return Ok(Head::Callable),
            Syntax::NeverType => return Ok(Head::Exact(NEVER)),
            Syntax::Name | Syntax::Path(..) => {
                let Some(def) = checker.resolved_type(source) else {
                    return Ok(Head::Parameter);
                };
                return Ok(match checker.graph.def(def).kind {
                    Kind::Struct | Kind::Enum => Head::Nominal(def),
                    Kind::Primitive => Head::Exact(checker.typed.definition_type(def)?),
                    _ => Head::Parameter,
                });
            }
            _ => return Ok(Head::Parameter),
        }
    }
}

/// The nominal type that an impl's written target names directly.
pub(super) fn written_nominal(checker: &Checker<'_>, self_def: DefId) -> FactResult<Option<DefId>> {
    let source = checker.graph.def(self_def).source_site()?;
    let ItemKind::Impl { target, .. } = checker.item(source).kind else {
        return Ok(None);
    };
    Ok(match written_head(checker, source.child(target))? {
        Head::Nominal(def) => Some(def),
        _ => None,
    })
}

impl Associated {
    pub(super) fn prepare_demanded_headers(
        &mut self,
        checker: &mut Checker<'_>,
        terms: &mut Terms,
        facts: &mut Vec<(Site, Term)>,
        early_methods: bool,
    ) -> Result<()> {
        checker.header_readiness = Some(Box::new(Readiness::new(
            checker,
            &self.inventory.owners,
            &self.constant_members,
        )));
        if early_methods {
            self.reserve_header_methods(checker)?;
        }
        // Publish headers in order after reserving the signatures used by
        // source language hooks. Projections can demand a later header.
        let mut result_inputs = HeaderResultInputs::default();
        let source_constants =
            checker.typed.source_constant_ids.is_some() && self.type_members.is_empty();
        let source_types = checker.inspect_source_types();
        let source_methods = if source_constants || source_types {
            self.source_method_declarations(checker)
        } else {
            Vec::new()
        };
        if source_methods.is_empty() && !source_types {
            for index in self.target_order(checker.listing.semantics, checker.inspect_traits) {
                self.publish_header(checker, index, terms, facts, &mut result_inputs)?;
            }
        } else {
            let functions = checker.typed.functions.len();
            self.headers
                .resize_with(self.inventory.owners.len(), || None);
            self.publish_source_methods(checker, terms, facts, &source_methods, false)?;
            if source_types && let Some(def) = checker.graph.role(Role::DropGlue) {
                let source = checker.graph.def(def).source_site()?;
                checker.require_const_function(def, source)?;
            }
            for index in 0..self.inventory.owners.len() {
                if !matches!(self.inventory.owners[index].kind, OwnerKind::Inherent) {
                    self.publish_header(checker, index, terms, facts, &mut result_inputs)?;
                }
            }
            self.publish_source_methods(checker, terms, facts, &source_methods, true)?;
            if checker.typed.functions.len() != functions {
                checker.note_early_function_declaration();
            }
            for index in 0..self.inventory.owners.len() {
                if matches!(self.inventory.owners[index].kind, OwnerKind::Inherent) {
                    self.publish_header(checker, index, terms, facts, &mut result_inputs)?;
                }
            }
        }
        if !checker.inspect_traits {
            for index in 0..self.inventory.owners.len() {
                checker.require_impl_predicates(index)?;
            }
        }
        self.headers = checker
            .header_readiness
            .take()
            .ok_or(Missing("header readiness entry"))?
            .headers;
        checker.typed.traits.release_candidate_arguments();
        self.reserve_early_methods(checker);
        Ok(())
    }
    fn publish_header(
        &self,
        checker: &mut Checker<'_>,
        index: usize,
        terms: &mut Terms,
        facts: &mut Vec<(Site, Term)>,
        result_inputs: &mut HeaderResultInputs,
    ) -> Result<()> {
        checker.require_impl_target(index, terms, facts)?;
        if checker.inspect_traits {
            // Inspection assigns a header's predicate types alongside
            // its target. Forward dependencies use the readiness index.
            checker.require_impl_predicates(index)?;
            let owner = self.inventory.owners[index];
            let predicate_owner = if let OwnerKind::Trait(definition) = owner.kind {
                checker.retain_inherited_header_predicates(definition)?;
                definition
            } else {
                owner.self_def
            };
            let inherited = match owner.kind {
                OwnerKind::TraitImpl(definition) => Some(definition),
                _ => None,
            };
            result_inputs.retain(checker, predicate_owner, inherited)?;
        }
        Ok(())
    }

    fn source_method_declarations(&self, checker: &Checker<'_>) -> Vec<(DefId, Site, u32)> {
        let source_types = checker.inspect_source_types();
        let resumable = checker.inspect_source_resumables();
        let graph = checker.graph;
        let language_traits: HashSet<_> = if source_types {
            graph.source_language_traits().collect()
        } else {
            HashSet::default()
        };
        let operators: HashSet<_> = crate::names::external::Operator::ALL
            .iter()
            .filter_map(|operator| resumable.then(|| operator.source_value_role()).flatten())
            .filter_map(|role| graph.role(role))
            .collect();
        let clone = graph.role(Role::Clone);
        let conversion = resumable
            .then(|| graph.role(Role::IntoFutureIntoFuture))
            .flatten();
        let clone_method = graph.role(Role::CloneFn).map(|def| graph.def(def).name);
        let mut methods: Vec<_> = graph
            .definitions
            .iter()
            .enumerate()
            .filter_map(|(index, def)| {
                if def.kind != Kind::Function {
                    return None;
                }
                let &owner = self.scopes.get(&def.scope)?;
                let id = DefId::new(index);
                match self.inventory.owners[owner as usize].kind {
                    OwnerKind::Inherent => return None,
                    OwnerKind::Trait(definition)
                        if source_types
                            && Some(id) != conversion
                            && (!language_traits.contains(&definition)
                                || operators.contains(&definition)) =>
                    {
                        return None;
                    }
                    OwnerKind::TraitImpl(definition)
                        if source_types
                            && (Some(definition) != clone || Some(def.name) != clone_method) =>
                    {
                        return None;
                    }
                    _ => {}
                }
                Some((id, def.site?, owner))
            })
            .collect();
        if resumable {
            let priority = [Role::Clone, Role::Deref, Role::Future, Role::Coroutine]
                .map(|role| graph.role(role));
            methods.sort_by_key(|&(def, _, owner)| {
                if Some(def) == conversion {
                    return priority.len();
                }
                let OwnerKind::Trait(definition) = self.inventory.owners[owner as usize].kind
                else {
                    return usize::MAX;
                };
                priority
                    .iter()
                    .position(|&role| role == Some(definition))
                    .unwrap_or(usize::MAX)
            });
        }
        methods
    }

    fn publish_source_methods(
        &mut self,
        checker: &mut Checker<'_>,
        terms: &mut Terms,
        facts: &mut Vec<(Site, Term)>,
        methods: &[(DefId, Site, u32)],
        overrides: bool,
    ) -> Result<()> {
        let mut views = super::super::traits::SourceMethodViews::default();
        let source_types = checker.inspect_source_types();
        let applications: HashMap<_, _> = if overrides {
            checker
                .typed
                .traits
                .implementations
                .iter()
                .filter(|header| {
                    !source_types || Self::primitive_copy_clone(checker, header.application)
                })
                .map(|header| (header.owner, header.application))
                .collect()
        } else {
            HashMap::default()
        };
        for &(def, source, index) in methods {
            let index = index as usize;
            let owner = self.inventory.owners[index];
            if matches!(owner.kind, OwnerKind::TraitImpl(_)) != overrides {
                continue;
            }
            let application = applications.get(&owner.self_def).copied();
            if overrides && source_types && application.is_none() {
                continue;
            }
            checker.require_impl_target(index, terms, facts)?;
            checker.require_impl_predicates(index)?;
            let Some(header) = checker
                .header_readiness
                .as_ref()
                .ok_or(Missing("header readiness state"))?
                .headers[index]
                .clone()
            else {
                continue;
            };
            self.headers[index] = Some(header);
            let item = checker.item(source).clone();
            self.function(checker, def, source, &item, (terms, facts))?;
            if let Some(application) = application {
                views.reserve(checker, source, application, def)?;
            }
        }
        Ok(())
    }

    fn primitive_copy_clone(checker: &Checker<'_>, goal: Application) -> bool {
        let graph = checker.graph;
        if graph.role(Role::Clone) != Some(goal.definition)
            || !matches!(checker.typed.types.get(goal.subject), Shape::Primitive(_))
        {
            return false;
        }
        graph.role(Role::Copy).is_some_and(|definition| {
            checker
                .typed
                .traits
                .has_exact_header(Application { definition, ..goal })
        })
    }
}

impl Checker<'_> {
    pub(in crate::names::types) fn demanding_trait_header(&self) -> bool {
        self.header_readiness
            .as_ref()
            .is_some_and(|work| work.depth != 0)
    }

    pub(in crate::names::types::declarations) fn active_impl_application(
        &self,
        owner: DefId,
    ) -> FactResult<Option<Application>> {
        let Some(readiness) = &self.header_readiness else {
            return Ok(None);
        };
        Ok(
            match readiness.owners[readiness.owner_index(owner)?].state {
                State::PredicatesActive(application) => application,
                _ => None,
            },
        )
    }

    pub(in crate::names::types::declarations) fn check_impl_alias_readiness(
        &self,
        source: Site,
        def: DefId,
    ) -> Result<()> {
        let Some(readiness) = &self.header_readiness else {
            return Ok(());
        };
        let Some(owner) = self
            .typed
            .traits
            .results
            .as_ref()
            .and_then(|results| results.impl_owner(self.graph.def(def).scope))
        else {
            return Ok(());
        };
        let entry = &readiness.owners[readiness.owner_index(owner)?];
        // Resolving `Self::Item` lexically within an impl does not bypass
        // the dependency on the trait application that identifies the item.
        if matches!(entry.state, State::TargetActive | State::ApplicationActive) {
            return Err(self.error(source, "cycle in implementation header dependencies"));
        }
        Ok(())
    }

    fn require_impl_target(
        &mut self,
        index: usize,
        terms: &mut Terms,
        facts: &mut Vec<(Site, Term)>,
    ) -> Result<()> {
        let readiness = self
            .header_readiness
            .as_mut()
            .ok_or(Missing("header readiness state"))?;
        let entry = &mut readiness.owners[index];
        if !matches!(entry.state, State::TargetPending) {
            return Ok(());
        }
        let owner = entry.owner;
        entry.state = State::TargetActive;
        readiness.revision += 1;
        self.typed.types.publication_revision += 1;
        let demands = self
            .inspect_traits
            .then(|| self.scoped_constant_receiver_demands());
        let lowered = owner.lower_target(self, terms, facts)?;
        if let (Some(demands), OwnerKind::TraitImpl(definition), Some(header)) =
            (demands, owner.kind, lowered.as_ref())
            && demands != self.scoped_constant_receiver_demands()
        {
            self.retain_scoped_constant_target(definition, header.target)?;
        }
        let readiness = self
            .header_readiness
            .as_mut()
            .ok_or(Missing("header readiness state"))?;
        if readiness.pending.is_some()
            && let Some(target) = lowered.as_ref().map(|header| header.target)
        {
            let closed = closed_shape(&self.typed.types, target);
            let head = closed.map_or(readiness.owners[index].head, |target| {
                Head::of(&self.typed.types, target)
            });
            readiness.update_candidate(&self.typed.types, index, (head, closed), None, false);
        }
        let state = if lowered.is_some() {
            State::Target
        } else {
            State::Complete
        };
        readiness.owners[index].state = state;
        readiness.headers[index] = lowered;
        Ok(())
    }

    /// Forms the target of an impl that may define a method a header's
    /// constant calls. An impl whose target is being formed has none yet.
    pub(super) fn require_method_target(
        &mut self,
        source: Site,
        index: usize,
    ) -> Result<Option<TypeId>> {
        self.demand_method_header(source, |checker| {
            checker.require_impl_target(index, &mut Terms::default(), &mut Vec::new())
        })?;
        Ok(self
            .header_readiness
            .as_ref()
            .and_then(|readiness| readiness.headers[index].as_ref())
            .map(|header| header.target))
    }

    /// Completes the header of an impl that defines a method a header's
    /// constant calls.
    pub(super) fn require_method_header(
        &mut self,
        source: Site,
        index: usize,
    ) -> Result<Option<(Owner, Header)>> {
        self.demand_method_header(source, |checker| checker.require_impl_predicates(index))?;
        Ok(self.header_readiness.as_ref().and_then(|readiness| {
            let header = readiness.headers[index].clone()?;
            Some((readiness.owners[index].owner, header))
        }))
    }

    fn demand_method_header(
        &mut self,
        source: Site,
        form: impl FnOnce(&mut Self) -> Result<()>,
    ) -> Result<()> {
        let Some(readiness) = &mut self.header_readiness else {
            return Ok(());
        };
        if readiness.depth == 64 {
            return Err(self.error(source, "trait implementation header work budget exhausted"));
        }
        readiness.depth += 1;
        let result = self.spend_trait_work(source).and_then(|()| form(self));
        self.header_readiness
            .as_mut()
            .ok_or(Missing("header readiness state"))?
            .depth -= 1;
        result
    }

    fn require_impl_application(&mut self, index: usize) -> Result<()> {
        self.require_impl_target(index, &mut Terms::default(), &mut Vec::new())?;
        let readiness = self
            .header_readiness
            .as_mut()
            .ok_or(Missing("header readiness state"))?;
        let entry = &mut readiness.owners[index];
        if !matches!(entry.state, State::Target) {
            return Ok(());
        }
        entry.state = State::ApplicationActive;
        let owner = entry.owner;
        let mut header = readiness.headers[index]
            .take()
            .ok_or(Missing("headers entry"))?;
        readiness.revision += 1;
        self.typed.types.publication_revision += 1;
        let (application, inputs) = owner.lower_application(self, &mut header)?;
        let ready = self
            .header_readiness
            .as_mut()
            .ok_or(Missing("header readiness state"))?;
        if ready.pending.is_some() && application.is_some() {
            let entry = &ready.owners[index];
            let target = (entry.head, entry.target);
            ready.update_candidate(&self.typed.types, index, target, application, false);
        }
        ready.owners[index].state = State::Application(application, inputs);
        ready.headers[index] = Some(header);
        Ok(())
    }

    fn require_impl_predicates(&mut self, index: usize) -> Result<()> {
        self.require_impl_application(index)?;
        let readiness = self
            .header_readiness
            .as_mut()
            .ok_or(Missing("header readiness state"))?;
        let entry = &mut readiness.owners[index];
        if matches!(entry.state, State::Complete) {
            return Ok(());
        }
        let owner = entry.owner;
        let def = owner.self_def;
        let source = self.graph.def(def).source_site()?;
        let State::Application(application, mut inputs) =
            std::mem::replace(&mut entry.state, State::ApplicationActive)
        else {
            return Err(self.error(source, "cycle in implementation header dependencies"));
        };
        entry.state = State::PredicatesActive(application);
        let mut header = readiness.headers[index]
            .take()
            .ok_or(Missing("headers entry"))?;
        let has_constants = readiness.constants.contains(&def);
        readiness.revision += 1;
        self.typed.types.publication_revision += 1;
        let (predicate_owner, predicates) = owner.lower_predicates(self, &header)?;
        let application = if let Some(written) = application {
            let application = self.normalize_impl_application(
                def,
                written,
                &predicates,
                (&mut inputs, header.binder.next),
            )?;
            if application != written {
                header.target = application.subject;
                self.typed.definitions[def.index()] = Some(header.target);
            }
            self.check_trait_parameter_coverage(def, source, application, &predicates)?;
            self.form_impl_projection_predicates(def, application, &predicates)?;
            Some(application)
        } else {
            None
        };
        if let OwnerKind::Trait(trait_def) = owner.kind
            && let Some(results) = &mut self.typed.traits.results
        {
            let identity = self.typed.traits.identities[&trait_def];
            results.index_where_contracts(
                (&self.typed.types, self.typed.contracts.quantifiers.get()),
                identity,
                &predicates,
                self.erased_binder_sites.as_deref(),
            )?;
        }
        if !predicates.is_empty() {
            self.typed
                .associated
                .predicates
                .insert(predicate_owner, predicates);
        }
        if inputs != List::EMPTY {
            self.typed.associated.header_inputs.insert(def, inputs);
        }
        if let Some(application) = application {
            self.register_trait_header(def, application, header.binder.next)?;
        }
        if has_constants && header.binder.next != 0 {
            self.typed
                .traits
                .constants_mut()?
                .binders
                .insert(def, header.binder.clone());
        }
        let readiness = self
            .header_readiness
            .as_mut()
            .ok_or(Missing("header readiness state"))?;
        if readiness.pending.is_some() {
            let head = readiness.owners[index].head;
            readiness.update_candidate(&self.typed.types, index, (head, None), None, true);
        }
        readiness.owners[index].state = State::Complete;
        readiness.headers[index] = Some(header);
        if let Some(members) = readiness.inherent.remove(&def) {
            let target = self.typed.definition_type(def)?;
            for &(name, _) in &members {
                if !readiness.inherent_exact.insert((target, name)) {
                    return Err(self.error(
                        source,
                        "overlapping inherent implementations define the same item",
                    ));
                }
            }
            super::super::traits::constants::AssociatedConstants::complete_inherent(
                self, def, &members,
            )?;
        }
        Ok(())
    }

    pub(in crate::names::types) fn require_early_trait_headers(
        &mut self,
        source: Site,
        goal: Application,
    ) -> Result<()> {
        self.demand_impls_for_subject(source, goal.definition, goal.subject)?;
        let Some(readiness) = &self.header_readiness else {
            return Ok(());
        };
        let head = Head::of(&self.typed.types, goal.subject);
        if goal.arguments != List::EMPTY
            && readiness.should_index_open_arguments(goal.definition, head)
            && exact_arguments(&self.typed.types, goal.arguments)
        {
            let [exact, open, blanket_exact, blanket_open] =
                trait_argument_buckets(goal.definition, head, goal.arguments, true);
            let buckets = [
                exact,
                open,
                blanket_exact,
                blanket_open,
                Some(Bucket::TraitApplication(goal)),
                Some(Bucket::TraitTarget(goal.definition, goal.subject)),
            ];
            return self.require_early_headers(
                source,
                Some(goal.subject),
                &buckets,
                Some(goal),
                None,
            );
        }
        let buckets = [
            Some(Bucket::TraitApplication(goal)),
            Some(Bucket::TraitTarget(goal.definition, goal.subject)),
            Some(Bucket::Trait(goal.definition, head)),
            Some(Bucket::Trait(goal.definition, Head::Parameter)),
        ];
        self.require_early_headers(source, Some(goal.subject), &buckets, Some(goal), None)
    }

    pub(in crate::names::types::declarations) fn index_early_auto_trait_headers(
        &mut self,
        source: Site,
        goal: Application,
    ) -> Result<()> {
        let Some(mut work) = self.header_readiness.take() else {
            return Ok(());
        };
        work.index(self)?;
        work.index_heads(self, HeadIndex::All)?;
        self.header_readiness = Some(work);
        let head = Head::of(&self.typed.types, goal.subject);
        let buckets = [
            Some(Bucket::TraitByHead(goal.definition, head)),
            (head != Head::Parameter)
                .then_some(Bucket::TraitByHead(goal.definition, Head::Parameter)),
        ];
        let mut after = None;
        while let Some(owner) = self
            .header_readiness
            .as_ref()
            .ok_or(Missing("header readiness state"))?
            .next_candidate(&buckets, after)
        {
            after = Some(owner);
            self.spend_trait_work(source)?;
            let index = self
                .header_readiness
                .as_ref()
                .ok_or(Missing("header readiness state"))?
                .owner_index(owner)?;
            self.require_impl_target(index, &mut Terms::default(), &mut Vec::new())?;
            if let Some(target) = self.typed.definitions[owner.index()]
                && !matches!(self.typed.types.get(target), Shape::Projection(..))
            {
                // The target's outer shape is enough to suppress synthesis.
                // Its predicates still have to finish before selection can use it.
                self.index_auto_trait_header(goal.definition, target);
                if self.auto_trait_has_explicit_header(goal.definition, goal.subject) {
                    break;
                }
            }
        }
        Ok(())
    }

    pub(in crate::names::types::declarations) fn require_partial_trait_headers(
        &mut self,
        source: Site,
        terms: &mut Terms,
        goal: &Goal,
        head: Head,
        arguments: Option<List>,
    ) -> Result<()> {
        if self.header_readiness.is_none() {
            return Ok(());
        }
        let subject = terms.root(goal.subject).concrete();
        let definition = goal.definition;
        let blanket = (head != Head::Parameter).then_some(Head::Parameter);
        let buckets = if let Some(arguments) = arguments {
            trait_argument_buckets(definition, head, arguments, false)
        } else if let Some(subject) = subject {
            [
                Some(Bucket::TraitTarget(definition, subject)),
                Some(Bucket::TraitBySubject(definition, subject)),
                Some(Bucket::Trait(definition, head)),
                blanket.map(|head| Bucket::Trait(definition, head)),
            ]
        } else {
            [
                Some(Bucket::TraitByHead(definition, head)),
                blanket.map(|head| Bucket::TraitByHead(definition, head)),
                None,
                None,
            ]
        };
        self.require_early_headers(
            source,
            subject,
            &buckets,
            None,
            Some((goal, terms, arguments)),
        )
    }

    pub(in crate::names::types) fn require_early_inherent_constants(
        &mut self,
        source: Site,
        nominal: DefId,
        name: NameId,
        subject: Option<TypeId>,
        open: bool,
    ) -> Result<()> {
        let head = subject.map_or(Head::Nominal(nominal), |ty| Head::of(&self.typed.types, ty));
        // A known region-bearing nominal has no region-free exact bucket,
        // even if the body has deferred interning its application.
        let unknown = subject.is_none() && !open;
        let buckets = [
            subject.map(|ty| Bucket::InherentTarget(ty, name)),
            Some(Bucket::Inherent(head, name)),
            Some(Bucket::Inherent(Head::Parameter, name)),
            unknown.then_some(Bucket::InherentByNominal(head, name)),
            unknown.then_some(Bucket::InherentByNominal(Head::Parameter, name)),
        ];
        self.require_early_headers(source, subject, &buckets, None, None)
    }

    pub(in crate::names::types) fn prepare_inherent_constant_targets(
        &mut self,
        source: Site,
        nominal: DefId,
        name: NameId,
    ) -> Result<()> {
        if !self.inspect_traits {
            return Ok(());
        }
        let Some(mut readiness) = self.header_readiness.take() else {
            return Ok(());
        };
        readiness.index(self)?;
        let readiness = self.header_readiness.insert(readiness);
        if !readiness.prepared_inherent_targets.insert((nominal, name)) {
            return Ok(());
        }
        let buckets = [Some(Bucket::Inherent(Head::Nominal(nominal), name))];
        if readiness.next_candidate(&buckets, None).is_none() {
            return Ok(());
        }
        if readiness.depth == 64 {
            return Err(self.error(source, "trait implementation header work budget exhausted"));
        }
        readiness.depth += 1;
        let result = self.complete_inherent_constant_targets(source, &buckets);
        self.header_readiness
            .as_mut()
            .ok_or(Missing("header readiness state"))?
            .depth -= 1;
        result
    }

    fn complete_inherent_constant_targets(
        &mut self,
        source: Site,
        buckets: &[Option<Bucket>],
    ) -> Result<()> {
        // Publish written owner targets before the value path's application.
        // Predicates are still demanded only after its inputs are known.
        let mut after = None;
        let mut terms = Terms::default();
        let mut facts = Vec::new();
        while let Some(owner) = self
            .header_readiness
            .as_ref()
            .ok_or(Missing("header readiness state"))?
            .next_candidate(buckets, after)
        {
            after = Some(owner);
            self.spend_trait_work(source)?;
            let index = self
                .header_readiness
                .as_ref()
                .ok_or(Missing("header readiness state"))?
                .owner_index(owner)?;
            self.require_impl_target(index, &mut terms, &mut facts)?;
        }
        Ok(())
    }

    fn require_early_headers(
        &mut self,
        source: Site,
        subject: Option<TypeId>,
        buckets: &[Option<Bucket>],
        goal: Option<Application>,
        partial: Option<(&Goal, &mut Terms, Option<List>)>,
    ) -> Result<()> {
        let Some(mut work) = self.header_readiness.take() else {
            return Ok(());
        };
        work.index(self)?;
        match buckets.first().copied().flatten() {
            Some(Bucket::TraitByHeadArguments(_, _, _, true)) => {
                work.index_heads(self, HeadIndex::OpenSubjectArguments)?;
            }
            Some(Bucket::TraitByHeadArguments(..)) => {
                work.index_heads(self, HeadIndex::Arguments)?;
            }
            Some(Bucket::TraitByHead(..)) => work.index_heads(self, HeadIndex::All)?,
            _ => {}
        }
        let work = self.header_readiness.insert(work);
        if work.next_candidate(buckets, None).is_none() {
            return Ok(());
        }
        if work.depth == 64 {
            return Err(self.error(source, "trait implementation header work budget exhausted"));
        }
        work.depth += 1;
        let result = self.complete_early_candidates(source, subject, buckets, goal, partial);
        self.header_readiness
            .as_mut()
            .ok_or(Missing("header readiness state"))?
            .depth -= 1;
        result
    }

    fn complete_early_candidates(
        &mut self,
        source: Site,
        subject: Option<TypeId>,
        buckets: &[Option<Bucket>],
        goal: Option<Application>,
        mut partial: Option<(&Goal, &mut Terms, Option<List>)>,
    ) -> Result<()> {
        let mut after = None;
        while let Some(owner) = self
            .header_readiness
            .as_ref()
            .ok_or(Missing("header readiness state"))?
            .next_candidate(buckets, after)
        {
            after = Some(owner);
            self.spend_trait_work(source)?;
            if let Some((target, subject)) = self.typed.definitions[owner.index()].zip(subject)
                && disjoint_types(&self.typed.types, target, subject)
            {
                continue;
            }
            let index = self
                .header_readiness
                .as_ref()
                .ok_or(Missing("header readiness state"))?
                .owner_index(owner)?;
            self.require_impl_application(index)?;
            let state = &self
                .header_readiness
                .as_ref()
                .ok_or(Missing("header readiness state"))?
                .owners[index]
                .state;
            let application = match state {
                State::Application(app, _) | State::PredicatesActive(app) => *app,
                _ => None,
            };
            if goal
                .zip(application)
                .is_some_and(|(goal, app)| disjoint_applications(&self.typed.types, app, goal))
                || application.is_some_and(|app| {
                    partial.as_mut().is_some_and(|(goal, terms, arguments)| {
                        arguments.is_some_and(|args| {
                            exact_arguments(&self.typed.types, app.arguments)
                                && app.arguments != args
                        }) || !compatible_arguments(
                            &self.typed.types,
                            terms,
                            app.arguments,
                            *arguments,
                            &goal.arguments,
                        )
                    })
                })
                || self.typed.definitions[owner.index()]
                    .zip(subject)
                    .is_some_and(|(target, subject)| {
                        disjoint_types(&self.typed.types, target, subject)
                    })
            {
                continue;
            }
            if let Some(app) = application
                && Some(app) == goal
                && self.typed.traits.has_exact_header(app)
            {
                return Err(self.error(source, super::super::traits::UNSATISFIED));
            }
            self.require_impl_predicates(index)?;
        }
        Ok(())
    }

    pub(in crate::names::types) fn prepare_early_constant_visibility(&mut self) -> bool {
        if !self.trait_visibility.collected {
            // Type-level arguments can need trait lookup after headers are
            // ready, before the ordinary body lookup index is built.
            self.trait_visibility = super::super::trait_visibility::TraitVisibility::collect(self);
        }
        self.header_readiness.is_some()
    }

    pub(in crate::names::types) fn require_early_trait_for_subject(
        &mut self,
        source: Site,
        definition: DefId,
        subject: TypeId,
    ) -> Result<()> {
        self.demand_impls_for_subject(source, definition, subject)?;
        self.require_trait_identity(definition)?;
        let identity = self.typed.traits.identities[&definition];
        if identity.arguments == List::EMPTY && identity.lifetimes == List::EMPTY {
            return self.require_early_trait_headers(
                source,
                Application {
                    subject,
                    ..identity
                },
            );
        }
        let head = Head::of(&self.typed.types, subject);
        let buckets = [
            Some(Bucket::TraitBySubject(definition, subject)),
            Some(Bucket::TraitTarget(definition, subject)),
            Some(Bucket::Trait(definition, head)),
            Some(Bucket::Trait(definition, Head::Parameter)),
        ];
        self.require_early_headers(source, Some(subject), &buckets, None, None)
    }

    pub(in crate::names::types) fn require_trait_environment(
        &mut self,
        definition: DefId,
    ) -> Result<()> {
        if self.graph.def(definition).site.is_some()
            && self.header_readiness.is_some()
            && let Some(schema) = self.typed.traits.schemas.get(&definition)
        {
            let index = self
                .header_readiness
                .as_ref()
                .ok_or(Missing("header readiness state"))?
                .owner_index(schema.self_def)?;
            self.require_impl_predicates(index)?;
        }
        Ok(())
    }

    pub(in crate::names::types::declarations) fn trait_environment_is_active(
        &self,
        definition: DefId,
    ) -> FactResult<bool> {
        let Some(readiness) = &self.header_readiness else {
            return Ok(false);
        };
        let self_def = self.typed.traits.schemas[&definition].self_def;
        Ok(matches!(
            readiness.owners[readiness.owner_index(self_def)?].state,
            State::PredicatesActive(_)
        ))
    }

    pub(in crate::names::types::declarations) fn note_header_type_publication(&mut self) {
        if let Some(work) = &mut self.header_readiness {
            work.revision += 1;
            self.typed.types.publication_revision += 1;
        }
    }

    pub(in crate::names::types) fn type_publication_revision(&self) -> usize {
        self.typed.types.publication_revision
    }
}

fn disjoint_types(types: &Types, left: TypeId, right: TypeId) -> bool {
    let left_head = Head::of(types, left);
    let right_head = Head::of(types, right);
    // An omitted default can still be a projection until the impl's
    // predicates are available. Its written head does not exclude a demand.
    (left_head != right_head
        && ![left_head, right_head]
            .iter()
            .any(|head| matches!(head, Head::Parameter | Head::Projection(_))))
        || left != right
            && closed_shape(types, left).is_some()
            && closed_shape(types, right).is_some()
}

fn disjoint_applications(types: &Types, left: Application, right: Application) -> bool {
    disjoint_types(types, left.subject, right.subject)
        || types
            .arguments
            .get(left.arguments)
            .iter()
            .zip(types.arguments.get(right.arguments))
            .any(|(&left, &right)| match (left, right) {
                (Argument::Type(left), Argument::Type(right)) => left
                    .concrete()
                    .zip(right.concrete())
                    .is_some_and(|(left, right)| disjoint_types(types, left, right)),
                (Argument::Const(left), Argument::Const(right)) => {
                    left.is_closed() && right.is_closed() && left != right
                }
                _ => false,
            })
}

fn closed_application(types: &Types, goal: Application) -> bool {
    goal.lifetimes == List::EMPTY
        && closed_shape(types, goal.subject).is_some()
        && closed_arguments(types, goal.arguments)
}
