use super::generics::{Argument, ConstArgument, substitute::Substitute};
use super::{
    Annotation, Binder, Checker, Class, DefId, GenericKind, Graph, HashMap, InputType, Item,
    ItemKind, LifetimeMode, List, MethodCall, Missing, NEVER, Predicate, Primitive, Region, Result,
    Shape, Site, Syntax, Target, Term, Terms, TypeFlavor, TypeId, TypedCrate, Types, instances,
    path_arguments, regions, store,
};
use crate::fasthash::HashSet;
use crate::names::types::FactResult;
use crate::names::{Kind, NameId, ScopeId};

mod associated_types;
pub(in crate::names::types) mod early_methods;
mod legacy;
pub(in crate::names::types) mod readiness;

pub(in crate::names::types) use legacy::DerefTargetLookup;
use legacy::LegacyReceiverProof;

type AliasPredicates = HashMap<DefId, Vec<(Site, Predicate)>>;

pub(super) struct Method {
    pub(super) owner: DefId,
    pub(super) input: Option<(Site, Site, InputType)>,
    pub(super) binder: Binder,
    pub(super) target: TypeId,
    pub(super) predicates: Vec<(Site, Predicate)>,
    pub(super) destructor: bool,
}

impl Checker<'_> {
    pub(super) fn receiver_output_region(
        &self,
        mut receiver: TypeId,
        target: TypeId,
    ) -> std::result::Result<Option<Region>, ()> {
        let types = &self.typed.types;
        let mut selected = None;
        for _ in 0..=128 {
            if receiver == target {
                break;
            }
            if let Shape::Reference(_, region, _) = types.get(receiver) {
                if selected.is_some_and(|previous| previous != region) {
                    return Err(());
                }
                selected = Some(region);
            }
            let Some((_, child)) = receiver_type_step(self.graph, types, receiver) else {
                break;
            };
            receiver = child;
        }
        Ok(selected)
    }

    pub(super) fn refine_method_self_size(
        &mut self,
        source: Site,
        item: &Item,
        method: &mut Method,
    ) -> Option<(DefId, TypeId)> {
        if !(self.for_lowir || self.inspect_traits)
            || !self.typed.traits.schemas.contains_key(&method.owner)
        {
            return None;
        }
        let current = method.target;
        let types = &self.typed.types;
        let Shape::Parameter(def, _) = types.get(current) else {
            return None;
        };
        if types.sized(current)
            || !self.children(source, item.where_clause).any(|site| {
                let Syntax::Where(None, subject, bounds) = self.syntax(site) else {
                    return false;
                };
                self.resolved_type(site.child(subject)) == Some(def)
                    && self.children(site, bounds).any(|bound| {
                        let Syntax::Bound(false, None, path, _) = self.syntax(bound) else {
                            return false;
                        };
                        let path = bound.child(path);
                        self.capability(path) == Some(super::generics::SIZED)
                            || self.bound_implies_sized_self(path)
                    })
            })
        {
            return None;
        }
        let copy = types.is_copy(current);
        let clone = types.is_clone(current);
        let sized = self.typed.types.parameter(def, true, copy, clone);
        method.target = sized;
        if let Some((_, _, input)) = &mut method.input {
            match input {
                InputType::Annotation(_) => {}
                InputType::ValueReceiver(target)
                | InputType::ExplicitReceiver(_, target)
                | InputType::Receiver { target, .. } => *target = sized,
            }
        }
        Some((def, sized))
    }

    pub(in crate::names::types) fn scoped_method_self(
        &self,
        owner: DefId,
    ) -> Option<(DefId, TypeId)> {
        let &(definition, _) = self.typed.traits.method_traits.get(&owner)?;
        let def = self.typed.traits.schemas.get(&definition)?.self_def;
        let types = &self.typed.types;
        if types.sized(self.typed.definitions[def.index()]?) {
            return None;
        }
        self.owner_predicates(owner)
            .iter()
            .find_map(|&(_, predicate)| {
                let subject = match predicate {
                    Predicate::Capability(subject, super::super::regions::Capability::Sized, _) => {
                        subject
                    }
                    Predicate::Trait(goal)
                        if self
                            .typed
                            .traits
                            .schemas
                            .get(&goal.definition)
                            .is_some_and(|schema| schema.sized_self) =>
                    {
                        goal.subject
                    }
                    _ => return None,
                };
                (types.sized(subject)
                    && matches!(types.get(subject), Shape::Parameter(owner, _) if owner == def))
                .then_some((def, subject))
            })
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::names::types) enum OwnerKind {
    Trait(DefId),
    TraitImpl(DefId),
    Inherent,
}

#[derive(Clone, Copy)]
pub(in crate::names::types) struct Owner {
    pub(in crate::names::types) self_def: DefId,
    pub(in crate::names::types) kind: OwnerKind,
    pub(in crate::names::types) unsafe_: bool,
}

#[derive(Clone, Copy)]
pub(in crate::names::types) struct Member {
    pub(in crate::names::types) def: DefId,
    pub(in crate::names::types) owner: u32,
    pub(in crate::names::types) receiver: Option<(TypeId, u32)>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::names::types) enum ReceiverLayer {
    Shared,
    Mutable,
    Pin,
    Box,
    Legacy(DefId),
}

#[cfg(test)]
const _: () = assert!(size_of::<ReceiverLayer>() == 8);

impl ReceiverLayer {
    pub(in crate::names::types) fn reference(mutable: bool) -> Self {
        if mutable { Self::Mutable } else { Self::Shared }
    }
}

pub(in crate::names::types) fn receiver_step<T: Copy>(
    graph: &crate::names::Graph,
    receiver: T,
    shape: impl Fn(T) -> Option<Shape<T>>,
    arguments: impl FnOnce(T, List) -> Option<T>,
) -> Option<(ReceiverLayer, T)> {
    match shape(receiver)? {
        Shape::Reference(mutable, _, referent) => {
            Some((ReceiverLayer::reference(mutable), referent))
        }
        Shape::Aggregate(def, _, _, list)
            if Some(def) == graph.role(crate::names::source_bindings::Role::Pin) =>
        {
            let pointer = arguments(receiver, list)?;
            let legacy_pointer = match shape(pointer) {
                Some(Shape::Reference(..)) => true,
                Some(Shape::Aggregate(inner, ..)) => {
                    def == inner
                        || Some(inner) == graph.role(crate::names::source_bindings::Role::OwnedBox)
                }
                _ => false,
            };
            legacy_pointer.then_some((ReceiverLayer::Pin, pointer))
        }
        Shape::Aggregate(def, _, _, list)
            if Some(def) == graph.role(crate::names::source_bindings::Role::OwnedBox) =>
        {
            arguments(receiver, list).map(|pointee| (ReceiverLayer::Box, pointee))
        }
        _ => None,
    }
}

pub(in crate::names::types) fn receiver_type_step(
    graph: &crate::names::Graph,
    types: &Types,
    receiver: TypeId,
) -> Option<(ReceiverLayer, TypeId)> {
    receiver_step(
        graph,
        receiver,
        |ty| Some(types.get(ty)),
        |_, list| {
            let [Argument::Type(pointer), ..] = types.arguments.get(list) else {
                return None;
            };
            pointer.concrete()
        },
    )
}

impl Checker<'_> {
    pub(in crate::names::types) fn inspect_legacy_receivers(&self) -> bool {
        use crate::names::source_bindings::Role;
        self.inspect_source_types()
            && self.graph.role(Role::LegacyReceiver).is_some()
            && self.graph.role(Role::DerefTarget).is_some()
    }

    pub(in crate::names::types) fn legacy_reference_input(&self, ty: TypeId) -> Option<TypeId> {
        use crate::names::source_bindings::Role;
        let types = &self.typed.types;
        let Shape::Aggregate(head, _, _, arguments) = types.get(ty) else {
            return None;
        };
        if self.graph.role(Role::Pin) != Some(head)
            && !self
                .graph
                .role(Role::LegacyReceiver)
                .is_some_and(|marker| self.has_receiver_impl(marker, head))
        {
            return None;
        }
        let [Argument::Type(pointer), ..] = types.arguments.get(arguments) else {
            return None;
        };
        let pointer = pointer.concrete()?;
        matches!(types.get(pointer), Shape::Reference(..)).then_some(pointer)
    }
}

#[derive(Default)]
pub(in crate::names::types) struct Inventory {
    pub(in crate::names::types) calls: HashMap<Site, MethodCall>,
    pub(in crate::names::types) wide_receiver_borrows: HashMap<Site, TypeId>,
    pub(in crate::names::types) owners: Vec<Owner>,
    pub(in crate::names::types) members: Vec<Member>,
    pub(in crate::names::types) parameters: Vec<(DefId, DefId, Argument, Option<Argument>)>,
    pub(in crate::names::types) lifetime_parameters: Vec<(DefId, DefId, Region)>,
    pub(in crate::names::types) paths: Vec<(Site, DefId, DefId, Site, bool)>,
    pub(in crate::names::types) predicates: HashMap<DefId, Vec<(Site, Predicate)>>,
    pub(in crate::names::types) alias_predicates: Option<Box<AliasPredicates>>,
    pub(in crate::names::types) header_inputs: HashMap<DefId, List>,
    late_members: Option<Box<(usize, HashMap<DefId, usize>)>>,
    legacy_receiver_tails: Option<Box<HashMap<DefId, Box<[ReceiverLayer]>>>>,
}

impl Inventory {
    pub(in crate::names::types) fn index_imported_members(&mut self, start: usize) {
        if start == self.members.len() {
            return;
        }
        let (_, late) = self
            .late_members
            .get_or_insert_with(|| Box::new((start, HashMap::default())))
            .as_mut();
        for (index, member) in self.members.iter().enumerate().skip(start) {
            late.insert(member.def, index);
        }
    }

    pub(in crate::names::types) fn member(&self, def: DefId) -> Option<Member> {
        let sorted = if let Some((end, late)) = self.late_members.as_deref() {
            if let Some(&slot) = late.get(&def) {
                return Some(self.members[slot]);
            }
            &self.members[..*end]
        } else {
            &self.members
        };
        sorted
            .binary_search_by_key(&def, |member| member.def)
            .ok()
            .map(|slot| sorted[slot])
    }

    fn method_owner(&self, method: DefId) -> Option<Owner> {
        Some(self.owners[self.member(method)?.owner as usize])
    }

    pub(in crate::names::types) fn method_predicate_owner(&self, method: DefId) -> Option<DefId> {
        self.method_owner(method).map(|owner| match owner.kind {
            OwnerKind::Trait(def) => def,
            _ => owner.self_def,
        })
    }

    pub(in crate::names::types) fn trait_impl_method_owner(&self, method: DefId) -> Option<DefId> {
        let owner = self.method_owner(method)?;
        matches!(owner.kind, OwnerKind::TraitImpl(_)).then_some(owner.self_def)
    }

    pub(in crate::names::types) fn method_inputs(&self, method: DefId) -> List {
        if self.header_inputs.is_empty() {
            return List::EMPTY;
        }
        self.method_owner(method)
            .and_then(|owner| self.header_inputs.get(&owner.self_def))
            .copied()
            .unwrap_or(List::EMPTY)
    }
}

#[derive(Default)]
pub(in crate::names::types) struct InherentMethods {
    pub(in crate::names::types) work: usize,
    pub(in crate::names::types) names: HashMap<(DefId, NameId), MethodSet>,
    pub(in crate::names::types) methods: HashMap<DefId, DefId>,
    types: Option<Box<associated_types::InherentTypes>>,
    deferred_overlaps: Vec<(DefId, DefId, Site)>,
}

impl InherentMethods {
    fn defer_overlap(&mut self, left: DefId, right: DefId, source: Site) {
        let pair = if left <= right {
            (left, right)
        } else {
            (right, left)
        };
        if !self
            .deferred_overlaps
            .iter()
            .any(|&(a, b, _)| (a, b) == pair)
        {
            self.deferred_overlaps.push((pair.0, pair.1, source));
        }
    }
}

#[derive(Default)]
pub(in crate::names::types) enum MethodSet {
    #[default]
    Empty,
    One {
        method: DefId,
        closed: Option<TypeId>,
    },
    Many(Box<MethodBuckets>),
}

#[derive(Default)]
pub(in crate::names::types) struct MethodBuckets {
    all: Vec<DefId>,
    open: Vec<DefId>,
    closed: HashMap<TypeId, DefId>,
}

impl MethodSet {
    pub(in crate::names::types) fn count(&self, query: Option<TypeId>) -> usize {
        match self {
            Self::Empty => 0,
            Self::One { closed, .. } => usize::from(query.zip(*closed).is_none_or(|(a, b)| a == b)),
            Self::Many(bucket) => query.map_or(bucket.all.len(), |ty| {
                bucket.open.len() + usize::from(bucket.closed.contains_key(&ty))
            }),
        }
    }

    pub(in crate::names::types) fn candidate(&self, query: Option<TypeId>, index: usize) -> DefId {
        match self {
            Self::One { method, .. } => *method,
            Self::Many(bucket) => match query {
                None => bucket.all[index],
                Some(_) if index < bucket.open.len() => bucket.open[index],
                Some(ty) => bucket.closed[&ty],
            },
            Self::Empty => unreachable!(),
        }
    }

    pub(in crate::names::types) fn insert(&mut self, method: DefId, closed: Option<TypeId>) {
        match self {
            Self::Empty => *self = Self::One { method, closed },
            Self::One {
                method: previous,
                closed: prior,
            } => {
                let mut bucket = Box::<MethodBuckets>::default();
                bucket.push(*previous, *prior);
                bucket.push(method, closed);
                *self = Self::Many(bucket);
            }
            Self::Many(bucket) => bucket.push(method, closed),
        }
    }
}

impl MethodBuckets {
    fn push(&mut self, method: DefId, closed: Option<TypeId>) {
        self.all.push(method);
        if let Some(ty) = closed {
            self.closed.insert(ty, method);
        } else {
            self.open.push(method);
        }
    }
}

pub(in crate::names::types) fn closed_shape(types: &Types, ty: TypeId) -> Option<TypeId> {
    (!types.has_regions(ty) && !types.has_parameters(ty)).then_some(ty)
}

pub(in crate::names::types) fn inherent_head<T: Copy>(
    graph: &Graph,
    types: &Types,
    shape: Shape<T>,
) -> Option<DefId> {
    match shape {
        Shape::Aggregate(def, ..) => Some(def),
        Shape::Object(_, bounds) => types.object_principal(bounds),
        Shape::Slice(_) => graph.role(crate::names::source_bindings::Role::SliceLen),
        Shape::Primitive(primitive) if graph.has_source_sysroot() => {
            graph.primitive_definition(primitive.ordinal())
        }
        Shape::Pointer(..)
        | Shape::Array(..)
        | Shape::DependentArray(..)
        | Shape::Never
        | Shape::Tuple(_)
        | Shape::Function { .. } => graph.source_inherent_root(),
        _ => None,
    }
}

pub(in crate::names::types) fn valid_slice_length_signature(
    types: &Types,
    target: TypeId,
    signature: Shape<TypeId>,
) -> bool {
    use crate::literal::number::IntType;
    matches!(types.get(target), Shape::Slice(_))
        && matches!(signature, Shape::Function { parameters, result, unsafe_: false, abi: store::Abi::Rust, variadic: false, .. }
            if result == Primitive::Integer(IntType::Usize).ty()
                && matches!(types.lists.get(parameters), [receiver]
                    if matches!(types.get(*receiver), Shape::Reference(false, _, referent) if referent == target)))
}

#[derive(Default)]
pub(super) struct Associated {
    inventory: Inventory,
    scopes: HashMap<ScopeId, u32>,
    headers: Vec<Option<Header>>,
    trait_defs: HashMap<Site, DefId>,
    trait_aliases: Vec<(DefId, DefId)>,
    type_members: Vec<(Owner, DefId)>,
    inherent_types: Vec<(Owner, DefId)>,
    constant_members: Vec<(Owner, DefId)>,
    coherence: Coherence,
}

#[derive(Clone)]
struct Header {
    target: TypeId,
    binder: Binder,
}

impl Owner {
    fn lower_target(
        self,
        checker: &mut Checker<'_>,
        terms: &mut Terms,
        facts: &mut Vec<(Site, Term)>,
    ) -> Result<Option<Header>> {
        let owner = self;
        let def = owner.self_def;
        let site = checker.graph.def(def).source_site()?;
        let item = checker.item(site).clone();
        if matches!(owner.kind, OwnerKind::TraitImpl(trait_def)
            if Some(trait_def) == checker.graph.language_drop)
        {
            return Ok(None);
        }
        checker.complete_parameter_declarations(def)?;
        let mut binder = checker.nominal_binder(site, item.generics)?;
        let target = match item.kind {
            ItemKind::Trait { .. } => {
                let OwnerKind::Trait(trait_def) = owner.kind else {
                    unreachable!()
                };
                if let Some(self_type) = checker.typed.definitions[def.index()] {
                    self_type
                } else {
                    checker.require_trait_identity(trait_def)?
                }
            }
            ItemKind::Impl {
                target,
                negative,
                unsafe_,
                ..
            } => {
                if matches!(owner.kind, OwnerKind::Inherent) && (negative || unsafe_) {
                    return Err(checker.error(site, "inherent impls cannot be unsafe or negative"));
                }
                binder.mode = LifetimeMode::ImplHeader;
                let mut lower = Annotation::new(checker, terms, facts, None, None);
                lower.frames.push(binder);
                lower.projection_owner = Some(def);
                lower.projections.impl_header = matches!(owner.kind, OwnerKind::TraitImpl(_));
                let target_source = site.child(target);
                let target = lower.lower(target_source, 0)?.resolved_type()?;
                binder = lower.frames.pop().ok_or(Missing("active frame"))?;
                checker.publish_type_facts(facts)?;
                if matches!(owner.kind, OwnerKind::TraitImpl(_)) {
                    checker.reserve_trait_subject_shape(def, target);
                }
                if matches!(owner.kind, OwnerKind::Inherent) {
                    checker.check_inherent_target(site, target_source, target)?;
                }
                target
            }
            _ => unreachable!(),
        };
        checker.typed.definitions[def.index()] = Some(target);
        if checker.listing.types {
            checker.typed.record(site, target);
        }
        for lifetime in binder.names.values_mut() {
            lifetime.predicate = true;
        }
        Ok(Some(Header { target, binder }))
    }

    fn lower_application(
        self,
        checker: &mut Checker<'_>,
        header: &mut Header,
    ) -> Result<(Option<super::traits::Application>, List)> {
        let source = checker.graph.def(self.self_def).source_site()?;
        let item = checker.item(source).clone();
        let mut inputs = Vec::new();
        if !matches!(self.kind, OwnerKind::Trait(_))
            && checker.typed.types.has_regions(header.target)
        {
            inputs.push(header.target);
        }
        let application = if let OwnerKind::TraitImpl(def) = self.kind {
            Some(checker.prepare_trait_impl(
                (def, self.self_def),
                source,
                &item,
                header.target,
                &mut header.binder,
                &mut inputs,
            )?)
        } else {
            None
        };
        if !matches!(self.kind, OwnerKind::Trait(_)) && header.binder.next != 0 {
            checker
                .typed
                .contracts
                .arities
                .insert(self.self_def, header.binder.next);
        }
        Ok((application, checker.typed.types.lists.intern(&inputs)))
    }

    fn lower_predicates(
        self,
        checker: &mut Checker<'_>,
        header: &Header,
    ) -> Result<(DefId, Vec<(Site, Predicate)>)> {
        let source = checker.graph.def(self.self_def).source_site()?;
        let item = checker.item(source).clone();
        let (owner, predicates) = match self.kind {
            OwnerKind::Trait(def) => (
                def,
                checker.trait_supertraits(def, header.target, source, &item)?,
            ),
            _ => (self.self_def, Vec::new()),
        };
        let predicates = checker.predicates_with_binder(
            owner,
            source,
            &item,
            header.binder.clone(),
            predicates,
        )?;
        if matches!(self.kind, OwnerKind::Inherent) {
            checker.check_impl_parameter_coverage(
                owner,
                source,
                header.target,
                None,
                &predicates,
            )?;
        }
        Ok((owner, predicates))
    }
}

impl TypedCrate {
    pub(super) fn nominal_parameter_outlives(&self, ty: TypeId) -> bool {
        let Shape::Aggregate(owner, ..) = self.types.get(ty) else {
            return false;
        };
        self.contracts.nominals.get(&owner).is_some_and(|nominal| {
            nominal
                .declared
                .iter()
                .any(|&(_, predicate)| matches!(predicate, Predicate::Type(..)))
        })
    }
}

impl Checker<'_> {
    pub(super) fn require_trait_identity(&mut self, definition: DefId) -> Result<TypeId> {
        let schema = self.typed.traits.schemas[&definition];
        if let Some(ty) = self.typed.definitions[schema.self_def.index()] {
            return Ok(ty);
        }
        let source = self.graph.def(definition).source_site()?;
        let item = self.item(source).clone();
        let ty = self.trait_self_type(definition, schema.self_def, source, &item)?;
        self.typed.definitions[schema.self_def.index()] = Some(ty);
        self.complete_parameter_declarations(definition)?;
        self.record_trait_identity(definition, ty, schema.lifetimes)?;
        Ok(ty)
    }
}

impl Associated {
    pub(super) fn collect(checker: &Checker<'_>) -> FactResult<Self> {
        let mut result = Self::default();
        if !checker.for_lowir && !checker.listing.semantics {
            return Ok(result);
        }
        for (index, def) in checker.graph.definitions.locals() {
            let Some(site) = def.site else { continue };
            if matches!(def.kind, Kind::Trait | Kind::TraitAlias) {
                result.trait_defs.insert(site, DefId::new(index));
            }
            if def.kind == Kind::Alias
                && let Some(&owner) = result.scopes.get(&def.scope)
            {
                let owner: Owner = result.inventory.owners[owner as usize];
                if matches!(owner.kind, OwnerKind::Inherent) {
                    if checker.for_lowir || checker.inspect_traits {
                        result.inherent_types.push((owner, DefId::new(index)));
                    }
                } else {
                    result.type_members.push((owner, DefId::new(index)));
                }
            }
            if def.kind == Kind::Const
                && (checker.for_lowir || checker.inspect_traits)
                && let Some(&owner) = result.scopes.get(&def.scope)
            {
                result
                    .constant_members
                    .push((result.inventory.owners[owner as usize], DefId::new(index)));
            }
            if def.kind != Kind::SelfType || !matches!(checker.syntax(site), Syntax::Item(..)) {
                continue;
            }
            let (kind, unsafe_) = match checker.item(site).kind {
                ItemKind::Trait { unsafe_, .. } => {
                    (OwnerKind::Trait(result.trait_defs[&site]), unsafe_)
                }
                ItemKind::TraitAlias(_) => {
                    result
                        .trait_aliases
                        .push((result.trait_defs[&site], DefId::new(index)));
                    continue;
                }
                ItemKind::Impl {
                    trait_path: Some(path),
                    unsafe_,
                    ..
                } => {
                    let Some(trait_def) = checker.resolved_type(site.child(path)) else {
                        continue;
                    };
                    if Some(trait_def) == checker.graph.language_drop && !checker.listing.semantics
                    {
                        continue;
                    }
                    (OwnerKind::TraitImpl(trait_def), unsafe_)
                }
                ItemKind::Impl {
                    trait_path: None,
                    unsafe_,
                    ..
                } => (OwnerKind::Inherent, unsafe_),
                _ => continue,
            };
            let owner = crate::source::output_index(result.inventory.owners.len())?;
            result.scopes.insert(def.scope, owner);
            result.inventory.owners.push(Owner {
                self_def: DefId::new(index),
                kind,
                unsafe_,
            });
        }
        Ok(result)
    }

    pub(super) fn owns(&self, scope: ScopeId) -> bool {
        self.scopes.contains_key(&scope)
    }

    pub(super) fn is_empty(&self) -> bool {
        self.scopes.is_empty()
    }

    pub(super) fn prepare(
        &mut self,
        checker: &mut Checker<'_>,
        drops: &super::destruction::DropImpls,
        (terms, facts): (&mut Terms, &mut Vec<(Site, Term)>),
        const_formation: bool,
    ) -> Result<HashMap<DefId, Method>> {
        if checker.graph.auto_markers.is_some() {
            checker.reserve_auto_trait_cache();
        }
        for &(alias, self_def) in &self.trait_aliases {
            checker.reserve_trait_alias(alias, self_def)?;
        }
        for owner in &self.inventory.owners {
            if let OwnerKind::Trait(def) = owner.kind {
                let site = checker.graph.def(def).source_site()?;
                let item = checker.item(site);
                let generics = item.generics;
                let ItemKind::Trait {
                    auto,
                    bounds,
                    items,
                    ..
                } = item.kind
                else {
                    unreachable!();
                };
                if auto {
                    if !checker.features.traits.auto_traits {
                        return Err(
                            checker.error(site, "auto traits require the auto_traits feature")
                        );
                    }
                    if ![generics, bounds, item.where_clause, items]
                        .into_iter()
                        .all(|children| checker.children(site, children).len() == 0)
                    {
                        return Err(checker.error(
                            site,
                            "auto traits cannot declare parameters, bounds, or members",
                        ));
                    }
                    checker.reserve_auto_trait_cache();
                }
                let binder = checker.nominal_binder(site, generics)?;
                checker.typed.traits.schemas.insert(
                    def,
                    super::traits::Schema {
                        self_def: owner.self_def,
                        lifetimes: binder.next,
                        unsafe_: owner.unsafe_,
                        auto,
                        sized_self: false,
                    },
                );
                if binder.next != 0 {
                    checker.typed.contracts.arities.insert(def, binder.next);
                }
            }
        }
        if checker.graph.has_source_sysroot() {
            checker.propagate_sized_self(&self.inventory.owners, &self.trait_aliases)?;
        }
        let drop_signatures = if checker.listing.semantics {
            // Reserve trait Self identities before forming their written
            // parameters, including arguments in forward trait bounds.
            for owner in &self.inventory.owners {
                if let OwnerKind::Trait(def) = owner.kind {
                    let site = checker.graph.def(def).source_site()?;
                    let item = checker.item(site).clone();
                    let self_type = checker.trait_self_type(def, owner.self_def, site, &item)?;
                    checker.typed.definitions[owner.self_def.index()] = Some(self_type);
                }
            }
            for owner in &self.inventory.owners {
                if let OwnerKind::Trait(def) = owner.kind {
                    let self_type = checker.typed.definition_type(owner.self_def)?;
                    checker.complete_parameter_declarations(def)?;
                    let lifetimes = checker.typed.traits.schemas[&def].lifetimes;
                    checker.record_trait_identity(def, self_type, lifetimes)?;
                }
            }
            drops.prepare_signatures(checker, terms, facts)?
        } else {
            HashMap::default()
        };
        let early_methods = self.needs_early_methods(checker, const_formation);
        let needs_readiness = early_methods
            || checker.inspect_source_types() && checker.inspect_traits
            || checker.typed.source_constant_ids.is_some()
            || (checker.for_lowir || checker.inspect_traits)
                // A dyn type in an impl header needs the principal trait's
                // Self and supertraits, even if that trait is declared later.
                && (checker.graph.syntax_features.trait_objects
                    || !self.type_members.is_empty() || !self.constant_members.is_empty());
        if needs_readiness && !self.type_members.is_empty() {
            super::traits::results::AssociatedResults::reserve(checker, &self.type_members)?;
        }
        if needs_readiness || checker.typed.traits.constants.is_some() {
            super::traits::constants::AssociatedConstants::reserve(
                checker,
                &self.constant_members,
                &self.inventory.owners,
            )?;
        }
        if needs_readiness {
            self.prepare_demanded_headers(checker, terms, facts, early_methods)?;
            checker.prepare_specializations()?;
            if !self.type_members.is_empty() {
                super::traits::results::AssociatedResults::complete(checker, &self.type_members)?;
            }
        } else {
            self.prepare_linear_headers(checker, terms, facts)?;
            super::traits::results::AssociatedResults::register(checker, &self.type_members)?;
            checker.register_trait_headers()?;
            checker.prepare_specializations()?;
        }
        self.prepare_inherent_types(checker)?;
        for (alias, _) in std::mem::take(&mut self.trait_aliases) {
            checker.finish_trait_alias(alias)?;
        }
        if checker.inspect_traits {
            self.inventory.members.extend(
                self.type_members
                    .iter()
                    .chain(&self.inherent_types)
                    .map(|&(_, def)| Member {
                        def,
                        owner: self.scopes[&checker.graph.def(def).scope],
                        receiver: None,
                    }),
            );
        }
        self.inventory
            .members
            .extend(self.constant_members.iter().map(|&(_, def)| Member {
                def,
                owner: self.scopes[&checker.graph.def(def).scope],
                receiver: None,
            }));
        Ok(drop_signatures)
    }

    fn target_order(
        &self,
        inspect: bool,
        inspect_traits: bool,
    ) -> impl Iterator<Item = usize> + '_ {
        let headers = 0..self.inventory.owners.len();
        let first = move |index: &usize| {
            let kind = self.inventory.owners[*index].kind;
            if inspect_traits {
                !matches!(kind, OwnerKind::Inherent)
            } else {
                matches!(kind, OwnerKind::TraitImpl(_))
            }
        };
        headers
            .clone()
            .take(if inspect { headers.len() } else { 0 })
            .filter(first)
            .chain(headers.filter(move |index| !inspect || !first(index)))
    }

    fn prepare_linear_headers(
        &mut self,
        checker: &mut Checker<'_>,
        terms: &mut Terms,
        facts: &mut Vec<(Site, Term)>,
    ) -> Result<()> {
        self.inventory.predicates = std::mem::take(&mut checker.typed.associated.predicates);
        // Keep the canonical type ordering of the inspection modes.
        let mut headers = Vec::with_capacity(self.inventory.owners.len());
        headers.resize_with(self.inventory.owners.len(), || None);
        for index in self.target_order(checker.listing.semantics, false) {
            headers[index] = self.inventory.owners[index].lower_target(checker, terms, facts)?;
        }
        self.headers = headers;
        for (&owner, header) in self.inventory.owners.iter().zip(&mut self.headers) {
            let Some(header) = header else { continue };
            let (application, inputs) = owner.lower_application(checker, header)?;
            let (predicate_owner, predicates) = owner.lower_predicates(checker, header)?;
            if let Some(application) = application {
                let source = checker.graph.def(owner.self_def).source_site()?;
                checker.check_trait_parameter_coverage(
                    owner.self_def,
                    source,
                    application,
                    &predicates,
                )?;
                checker.typed.traits.headers.push((
                    owner.self_def,
                    application,
                    header.binder.next,
                ));
            }
            if inputs != List::EMPTY {
                self.inventory.header_inputs.insert(owner.self_def, inputs);
            }
            if !predicates.is_empty() {
                self.inventory
                    .predicates
                    .insert(predicate_owner, predicates);
            }
        }
        checker.typed.associated.predicates = std::mem::take(&mut self.inventory.predicates);
        Ok(())
    }

    pub(super) fn function(
        &mut self,
        checker: &mut Checker<'_>,
        id: DefId,
        source: Site,
        item: &Item,
        (terms, facts): (&mut Terms, &mut Vec<(Site, Term)>),
    ) -> Result<()> {
        let index = self.scopes[&checker.graph.def(id).scope];
        let owner = self.inventory.owners[index as usize];
        let header = self.headers[index as usize]
            .as_ref()
            .ok_or(Missing("headers entry"))?;
        let receiver = checker.declare_associated_function(
            id,
            source,
            item,
            (owner, header),
            (terms, facts),
        )?;
        self.inventory.members.push(Member {
            def: id,
            owner: index,
            receiver,
        });
        Ok(())
    }

    pub(super) fn finish(mut self, checker: &mut Checker<'_>) -> Result<()> {
        self.finish_early_methods(checker);
        let imports = &mut checker.typed.associated;
        let imported_members = !imports.owners.is_empty();
        if imported_members {
            let base = u32::try_from(self.inventory.owners.len())?;
            self.inventory.owners.append(&mut imports.owners);
            self.inventory
                .members
                .extend(imports.members.drain(..).map(|mut member| {
                    member.owner += base;
                    member
                }));
        }
        // `member` binary-searches this table. Methods are declared in
        // target order and associated constants follow them, so it is
        // sorted here whatever the mode.
        self.inventory
            .members
            .sort_unstable_by_key(|member| member.def);
        for member in &self.inventory.members {
            if checker.graph.def(member.def).kind != Kind::Function {
                continue;
            }
            let owner = self.inventory.owners[member.owner as usize];
            if !matches!(owner.kind, OwnerKind::Inherent) {
                continue;
            }
            let Some(source) = checker.graph.def(owner.self_def).site else {
                continue;
            };
            let target = checker.typed.definition_type(owner.self_def)?;
            let types = &checker.typed.types;
            let nominal = inherent_head(checker.graph, types, types.get(target))
                .ok_or(Missing("receiver type"))?;
            let def = checker.graph.def(member.def);
            let key = (nominal, def.name);
            let mut methods = checker.inherent.names.remove(&key).unwrap_or_default();
            let closed = closed_shape(&checker.typed.types, target);
            self.coherence
                .inherent(checker, owner.self_def, source, target, &methods, closed)?;
            methods.insert(member.def, closed);
            checker.inherent.names.insert(key, methods);
        }
        self.inventory.predicates = std::mem::take(&mut checker.typed.associated.predicates);
        self.inventory
            .header_inputs
            .extend(std::mem::take(&mut checker.typed.associated.header_inputs));
        self.retain_parameter_outlives_inputs(checker)?;
        self.inventory.paths = std::mem::take(&mut checker.typed.associated.paths);
        self.inventory.calls = std::mem::take(&mut checker.typed.associated.calls);
        self.inventory.wide_receiver_borrows =
            std::mem::take(&mut checker.typed.associated.wide_receiver_borrows);
        self.inventory.legacy_receiver_tails =
            checker.typed.associated.legacy_receiver_tails.take();
        checker.typed.associated = self.inventory;
        let inventory = std::mem::take(&mut checker.typed.associated);
        let result = checker
            .complete_trait_members(&inventory)
            .and_then(|()| checker.validate_constant_members());
        checker.typed.associated = inventory;
        result
    }

    fn retain_parameter_outlives_inputs(&mut self, checker: &mut Checker<'_>) -> FactResult<()> {
        // Nominal predicates are complete here. Keep a receiver with an
        // implicit bound such as T: 'static even if its type has no region
        // arguments. The existing header table supplies the method and call
        // proofs with the same written input.
        for (&owner, header) in self.inventory.owners.iter().zip(&self.headers) {
            let Some(header) = header else { continue };
            let ty = header.target;
            if matches!(owner.kind, OwnerKind::Trait(_))
                || checker.typed.types.has_regions(ty)
                || !checker.typed.types.has_parameters(ty)
                || !checker.typed.nominal_parameter_outlives(ty)
            {
                continue;
            }
            let Shape::Aggregate(def, ..) = checker.typed.types.get(ty) else {
                unreachable!()
            };
            let source = checker
                .graph
                .def(owner.self_def)
                .site
                .ok_or(Missing("declaration site"))?;
            let ItemKind::Impl { target, .. } = checker.item(source).kind else {
                unreachable!()
            };
            if checker.resolved_type(source.child(target)) != Some(def) {
                continue;
            }
            let inputs = self
                .inventory
                .header_inputs
                .entry(owner.self_def)
                .or_insert(List::EMPTY);
            let lists = &mut checker.typed.types.lists;
            let mut written = lists.get(*inputs).to_vec();
            written.push(ty);
            *inputs = lists.intern(&written);
        }
        Ok(())
    }
}

impl Checker<'_> {
    fn declare_associated_function(
        &mut self,
        id: DefId,
        source: Site,
        item: &Item,
        (owner, header): (Owner, &Header),
        (terms, facts): (&mut Terms, &mut Vec<(Site, Term)>),
    ) -> Result<Option<(TypeId, u32)>> {
        let checker = self;
        if checker
            .graph
            .role(crate::names::source_bindings::Role::SliceLen)
            == Some(id)
            && owner.kind != OwnerKind::Inherent
        {
            return Err(checker.error(source, "slice_len_fn requires an actual inherent method"));
        }
        let target = header.target;
        let input = checker.method_receiver(source, item, target)?;
        let predicate_owner = if let OwnerKind::Trait(trait_def) = owner.kind {
            checker.check_trait_member(source, item, input)?;
            checker
                .typed
                .traits
                .method_traits
                .insert(id, (trait_def, owner.self_def));
            checker
                .typed
                .traits
                .method_names
                .insert((trait_def, checker.graph.def(id).name), id);
            trait_def
        } else {
            if matches!(owner.kind, OwnerKind::TraitImpl(_)) {
                if checker.typed.target_features(id).implicit_safety() {
                    return Err(checker.error(
                        source,
                        "target_feature cannot be applied to a safe trait method",
                    ));
                }
                checker.check_implementation_member(source, item)?;
            }
            owner.self_def
        };
        let predicates = checker
            .typed
            .associated
            .predicates
            .get(&predicate_owner)
            .cloned()
            .unwrap_or_default();
        let method = Method {
            owner: predicate_owner,
            input,
            binder: header.binder.clone(),
            target,
            predicates,
            destructor: false,
        };
        checker.record_const_method(id, owner, predicate_owner, source)?;
        let projected_self =
            checker.declare_function(id, source, item, (terms, facts), Some(method))?;
        let Shape::Item(_, sig, ..) = checker.typed.types.get(checker.typed.definition_type(id)?)
        else {
            unreachable!();
        };
        let receiver = if let Some((parameter, ..)) = input {
            let target = projected_self.unwrap_or(target);
            Some(checker.validate_receiver(id, parameter, sig, (predicate_owner, target))?)
        } else {
            None
        };
        let captures = checker.generics.range(predicate_owner);
        let trait_self = matches!(owner.kind, OwnerKind::Trait(_)).then_some(owner.self_def);
        if !captures.is_empty() || trait_self.is_some() {
            let own = checker.generics.range(id);
            checker.typed.templates.insert(
                id,
                instances::Template::new(
                    trait_self.into_iter().chain(
                        captures
                            .chain(own)
                            .map(|slot| checker.generics.parameters[slot].def),
                    ),
                ),
            );
        }
        if !matches!(owner.kind, OwnerKind::Trait(_)) {
            checker.inherent.methods.insert(id, owner.self_def);
        }
        Ok(receiver)
    }
    fn check_inherent_target(&self, impl_site: Site, source: Site, target: TypeId) -> Result<()> {
        let types = &self.typed.types;
        let shape = types.get(target);
        let head = inherent_head(self.graph, types, shape);
        let primitive = matches!(
            shape,
            Shape::Primitive(_)
                | Shape::Slice(_)
                | Shape::Array(..)
                | Shape::DependentArray(..)
                | Shape::Pointer(..)
                | Shape::Never
                | Shape::Tuple(_)
                | Shape::Function { .. }
        );
        if head.is_some_and(|def| self.graph.def(def).site.is_some())
            || primitive && self.graph.source_provider()
        {
            return Ok(());
        }
        if (primitive
            || head.is_some_and(|head| {
                self.graph
                    .incoherent_inherent_heads
                    .as_ref()
                    .is_some_and(|heads| heads.contains(&head))
            }))
            && let Some(members) = &self.graph.incoherent_inherent_members
            && let ItemKind::Impl { items, .. } = self.item(impl_site).kind
        {
            let file = self.graph.modules.file(source.file);
            if file
                .arena
                .children(items)
                .filter_map(|node| file.unwrap(node))
                .all(|node| {
                    members.contains(&Site {
                        file: impl_site.file,
                        node,
                    })
                })
            {
                return Ok(());
            }
        }
        let message = if matches!(shape, Shape::Object(..)) {
            "inherent object impl requires a principal trait"
        } else {
            "inherent impl requires a local nominal type"
        };
        Err(self.error(source, message))
    }

    pub(in crate::names::types) fn check_self_arguments(&self, site: Site) -> Result<()> {
        if let Some(arguments) = path_arguments(self, site, false)?
            && !arguments.is_empty()
        {
            return Err(self.error(site, "Self cannot take lifetime arguments"));
        }
        Ok(())
    }

    fn captures_impl_parameters(&self, owner: DefId, target: TypeId) -> bool {
        if self.parameterized(owner) {
            return true;
        }
        let mut walk = regions::types::Walk::default();
        walk.summary(&self.typed, target)
            .free
            .iter()
            .any(|region| matches!(region, Region::Bound { .. }))
    }

    pub(in crate::names::types) fn check_const_self_capture(
        &self,
        source: Site,
        owner: DefId,
    ) -> Result<()> {
        let types = &self.typed.types;
        if self.typed.definitions[owner.index()].is_some_and(|ty| {
            types.has_parameters(ty)
                || types.has_regions(ty) && self.captures_impl_parameters(owner, ty)
        }) {
            return Err(self.error(source, super::CONST_CAPTURE));
        }
        Ok(())
    }

    pub(in crate::names::types) fn check_self_constructor_captures(&self) -> Result<()> {
        use crate::names::ScopeFlags;
        if (!self.for_lowir && !self.listing.semantics)
            || self.typed.associated.owners.is_empty() && self.graph.language_drop.is_none()
        {
            return Ok(());
        }
        let mut captures = HashMap::default();
        for reference in &self.graph.references {
            let Target::SelfConstructor(owner) = reference.target else {
                continue;
            };
            if self.graph.def(owner).kind != Kind::SelfType {
                continue;
            }
            let Some(target) = self.typed.definitions[owner.index()] else {
                continue;
            };
            if !*captures
                .entry(owner)
                .or_insert_with(|| self.captures_impl_parameters(owner, target))
            {
                continue;
            }
            let target_scope = self.graph.def(owner).scope;
            let mut scope = reference.scope;
            while scope != target_scope {
                let data = self.graph.scope(scope);
                if data.flags.has(ScopeFlags::BARRIER)
                    && !data.flags.has(ScopeFlags::INHERIT_GENERICS)
                {
                    return Err(self.error(
                        reference.site,
                        "Self constructor cannot capture outer implementation parameters",
                    ));
                }
                let Some(parent) = data.parent else { break };
                scope = parent;
            }
        }
        Ok(())
    }

    fn method_receiver(
        &self,
        source: Site,
        item: &Item,
        target: TypeId,
    ) -> Result<Option<(Site, Site, InputType)>> {
        let ItemKind::Function { parameters, .. } = item.kind else {
            unreachable!()
        };
        for (index, parameter) in self
            .children(source, parameters)
            .filter_map(|s| self.graph.unwrapped(s))
            .enumerate()
        {
            let Syntax::Parameter(pattern, annotation) = self.syntax(parameter) else {
                continue;
            };
            let receiver = parameter.child(pattern);
            let (binding, ty) = match self.syntax(receiver) {
                Syntax::ReferencePattern(mutable, binding)
                    if self.is_self_binding(parameter.child(binding)) =>
                {
                    (
                        parameter.child(binding),
                        InputType::Receiver {
                            site: receiver,
                            named: false,
                            mutable,
                            target,
                            elide_output: true,
                        },
                    )
                }
                Syntax::Receiver(mutable, _) => (
                    receiver,
                    InputType::Receiver {
                        site: receiver,
                        named: true,
                        mutable,
                        target,
                        elide_output: true,
                    },
                ),
                _ if self.is_self_binding(receiver) => (
                    receiver,
                    annotation.map_or(InputType::ValueReceiver(target), |ty| {
                        InputType::ExplicitReceiver(parameter.child(ty), target)
                    }),
                ),
                _ => continue,
            };
            if index != 0 {
                return Err(self.error(parameter, "self receiver must be the first parameter"));
            }
            return Ok(Some((parameter, binding, ty)));
        }
        Ok(None)
    }

    fn validate_receiver(
        &mut self,
        def: DefId,
        site: Site,
        signature: TypeId,
        (owner, target): (DefId, TypeId),
    ) -> Result<(TypeId, u32)> {
        let Shape::Function {
            parameters,
            binders,
            ..
        } = self.typed.types.get(signature)
        else {
            unreachable!();
        };
        let receiver = self.typed.types.lists.get(parameters)[0];
        let mut base = receiver;
        let mut pointer = false;
        let mut mismatch = "receiver must be Self or a reference to Self";
        let mut legacy = None;
        let mut legacy_path = Vec::new();
        let mut pinned = None;
        for depth in 0..=128 {
            let typed = &self.typed;
            let matching_head = match (typed.types.get(base), typed.types.get(target)) {
                (Shape::Aggregate(a, ..), Shape::Aggregate(b, ..))
                | (Shape::Parameter(a, _), Shape::Parameter(b, _)) => a == b,
                _ => base == target,
            };
            if matching_head && !pointer {
                match self.receiver_identity(def, site, base, target, binders) {
                    Ok(()) => {
                        if let Some(pinned) = pinned
                            && !self.inspect_legacy_receivers()
                        {
                            self.check_source_wrapped_receiver(
                                (def, owner),
                                site,
                                (pinned, target),
                                binders,
                                None,
                            )?;
                        }
                        self.typed
                            .associated
                            .record_legacy_receiver_tail(def, legacy_path);
                        return Ok((receiver, depth));
                    }
                    Err(message) => {
                        if pinned.is_none() {
                            mismatch = message;
                        }
                    }
                }
            }
            if let Some((layer, child)) = receiver_type_step(self.graph, &typed.types, base) {
                if !legacy_path.is_empty() {
                    legacy_path.push(layer);
                }
                pointer = layer == ReceiverLayer::Pin;
                if pointer {
                    pinned.get_or_insert(base);
                    mismatch = legacy::RECEIVER_TARGET;
                }
                base = child;
            } else if let Shape::Aggregate(head, ..) = typed.types.get(base)
                && self
                    .graph
                    .role(crate::names::source_bindings::Role::LegacyReceiver)
                    .is_some()
            {
                let work = match &mut legacy {
                    Some(work) => work,
                    None => legacy.insert(Box::new(LegacyReceiverProof::new(
                        self,
                        site,
                        (def, owner),
                        binders,
                    )?)),
                };
                let Some(child) = work.target(self, site, base)? else {
                    break;
                };
                if child == base {
                    break;
                }
                legacy_path.push(ReceiverLayer::Legacy(head));
                base = child;
                pointer = false;
            } else {
                break;
            }
        }
        Err(self.error(site, mismatch))
    }

    fn receiver_identity(
        &self,
        def: DefId,
        site: Site,
        base: TypeId,
        target: TypeId,
        binders: u32,
    ) -> std::result::Result<(), &'static str> {
        if base == target {
            return Ok(());
        }
        let typed = &self.typed;
        let mut terms = Terms::default();
        terms
            .relate(
                &typed.types,
                base.into(),
                target.into(),
                super::super::terms::Relation::Equal,
                true,
            )
            .map_err(
                |_| "receiver type does not match Self: invalid lifetime constraint identity",
            )?;
        let mut proof = regions::Proof::default();
        proof.start(binders, 0, &[]);
        if let Some(contract) = typed.contracts.signatures.get(&def) {
            for &(source, predicate) in &contract.predicates {
                proof.predicate(typed, predicate, true, source);
            }
        }
        for (a, b) in terms.region_pairs {
            proof.predicate(typed, Predicate::Region(a, b), false, site);
            proof.predicate(typed, Predicate::Region(b, a), false, site);
        }
        proof.check(self.graph, site).map_err(
            |_| "receiver type does not match Self: required lifetime does not outlive its target",
        )
    }
}

impl Checker<'_> {
    fn has_inherent_trait_bounds(&self, owner: DefId) -> bool {
        self.typed
            .associated
            .predicates
            .get(&owner)
            .is_some_and(|predicates| {
                predicates
                    .iter()
                    .any(|&(_, predicate)| matches!(predicate, Predicate::Trait(_)))
            })
    }

    pub(in crate::names::types) fn validate_deferred_inherent_overlaps(&mut self) -> Result<()> {
        let deferred = std::mem::take(&mut self.inherent.deferred_overlaps);
        if deferred.is_empty() {
            return Ok(());
        }
        let mut coherence = Coherence::default();
        for (left, right, source) in deferred {
            let left_type = self.typed.definition_type(left)?;
            let right_type = self.typed.definition_type(right)?;
            let checkpoint = self.typed.types.checkpoint();
            let overlaps =
                coherence.overlap(self, source, (left, left_type), (right, right_type), true);
            self.typed.types.rewind(checkpoint);
            if overlaps? {
                return Err(self.error(
                    source,
                    "duplicate inherent method in overlapping implementations",
                ));
            }
        }
        Ok(())
    }
}

#[derive(Default)]
struct Coherence {
    terms: Terms,
    work: usize,
}

impl Coherence {
    fn inherent(
        &mut self,
        checker: &mut Checker<'_>,
        owner: DefId,
        source: Site,
        target: TypeId,
        candidates: &MethodSet,
        closed: Option<TypeId>,
    ) -> Result<()> {
        for index in 0..candidates.count(closed) {
            let other = candidates.candidate(closed, index);
            self.work += 1;
            if self.work > 1_000_000 {
                return Err(checker.error(source, "method candidate work budget exhausted"));
            }
            let other_owner = checker.inherent.methods[&other];
            let other_type = checker.typed.definition_type(other_owner)?;
            let checkpoint = checker.typed.types.checkpoint();
            let overlaps = self.overlap(
                checker,
                source,
                (owner, target),
                (other_owner, other_type),
                false,
            );
            checker.typed.types.rewind(checkpoint);
            if overlaps? {
                if checker.has_inherent_trait_bounds(owner)
                    || checker.has_inherent_trait_bounds(other_owner)
                {
                    checker.inherent.defer_overlap(other_owner, owner, source);
                    continue;
                }
                return Err(checker.error(
                    source,
                    "duplicate inherent method in overlapping implementations",
                ));
            }
        }
        Ok(())
    }

    fn overlap(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        left: (DefId, TypeId),
        right: (DefId, TypeId),
        check_traits: bool,
    ) -> Result<bool> {
        use super::super::terms::{Failure, Relation};
        self.terms.reset();
        let mut inputs = Vec::new();
        let mut free = HashMap::default();
        for owner in [left.0, right.0] {
            for parameter in &checker.generics.parameters[checker.generics.range(owner)] {
                let argument = match parameter.kind {
                    GenericKind::Type => Argument::Type(self.terms.variable(Class::Any)),
                    GenericKind::Const => {
                        Argument::Const(ConstArgument::Infer(self.terms.const_variable()))
                    }
                    GenericKind::Lifetime => unreachable!(),
                };
                inputs.push((*parameter, argument));
                free.insert(parameter.def, argument);
            }
        }
        let mut substitute = Substitute::new(
            &mut checker.typed.types,
            &mut self.terms,
            checker.graph,
            source,
            |def| free.get(&def).copied(),
        )
        .for_inherent_overlap();
        let left_ty = substitute.apply(left.1)?;
        let right_ty = substitute.apply(right.1)?;
        let types = &checker.typed.types;
        match self
            .terms
            .relate(types, left_ty, right_ty, Relation::Equal, true)
        {
            Ok(()) => {}
            Err(Failure::Budget) => {
                return Err(checker.error(source, "method candidate work budget exhausted"));
            }
            Err(_) => return Ok(false),
        }
        for (parameter, arg) in inputs {
            let Argument::Type(term) = arg else { continue };
            let term = self.terms.root(term);
            // A source-defined Copy bound uses trait headers. For a local nominal
            // type all possible impls are known here, even when its arguments
            // are inference variables. An upstream owner could add an impl.
            if parameter.required & super::generics::SOURCE_COPY != 0
                && let Some(Shape::Aggregate(owner, ..)) =
                    self.terms.shape(&checker.typed.types, term)
                && checker.graph.def(owner).site.is_some()
                && let Some(copy) = checker
                    .graph
                    .role(crate::names::source_bindings::Role::Copy)
                && !checker.indexed_candidate(copy, super::traits::selection::Head::Nominal(owner))
            {
                return Ok(false);
            }
            if !possible_capabilities(
                &checker.typed,
                &mut self.terms,
                term,
                parameter.sized,
                parameter.required,
                true,
            ) {
                return Ok(false);
            }
        }
        if check_traits {
            let mut trait_checks = Vec::new();
            for owner in [left.0, right.0] {
                for &(_, predicate) in checker.owner_predicates(owner) {
                    let Predicate::Trait(bound) = predicate else {
                        continue;
                    };
                    if let Shape::Parameter(param, _) = checker.typed.types.get(bound.subject) {
                        trait_checks.push((param, bound.definition));
                    }
                }
            }
            for (param, definition) in trait_checks {
                let Some(Argument::Type(term)) = free.get(&param).copied() else {
                    continue;
                };
                let term = self.terms.root(term);
                if let Some(Shape::Aggregate(owner, ..)) =
                    self.terms.shape(&checker.typed.types, term)
                    && (checker.graph.def(owner).site.is_some()
                        || checker.graph.def(definition).site.is_some())
                    && !checker.has_nominal_candidate(source, definition, owner)?
                {
                    return Ok(false);
                }
            }
        }
        Ok(true)
    }
}

pub(in crate::names::types) fn possible_capabilities(
    crate_data: &TypedCrate,
    terms: &mut Terms,
    root: Term,
    sized: bool,
    required: u8,
    coherence: bool,
) -> bool {
    use super::generics::{CLONE, COPY};
    let types = &crate_data.types;
    let mut pending = vec![(root, sized, required)];
    let mut seen = HashSet::default();
    while let Some((term, sized, required)) = pending.pop() {
        let term = terms.root(term);
        if !seen.insert((term, sized, required)) {
            continue;
        }
        match terms.shape(types, term) {
            Some(Shape::Slice(_) | Shape::Primitive(Primitive::Str)) if sized => return false,
            Some(Shape::Reference(true, _, referent))
                if required & (COPY | CLONE) != 0
                    && (!coherence || local_fundamental(types, terms, referent)) =>
            {
                return false;
            }
            Some(Shape::Slice(_) | Shape::Primitive(Primitive::Str))
                if !coherence && required & (COPY | CLONE) != 0 =>
            {
                return false;
            }
            Some(Shape::Aggregate(_, nominal, _, arguments)) if required & (COPY | CLONE) != 0 => {
                let nominal = &crate_data.aggregates.nominals[nominal as usize];
                if (required & COPY != 0 && !nominal.derives.copy)
                    || (required & (CLONE | COPY) == CLONE && !nominal.derives.clone)
                {
                    return false;
                }
                pending.extend(
                    terms
                        .item_arguments(types, term, arguments)
                        .iter()
                        .filter_map(|&argument| match argument {
                            Argument::Type(child) => Some((child, false, required)),
                            Argument::Const(_) => None,
                        }),
                );
            }
            Some(Shape::Array(child, _) | Shape::DependentArray(child, _)) => {
                pending.push((child, sized, required));
            }
            Some(Shape::Tuple(list)) => {
                for i in 0..terms.list_len(types, term, list) {
                    pending.push((terms.list_child(types, term, list, i), sized, required));
                }
            }
            _ => {}
        }
    }
    true
}

fn local_fundamental(types: &Types, terms: &mut Terms, mut term: Term) -> bool {
    loop {
        term = terms.root(term);
        match terms.shape(types, term) {
            Some(Shape::Reference(_, _, referent)) => term = referent,
            Some(Shape::Aggregate(..)) => return true,
            _ => return false,
        }
    }
}
