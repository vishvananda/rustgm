use super::{
    Argument, Class, ConstArgument, DefId, ExpansionError, Graph, HashMap, List, Predicate, Region,
    Result, Shape, Site, Term, Terms, TypeId, Types, regions, store, substitute_length,
};
use crate::names::types::FactResult;
use crate::names::types::store::ObjectBound;
use crate::source::Missing;

mod inserted;

#[derive(Clone, Copy)]
enum Work {
    Visit(TypeId, u32),
    Finish(TypeId, u32),
}

struct RegionArguments<'a> {
    environment: regions::substitute::Substitution<'a>,
    signature_binders: Option<u32>,
    erase_pending: bool,
    erase_uncaptured: bool,
}

pub(in crate::names::types) struct DeferredProjection {
    pub member: DefId,
    pub original: TypeId,
    // A lexical walk stores the scope ID in the same slot as a depth walk.
    pub depth: u32,
    pub subject: Term,
    pub regions: List,
    pub arguments: Vec<Argument>,
    pub result: Term,
    pub family: Option<Box<DeferredFamily>>,
}

#[derive(Default)]
pub(in crate::names::types) struct LexicalScopes {
    entries: Vec<LexicalScope>,
    children: HashMap<(TypeId, u32), u32>,
}

pub(in crate::names::types) struct LexicalScope {
    pub parent: u32,
    pub depth: u32,
    pub binders: u32,
    pub proof: u32,
}

impl LexicalScopes {
    pub(in crate::names::types) fn clear(&mut self) {
        self.entries.clear();
        self.children.clear();
    }

    pub(in crate::names::types) fn get(&self, scope: u32) -> &LexicalScope {
        &self.entries[scope as usize - 1]
    }

    pub(in crate::names::types) fn set_proof(&mut self, scope: u32, proof: u32) {
        self.entries[scope as usize - 1].proof = proof;
    }

    pub(in crate::names::types) fn depth(&self, scope: u32) -> u32 {
        if scope == 0 { 0 } else { self.get(scope).depth }
    }

    fn child(&mut self, ty: TypeId, parent: u32, binders: u32) -> FactResult<u32> {
        use std::collections::hash_map::Entry;
        let depth = self.depth(parent) + 1;
        match self.children.entry((ty, parent)) {
            Entry::Occupied(entry) => Ok(*entry.get()),
            Entry::Vacant(entry) => {
                let index = crate::source::output_index(self.entries.len() + 1)?;
                self.entries.push(LexicalScope {
                    parent,
                    depth,
                    binders,
                    proof: 0,
                });
                entry.insert(index);
                Ok(index)
            }
        }
    }
}

pub(in crate::names::types) struct DeferredFamily {
    pub regions: List,
    pub arguments: Vec<Argument>,
}

impl DeferredFamily {
    pub(in crate::names::types) fn resolve(
        &self,
        types: &mut Types,
        terms: &mut Terms,
    ) -> std::result::Result<Option<(List, List)>, crate::names::types::terms::Failure> {
        super::super::traits::resolve_projection_arguments(types, terms, &self.arguments)
            .map(|result| result.map(|args| (self.regions, args)))
    }
}

// Most walks only substitute a parameter and its enclosing type. Keep
// a few results inline, then move to a table once for a wider signature.
// The context distinguishes occurrences under different binders.
type SubstitutionKey = (TypeId, u32);

enum Substituted {
    Inline([Option<(SubstitutionKey, Term)>; 6]),
    Table(HashMap<SubstitutionKey, Term>),
}

impl Default for Substituted {
    fn default() -> Self {
        Self::Inline([None; 6])
    }
}

impl Substituted {
    fn get(&self, key: SubstitutionKey) -> Option<Term> {
        match self {
            Self::Inline(entries) => {
                for entry in entries {
                    let (found, value) = (*entry)?;
                    if found == key {
                        return Some(value);
                    }
                }
                None
            }
            Self::Table(table) => table.get(&key).copied(),
        }
    }

    fn insert(&mut self, key: SubstitutionKey, value: Term) {
        match self {
            Self::Inline(entries) => {
                for entry in &mut *entries {
                    if entry.is_none_or(|(found, _)| found == key) {
                        *entry = Some((key, value));
                        return;
                    }
                }
                let mut table = HashMap::default();
                table.reserve(entries.len() + 1);
                table.extend(entries.iter().flatten().copied());
                table.insert(key, value);
                *self = Self::Table(table);
            }
            Self::Table(table) => {
                table.insert(key, value);
            }
        }
    }

    fn clear(&mut self) {
        match self {
            Self::Inline(entries) => entries.fill(None),
            Self::Table(table) => table.clear(),
        }
    }
}

#[derive(Default)]
pub(in crate::names::types) struct Scratch {
    substituted: Substituted,
    pending: Vec<Work>,
    children: Vec<Term>,
    object: Option<Box<ObjectSubstitution>>,
    pub(in crate::names::types::declarations) opaque_arguments: Option<Box<OpaqueArguments>>,
}

#[derive(Default)]
struct ObjectSubstitution {
    bounds: Vec<ObjectBound<Term>>,
    arguments: Vec<Argument>,
    ends: Vec<usize>,
    canonical: Vec<ObjectBound>,
}

#[derive(Default)]
pub(in crate::names::types::declarations) struct OpaqueArguments {
    pub arguments: Vec<Argument>,
    pub regions: Vec<Region>,
}

impl Scratch {
    fn clear(&mut self) {
        // A wide signature should not set the cost of later narrow calls.
        const RETAIN: usize = 256;
        if matches!(&self.substituted, Substituted::Table(table) if table.capacity() > RETAIN)
            || self.pending.capacity() > RETAIN
            || self.children.capacity() > RETAIN
        {
            *self = Self::default();
        } else {
            self.substituted.clear();
            self.pending.clear();
            self.children.clear();
        }
    }
}

enum OpaqueResults<'a> {
    Members(&'a [(u32, Term)]),
    Applications(&'a [(TypeId, Term)]),
    Definition(&'a mut OpaqueDefinition<'a>),
    Dispatch(store::OpaqueId),
}

#[cfg(test)]
const _: () = assert!(std::mem::size_of::<OpaqueResults<'_>>() == 24);

pub(in crate::names::types) struct OpaqueDefinition<'a> {
    pub aliases: &'a [DefId],
    pub applications: &'a mut HashMap<TypeId, Term>,
    pub members: &'a [(u32, Term)],
}

impl OpaqueResults<'_> {
    fn is_empty(&self) -> bool {
        match self {
            Self::Members(results) => results.is_empty(),
            Self::Applications(results) => results.is_empty(),
            Self::Definition(_) | Self::Dispatch(_) => false,
        }
    }

    fn replacement(
        &mut self,
        application: TypeId,
        id: store::OpaqueId,
        types: &Types,
        terms: &mut Terms,
    ) -> Option<Term> {
        match self {
            Self::Dispatch(owner) if *owner == id => types.revealed(application).map(Into::into),
            Self::Dispatch(_) => None,
            Self::Definition(definition) => {
                if definition
                    .aliases
                    .binary_search_by_key(&id.owner.index(), |alias| alias.index())
                    .is_ok()
                {
                    Some(
                        *definition
                            .applications
                            .entry(application)
                            .or_insert_with(|| terms.variable(Class::Any)),
                    )
                } else {
                    Self::Members(definition.members).replacement(application, id, types, terms)
                }
            }
            Self::Members(results) => results
                .binary_search_by_key(&id.index, |&(member, _)| member)
                .ok()
                .map(|index| results[index].1),
            Self::Applications(results) => results
                .binary_search_by_key(&application.index(), |&(ty, _)| ty.index())
                .ok()
                .map(|index| results[index].1),
        }
    }
}

pub(in crate::names::types) struct Substitute<'a, A> {
    argument: A,
    walk: Walk<'a>,
}

#[derive(Default)]
struct DeferredShapes {
    nominals: bool,
    opaques: bool,
    tuples: bool,
}

enum ProjectionMode<'a> {
    Resolve,
    Collect(&'a mut Vec<DeferredProjection>),
    InherentOverlap,
}

// Preserve the caller's typed lookup without specializing the entire walk.
struct Walk<'a> {
    types: &'a mut Types,
    terms: &'a mut Terms,
    graph: &'a Graph,
    source: Site,
    region_arguments: Option<RegionArguments<'a>>,
    defer_call_references: bool,
    defer_signature: bool,
    signature_binders: u32,
    deferred: DeferredShapes,
    reverse_tuples: bool,
    projections: ProjectionMode<'a>,
    lexical_scopes: Option<&'a mut LexicalScopes>,
    callable_result: Option<Term>,
    opaque_results: OpaqueResults<'a>,
    budget: usize,
    scratch: Scratch,
    shifted: regions::substitute::Substituter,
}

impl<'a, A: Fn(DefId) -> Option<Argument>> Substitute<'a, A> {
    pub(in crate::names::types) fn new(
        types: &'a mut Types,
        terms: &'a mut Terms,
        graph: &'a Graph,
        source: Site,
        argument: A,
    ) -> Self {
        Self {
            argument,
            walk: Walk {
                types,
                terms,
                graph,
                source,
                region_arguments: None,
                defer_call_references: false,
                defer_signature: false,
                signature_binders: 0,
                deferred: DeferredShapes::default(),
                reverse_tuples: false,
                projections: ProjectionMode::Resolve,
                lexical_scopes: None,
                callable_result: None,
                opaque_results: OpaqueResults::Members(&[]),
                budget: 1_000_000,
                scratch: Scratch::default(),
                shifted: regions::substitute::Substituter::default(),
            },
        }
    }

    // An isolated parameter at depth zero needs no worklist or result map.
    // Consume the substitution so a later root cannot reuse the walk.
    pub(in crate::names::types) fn apply_once(mut self, root: TypeId) -> Result<Term> {
        if let Shape::Parameter(parameter, _) = self.walk.types.get(root) {
            return Ok(self
                .walk
                .replace_parameter(&self.argument, parameter, 0)?
                .unwrap_or(root.into()));
        }
        self.apply(root)
    }

    pub(in crate::names::types) fn apply(&mut self, root: TypeId) -> Result<Term> {
        self.apply_at_depth(root, 0)
    }

    pub(in crate::names::types) fn apply_at_depth(
        &mut self,
        root: TypeId,
        depth: u32,
    ) -> Result<Term> {
        self.walk.apply_at_depth(&self.argument, root, depth)
    }

    pub(in crate::names::types) fn finish_term(&mut self, term: Term) -> Result<TypeId> {
        self.walk.finish_term(term)
    }

    pub(in crate::names::types) fn apply_quantified_predicate(
        &mut self,
        predicate: Predicate,
    ) -> Result<Predicate> {
        Ok(match predicate {
            Predicate::Trait(mut goal) => {
                goal.subject = self.quantified_type(goal.subject)?;
                let count = self.walk.types.arguments.get(goal.arguments).len();
                if count != 0 {
                    let mut arguments = Vec::with_capacity(count);
                    for index in 0..count {
                        let argument = self.walk.types.arguments.get(goal.arguments)[index];
                        arguments.push(match argument {
                            Argument::Type(ty) => self.quantified_type(ty.resolved_type()?)?.into(),
                            Argument::Const(ConstArgument::Parameter(def)) => {
                                (self.argument)(def).unwrap_or(argument)
                            }
                            Argument::Const(_) => argument,
                        });
                    }
                    goal.arguments = self.walk.types.arguments.intern(&arguments);
                }
                Predicate::Trait(goal)
            }
            Predicate::Type(ty, region) => Predicate::Type(self.quantified_type(ty)?, region),
            Predicate::Capability(ty, cap, cause) => {
                Predicate::Capability(self.quantified_type(ty)?, cap, cause)
            }
            Predicate::ProjectionEq(left, right) => {
                Predicate::ProjectionEq(self.quantified_type(left)?, self.quantified_type(right)?)
            }
            Predicate::WellFormed(ty) => Predicate::WellFormed(self.quantified_type(ty)?),
            Predicate::Region(..) => predicate,
            Predicate::ForAll(_) => unreachable!(),
        })
    }

    fn quantified_type(&mut self, ty: TypeId) -> Result<TypeId> {
        self.apply_at_depth(ty, 1)?.concrete().ok_or_else(|| {
            self.walk
                .graph
                .type_diagnostic(self.walk.source, "unresolved quantified bound argument")
        })
    }

    pub(in crate::names::types) fn open_call(
        mut self,
        signature: TypeId,
        arguments: &'a [Region],
        (defer_references, defer_signature): (bool, bool),
        scratch: &mut Scratch,
    ) -> Result<Term> {
        self.walk.defer_call_references = defer_references;
        self.walk.defer_signature = defer_signature;
        self.reuse(scratch, |walk| {
            walk.apply_signature(signature, 0, arguments, true)
        })
    }

    pub(in crate::names::types) fn specialize_early_signature(
        mut self,
        signature: TypeId,
        arguments: &'a [Region],
        (remaining_binders, defer_signature): (u32, bool),
        scratch: &mut Scratch,
    ) -> Result<Term> {
        self.walk.defer_signature = defer_signature;
        self.reuse(scratch, |walk| {
            walk.apply_signature(signature, remaining_binders, arguments, false)
        })
    }

    pub(in crate::names::types) fn apply_signature(
        &mut self,
        signature: TypeId,
        binders: u32,
        arguments: &'a [Region],
        remove_binder: bool,
    ) -> Result<Term> {
        self.walk.region_arguments = Some(RegionArguments {
            signature_binders: Some(binders),
            erase_pending: false,
            erase_uncaptured: false,
            environment: regions::substitute::Substitution {
                arguments,
                captures: &[],
                remove_binder,
            },
        });
        self.apply(signature)
    }

    pub(in crate::names::types) fn with_region_arguments(self, arguments: &'a [Region]) -> Self {
        self.with_storage_region_arguments(arguments, false)
    }

    pub(in crate::names::types) fn with_region_captures(mut self, arguments: &'a [Region]) -> Self {
        self.walk.region_arguments = Some(RegionArguments {
            signature_binders: None,
            erase_pending: false,
            erase_uncaptured: false,
            environment: regions::substitute::Substitution {
                arguments,
                captures: &[],
                remove_binder: false,
            },
        });
        self
    }

    pub(in crate::names::types) fn with_storage_region_arguments(
        mut self,
        arguments: &'a [Region],
        erase_pending: bool,
    ) -> Self {
        self.walk.region_arguments = Some(RegionArguments {
            signature_binders: None,
            erase_pending,
            erase_uncaptured: false,
            environment: regions::substitute::Substitution {
                arguments,
                captures: &[],
                remove_binder: true,
            },
        });
        self
    }

    pub(in crate::names::types) fn with_const_body_regions(
        self,
        arguments: &'a [Region],
    ) -> FactResult<Self> {
        let mut substitute = self.with_storage_region_arguments(arguments, false);
        substitute
            .walk
            .region_arguments
            .as_mut()
            .ok_or(Missing("substitution region arguments"))?
            .erase_uncaptured = true;
        Ok(substitute)
    }

    pub(in crate::names::types) fn with_family_lifetimes(
        mut self,
        arguments: &'a [Region],
    ) -> Self {
        self.walk.region_arguments = Some(RegionArguments {
            signature_binders: None,
            erase_pending: false,
            erase_uncaptured: false,
            environment: regions::substitute::Substitution {
                arguments,
                captures: &[],
                remove_binder: false,
            },
        });
        self
    }

    pub(in crate::names::types) fn with_reversed_tuples(mut self, enabled: bool) -> Self {
        self.walk.reverse_tuples = enabled;
        self
    }

    pub(in crate::names::types) fn types(&self) -> &Types {
        self.walk.types
    }

    pub(in crate::names::types) fn collect_projections(
        mut self,
        projections: &'a mut Vec<DeferredProjection>,
    ) -> Self {
        self.walk.projections = ProjectionMode::Collect(projections);
        self
    }

    pub(in crate::names::types) fn in_callable_scopes(
        mut self,
        scopes: Option<&'a mut LexicalScopes>,
    ) -> Self {
        self.walk.lexical_scopes = scopes;
        self
    }

    /// Inherent overlap only needs to prove the headers disjoint.
    /// Give each generic projection a fresh unknown and keep repeated
    /// uses equal. If the other fields can unify, assume an overlap.
    pub(in crate::names::types::declarations) fn for_inherent_overlap(mut self) -> Self {
        self.walk.projections = ProjectionMode::InherentOverlap;
        self
    }

    pub(in crate::names::types) fn defer_nominals(mut self) -> Self {
        self.walk.deferred.nominals = true;
        self
    }

    pub(in crate::names::types) fn defer_opaques(mut self) -> Self {
        self.walk.deferred.opaques = true;
        self
    }

    pub(in crate::names::types) fn defer_tuples(mut self) -> Self {
        self.walk.deferred.tuples = true;
        self
    }

    pub(in crate::names::types) fn defer_references(mut self) -> Self {
        self.walk.defer_call_references = true;
        self
    }

    pub(in crate::names::types) fn with_callable_result(mut self, result: Option<Term>) -> Self {
        self.walk.callable_result = result;
        self
    }

    pub(in crate::names::types) fn with_opaque_results(
        mut self,
        results: &'a [(u32, Term)],
    ) -> Self {
        self.walk.opaque_results = OpaqueResults::Members(results);
        self
    }

    pub(in crate::names::types) fn with_defining_opaque_applications(
        mut self,
        results: &'a [(TypeId, Term)],
    ) -> Self {
        self.walk.opaque_results = OpaqueResults::Applications(results);
        self
    }

    pub(in crate::names::types) fn with_dispatch_receiver(
        mut self,
        receiver: store::OpaqueId,
    ) -> Self {
        self.walk.opaque_results = OpaqueResults::Dispatch(receiver);
        self
    }

    pub(in crate::names::types) fn defining_opaque_aliases(
        mut self,
        definition: &'a mut OpaqueDefinition<'a>,
    ) -> Self {
        self.walk.opaque_results = OpaqueResults::Definition(definition);
        self
    }

    pub(in crate::names::types) fn apply_callable(
        mut self,
        signature: TypeId,
        defer_signature: bool,
        scratch: &mut Scratch,
    ) -> Result<Term> {
        self.walk.defer_signature = defer_signature;
        if let Shape::Function { binders, .. } = self.walk.types.get(signature) {
            self.walk.signature_binders = binders;
        }
        self.apply_reusing(signature, scratch)
    }

    pub(in crate::names::types) fn apply_reusing(
        self,
        root: TypeId,
        scratch: &mut Scratch,
    ) -> Result<Term> {
        self.reuse(scratch, |walk| walk.apply(root))
    }

    pub(in crate::names::types) fn function_shape(
        mut self,
        signature: TypeId,
        scratch: &mut Scratch,
    ) -> Result<Shape<TypeId>> {
        self.walk.defer_signature = true;
        self.reuse(scratch, |walk| {
            let root = walk.apply(signature)?;
            if let Some(ty) = root.concrete() {
                return Ok(walk.walk.types.get(ty));
            }
            // Only the root is deferred. The last substitution built its
            // represented parameter list from canonical child types.
            let shape = walk
                .walk
                .terms
                .shape(walk.walk.types, root)
                .ok_or(Missing("substituted signature shape"))?;
            Ok(shape.try_map(Term::resolved_type, |_| {
                walk.walk
                    .terms
                    .concrete_list(walk.walk.types, &walk.walk.scratch.children)
            })?)
        })
    }

    pub(in crate::names::types) fn reuse<R>(
        mut self,
        scratch: &mut Scratch,
        apply: impl FnOnce(&mut Self) -> Result<R>,
    ) -> Result<R> {
        std::mem::swap(&mut self.walk.scratch, scratch);
        let result = apply(&mut self);
        self.walk.scratch.clear();
        *scratch = self.walk.scratch;
        result
    }
}

type Lookup<'a> = dyn Fn(DefId) -> Option<Argument> + 'a;

impl Walk<'_> {
    fn selected(&self, ty: TypeId, depth: u32) -> Term {
        self.scratch
            .substituted
            .get((ty, depth))
            .unwrap_or(ty.into())
    }

    fn budget_error(&self) -> ExpansionError {
        self.graph
            .type_diagnostic(self.source, "type substitution work budget exhausted")
    }

    fn apply_at_depth(&mut self, lookup: &Lookup<'_>, root: TypeId, depth: u32) -> Result<Term> {
        if !self.needed(root) {
            return Ok(root.into());
        }
        self.scratch.pending.push(Work::Visit(root, depth));
        while let Some(work) = self.scratch.pending.pop() {
            self.budget = self
                .budget
                .checked_sub(1)
                .ok_or_else(|| self.budget_error())?;
            match work {
                Work::Visit(ty, depth)
                    if self.needed(ty) && self.scratch.substituted.get((ty, depth)).is_none() =>
                {
                    self.schedule(lookup, ty, depth)?;
                }
                Work::Visit(..) => {}
                Work::Finish(ty, depth) => {
                    let result = self.finish(lookup, ty, depth)?;
                    self.scratch.substituted.insert((ty, depth), result);
                }
            }
        }
        Ok(self.selected(root, depth))
    }

    fn depth(&self, context: u32) -> u32 {
        self.lexical_scopes
            .as_ref()
            .map_or(context, |scopes| scopes.depth(context))
    }

    fn callable_child(&mut self, ty: TypeId, parent: u32, binders: u32) -> FactResult<u32> {
        self.lexical_scopes
            .as_mut()
            .map_or(Ok(parent + 1), |scopes| scopes.child(ty, parent, binders))
    }

    fn needed(&self, ty: TypeId) -> bool {
        self.types.has_parameters(ty)
            || self.region_arguments.is_some() && self.types.has_regions(ty)
            || !self.opaque_results.is_empty()
    }

    fn substitute_region(&self, region: Region, context: u32) -> Region {
        self.region_arguments.as_ref().map_or(region, |arguments| {
            // Erase witnesses in the producer's template before inserting
            // arguments that refer to the caller's regions.
            if arguments.erase_pending && matches!(region, Region::Pending(_)) {
                return Region::Erased;
            }
            let nesting = self.depth(context) - u32::from(arguments.signature_binders.is_some());
            // The constant frame supplies captures. Late-bound body regions
            // describe checked borrows and have no runtime representation.
            if arguments.erase_uncaptured
                && matches!(region, Region::Bound { depth, index }
                if depth == nesting && index as usize >= arguments.environment.arguments.len())
            {
                return Region::Erased;
            }
            arguments.environment.region(region, nesting)
        })
    }

    fn schedule(&mut self, lookup: &Lookup<'_>, ty: TypeId, depth: u32) -> Result<()> {
        if !self.opaque_results.is_empty()
            && let Shape::Opaque(id, ..) = self.types.get(ty)
            && let Some(result) = self
                .opaque_results
                .replacement(ty, id, self.types, self.terms)
        {
            self.scratch.substituted.insert((ty, depth), result);
            return Ok(());
        }
        let original = self.types.get(ty);
        if let Shape::Parameter(parameter, _) = original {
            let result = self
                .replace_parameter(lookup, parameter, depth)?
                .unwrap_or(ty.into());
            self.scratch.substituted.insert((ty, depth), result);
            return Ok(());
        }
        if matches!(original, Shape::Projection(..))
            && matches!(self.projections, ProjectionMode::InherentOverlap)
        {
            let result = self.terms.variable(Class::Any);
            self.scratch.substituted.insert((ty, depth), result);
            return Ok(());
        }
        self.scratch.pending.push(Work::Finish(ty, depth));
        let (list, depth) = match original {
            Shape::Array(child, _)
            | Shape::DependentArray(child, _)
            | Shape::Pattern(child, _)
            | Shape::Slice(child)
            | Shape::Pointer(_, child)
            | Shape::Reference(_, _, child) => {
                self.scratch.pending.push(Work::Visit(child, depth));
                return Ok(());
            }
            Shape::Object(_, bounds) => {
                for index in 0..self.types.object_bound_list(bounds).len() {
                    let bound = self.types.object_bound_list(bounds)[index];
                    let Some(inputs) = bound.inputs() else {
                        continue;
                    };
                    let child = if inputs.binders == 0 {
                        depth
                    } else {
                        self.callable_child(ty, depth, inputs.binders)?
                    };
                    if let Some(result) = bound.result() {
                        self.scratch.pending.push(Work::Visit(result, child));
                    }
                    for argument in self.types.arguments.resolved_types(inputs.arguments) {
                        self.scratch.pending.push(Work::Visit(argument?, child));
                    }
                }
                return Ok(());
            }
            Shape::Item(..)
            | Shape::Closure(..)
            | Shape::Aggregate(..)
            | Shape::Projection(..)
            | Shape::Future(..)
            | Shape::Coroutine(..)
            | Shape::Generator(..)
            | Shape::Opaque(..) => {
                let shape = self.types.get(ty);
                let (arguments, family_arguments) = match shape {
                    Shape::Item(_, signature, arguments, ..)
                    | Shape::Closure(_, signature, arguments, _) => {
                        if let Shape::Closure(_, _, _, env) = shape {
                            self.scratch.pending.push(Work::Visit(env, depth));
                        }
                        self.scratch.pending.push(Work::Visit(signature, depth));
                        (arguments, List::EMPTY)
                    }
                    Shape::Aggregate(_, _, _, arguments)
                    | Shape::Opaque(_, _, _, arguments)
                    | Shape::Coroutine(_, arguments)
                    | Shape::Future(_, _, arguments) => (arguments, List::EMPTY),
                    Shape::Generator(_, item, arguments) => {
                        self.scratch.pending.push(Work::Visit(item, depth));
                        (arguments, List::EMPTY)
                    }
                    Shape::Projection(member, subject, _, arguments) => {
                        if self.types.is_formal_projection_at(
                            member,
                            ty,
                            self.depth(depth)
                                - u32::from(
                                    self.region_arguments
                                        .as_ref()
                                        .is_some_and(|args| args.signature_binders.is_some()),
                                ),
                        )? && lookup(member).is_some()
                        {
                            return Ok(());
                        }
                        self.scratch.pending.push(Work::Visit(subject, depth));
                        (
                            arguments,
                            self.types.arguments.family_arguments(arguments).1,
                        )
                    }
                    _ => unreachable!(),
                };
                let args = self.types.arguments.get(arguments);
                let family_args = self.types.arguments.get(family_arguments);
                if self
                    .scratch
                    .pending
                    .len()
                    .saturating_add(args.len())
                    .saturating_add(family_args.len())
                    >= self.budget
                {
                    return Err(self.budget_error());
                }
                for &argument in args.iter().chain(family_args) {
                    if let Argument::Type(ty) = argument {
                        self.scratch
                            .pending
                            .push(Work::Visit(ty.resolved_type()?, depth));
                    }
                }
                return Ok(());
            }
            Shape::Tuple(fields) => (fields, depth),
            Shape::Function {
                binders,
                parameters,
                result,
                ..
            } => {
                let child = self.callable_child(ty, depth, binders)?;
                if depth != 0 || self.callable_result.is_none() {
                    self.scratch.pending.push(Work::Visit(result, child));
                }
                (parameters, child)
            }
            _ => return Ok(()),
        };
        let types = &self.types;
        let children = types.lists.get(list);
        if self.scratch.pending.len().saturating_add(children.len()) > self.budget {
            return Err(self.budget_error());
        }
        let reverse = self.reverse_tuples && matches!(original, Shape::Tuple(..));
        self.scratch
            .pending
            .extend((0..children.len()).map(|index| {
                let index = if reverse {
                    index
                } else {
                    children.len() - 1 - index
                };
                Work::Visit(children[index], depth)
            }));
        Ok(())
    }

    fn caller_hole(&self, formal: TypeId, actual: Term, depth: u32) -> bool {
        actual.concrete().is_none()
            && self.region_arguments.is_none()
            && self.depth(depth) == 1
            && matches!(self.types.get(formal), Shape::Parameter(..))
            && self
                .terms
                .variable_class(self.terms.find_root(actual))
                .is_some()
    }

    fn finish(&mut self, lookup: &Lookup<'_>, ty: TypeId, depth: u32) -> Result<Term> {
        self.scratch.children.clear();
        let shape = match self.types.get(ty) {
            Shape::Parameter(parameter, _) => {
                return Ok(self
                    .replace_parameter(lookup, parameter, depth)?
                    .unwrap_or(ty.into()));
            }
            Shape::Projection(member, subject, regions, inputs) => {
                let nesting = self.depth(depth);
                if self.types.is_formal_projection_at(
                    member,
                    ty,
                    nesting
                        - u32::from(
                            self.region_arguments
                                .as_ref()
                                .is_some_and(|args| args.signature_binders.is_some()),
                        ),
                )? && let Some(replacement) = self.replace_parameter(lookup, member, depth)?
                {
                    return Ok(replacement);
                }
                let selected = self.select_arguments(lookup, inputs, depth)?;
                let subject = self.selected(subject, depth);
                let regions = self.select_regions(regions, depth);
                let family = self.types.arguments.family_arguments(inputs);
                let family = if family == (List::EMPTY, List::EMPTY) {
                    None
                } else {
                    Some(DeferredFamily {
                        regions: self.select_regions(family.0, depth),
                        arguments: self.select_arguments(lookup, family.1, depth)?,
                    })
                };
                if let ProjectionMode::Collect(projections) = &mut self.projections {
                    let result = self.terms.variable(Class::Any);
                    projections.push(DeferredProjection {
                        member,
                        original: ty,
                        depth,
                        subject,
                        regions,
                        arguments: selected,
                        result,
                        family: family.map(Box::new),
                    });
                    return Ok(result);
                }
                // An earlier argument can have linked this inference slot
                // to the receiver required by a later associated bound.
                let Some(subject) = self.terms.find_root(subject).concrete() else {
                    return Err(self.graph.type_diagnostic(
                        self.source,
                        "projection inputs require completed inference",
                    ));
                };
                let mut arguments = self.intern_projection_arguments(&selected)?;
                if let Some(family) = family {
                    let family_args = self.intern_projection_arguments(&family.arguments)?;
                    arguments = self
                        .types
                        .arguments
                        .with_family(arguments, (family.regions, family_args));
                }
                return Ok(self
                    .types
                    .intern(Shape::Projection(member, subject, regions, arguments))
                    .into());
            }
            Shape::Array(element, length) => Shape::Array(self.selected(element, depth), length),
            Shape::Generator(def, item, arguments) => {
                let item = self.selected(item, depth);
                let arguments = self.select_arguments(lookup, arguments, depth)?;
                return Ok(self.terms.generator(self.types, def, item, &arguments));
            }
            Shape::DependentArray(element, parameter) => {
                substitute_length(self.selected(element, depth), parameter, lookup(parameter))?
            }
            Shape::Pattern(base, constraint) => {
                Shape::Pattern(self.selected(base, depth), constraint)
            }
            Shape::Slice(element) => Shape::Slice(self.selected(element, depth)),
            Shape::Pointer(mutable, target) => {
                Shape::Pointer(mutable, self.selected(target, depth))
            }
            Shape::Reference(mutable, lifetime, target) => {
                let selected = self.selected(target, depth);
                let reference =
                    Shape::Reference(mutable, self.substitute_region(lifetime, depth), selected);
                // A generic item used as a callback may infer T in &T only
                // after signature substitution. A still-open T couldn't be
                // shifted into the callback's frame by shift_inserted.
                if matches!(lifetime, Region::Bound { depth: 0, .. })
                    && self.caller_hole(target, selected, depth)
                {
                    let reference = self.terms.defer_structure(reference, &[]);
                    self.terms.retain_caller_child(reference);
                    return Ok(reference);
                }
                reference
            }
            Shape::Tuple(fields) => {
                self.select_children(fields, depth);
                Shape::Tuple(List::EMPTY)
            }
            Shape::Item(def, signature, arguments, lifetimes) => {
                return self.finish_item(lookup, def, signature, lifetimes, arguments, depth);
            }
            Shape::Closure(id, signature, arguments, env) => {
                let signature = self.selected(signature, depth);
                let env = self.selected(env, depth);
                let arguments = self.select_arguments(lookup, arguments, depth)?;
                if let Some(signature) = signature.concrete()
                    && let Some(env) = env.concrete()
                    && arguments.iter().all(|argument| match *argument {
                        Argument::Type(ty) => ty.concrete().is_some(),
                        Argument::Const(ConstArgument::Infer(_)) => false,
                        Argument::Const(_) => true,
                    })
                {
                    let arguments = self.types.arguments.intern(&arguments);
                    return Ok(self
                        .types
                        .intern(Shape::Closure(id, signature, arguments, env))
                        .into());
                }
                return Ok(self.terms.closure(id, signature, &arguments, env));
            }
            Shape::Opaque(owner, flags, regions, arguments) => {
                let arguments = self.select_arguments(lookup, arguments, depth)?;
                let regions = self.select_regions(regions, depth);
                if self.deferred.opaques {
                    return Ok(self.terms.defer_opaque(owner, flags, regions, &arguments));
                }
                return Ok(self
                    .terms
                    .opaque(self.types, owner, flags, regions, &arguments));
            }
            Shape::Future(owner, regions, arguments) => {
                let arguments = self.select_arguments(lookup, arguments, depth)?;
                let regions = self.select_regions(regions, depth);
                return Ok(self.terms.future(self.types, owner, regions, &arguments));
            }
            Shape::Coroutine(def, arguments) => {
                let arguments = self.select_arguments(lookup, arguments, depth)?;
                return Ok(self.terms.coroutine(self.types, def, &arguments));
            }
            Shape::Object(region, bounds) => {
                return self.finish_object(lookup, ty, region, bounds, depth);
            }
            Shape::Aggregate(def, index, regions, arguments) => {
                let mut selected = self.select_arguments(lookup, arguments, depth)?;
                // In Fn(View<&mut T, T>), the same T may be unknown under
                // both the reference and the nominal when we collect the
                // obligation. Both acquire the caller's lifetime later.
                if self.signature_binders != 0 && self.types.has_regions(ty) {
                    for (&formal, actual) in self
                        .types
                        .arguments
                        .get(arguments)
                        .iter()
                        .zip(&mut selected)
                    {
                        if let (Argument::Type(formal), Argument::Type(ty)) = (formal, actual)
                            && self.caller_hole(formal.resolved_type()?, *ty, depth)
                        {
                            *ty = self.terms.caller_argument(*ty);
                        }
                    }
                }
                let regions = self.select_regions(regions, depth);
                if self.deferred.nominals {
                    return Ok(self.terms.defer_nominal(def, index, regions, &selected));
                }
                return Ok(self
                    .terms
                    .nominal(self.types, def, index, regions, &selected));
            }
            Shape::Function {
                binders,
                parameters,
                result,
                unsafe_,
                abi,
                variadic,
            } => {
                let child = self.callable_child(ty, depth, binders)?;
                self.select_children(parameters, child);
                Shape::Function {
                    binders: if depth == 0 {
                        self.region_arguments
                            .as_ref()
                            .and_then(|arguments| arguments.signature_binders)
                            .unwrap_or(binders)
                    } else {
                        binders
                    },
                    parameters: List::EMPTY,
                    result: self
                        .callable_result
                        .filter(|_| depth == 0)
                        .unwrap_or_else(|| self.selected(result, child)),
                    unsafe_,
                    abi,
                    variadic,
                }
            }
            _ => return Ok(ty.into()),
        };
        // A bound method's checked receiver borrow is formed while the
        // opened parameter is still a term. Give the borrow its type first.
        let defer = match shape {
            Shape::Reference(..) => self.defer_call_references,
            Shape::Tuple(..) => self.deferred.tuples,
            Shape::Function { .. } => self.defer_signature && depth == 0,
            _ => false,
        };
        if defer {
            Ok(self.terms.defer_structure(shape, &self.scratch.children))
        } else {
            Ok(self
                .terms
                .structure(self.types, shape, &self.scratch.children))
        }
    }

    fn intern_projection_arguments(&mut self, arguments: &[Argument]) -> Result<List> {
        if arguments.iter().any(|argument| match *argument {
            Argument::Type(ty) => ty.concrete().is_none(),
            Argument::Const(value) => matches!(value, ConstArgument::Infer(_)),
        }) {
            return Err(self
                .graph
                .type_diagnostic(self.source, "projection inputs require completed inference"));
        }
        Ok(self.types.arguments.intern(arguments))
    }

    fn select_regions(&mut self, regions: List, depth: u32) -> List {
        if self.region_arguments.is_none() || regions == List::EMPTY {
            return regions;
        }
        let written = self.types.region_lists.get(regions);
        let selected = written
            .iter()
            .map(|&region| self.substitute_region(region, depth));
        let mut small = [Region::Erased; 4];
        let wide;
        let applied = if let Some(applied) = small.get_mut(..written.len()) {
            for (target, region) in applied.iter_mut().zip(selected) {
                *target = region;
            }
            &*applied
        } else {
            wide = selected.collect::<Vec<_>>();
            wide.as_slice()
        };
        self.types.region_lists.intern(applied)
    }

    fn replace_parameter(
        &mut self,
        lookup: &Lookup<'_>,
        parameter: DefId,
        depth: u32,
    ) -> Result<Option<Term>> {
        let Some(Argument::Type(term)) = lookup(parameter) else {
            return Ok(None);
        };
        // Only nested callables add depth when the signature is opened into
        // the caller.
        let opened = self.region_arguments.as_ref().is_some_and(|arguments| {
            arguments.signature_binders.is_some() && arguments.environment.remove_binder
        });
        self.shift_inserted(term, self.depth(depth) - u32::from(opened))
            .map(Some)
    }

    fn finish_item(
        &mut self,
        lookup: &Lookup<'_>,
        def: DefId,
        signature: TypeId,
        lifetimes: List,
        arguments: List,
        depth: u32,
    ) -> Result<Term> {
        let signature = self.selected(signature, depth);
        let selected = self.select_arguments(lookup, arguments, depth)?;
        if selected.is_empty() {
            return Ok(self.terms.structure(
                self.types,
                Shape::Item(def, signature, List::EMPTY, lifetimes),
                &[],
            ));
        }
        let item = self.terms.item(def, signature, lifetimes, &selected);
        if signature.concrete().is_some()
            && selected.iter().all(|arg| match arg {
                Argument::Type(ty) => ty.concrete().is_some(),
                Argument::Const(ConstArgument::Infer(_)) => false,
                Argument::Const(_) => true,
            })
        {
            return self.finish_term(item).map(Into::into);
        }
        Ok(item)
    }

    fn select_arguments(
        &self,
        lookup: &Lookup<'_>,
        arguments: List,
        depth: u32,
    ) -> FactResult<Vec<Argument>> {
        self.types
            .arguments
            .get(arguments)
            .iter()
            .map(|&argument| self.select_argument(lookup, argument, depth))
            .collect()
    }

    fn select_argument(
        &self,
        lookup: &Lookup<'_>,
        argument: Argument,
        depth: u32,
    ) -> FactResult<Argument> {
        Ok(match argument {
            Argument::Type(ty) => Argument::Type(self.selected(ty.resolved_type()?, depth)),
            Argument::Const(ConstArgument::Parameter(parameter)) => {
                lookup(parameter).unwrap_or(argument)
            }
            Argument::Const(_) => argument,
        })
    }

    fn finish_object(
        &mut self,
        lookup: &Lookup<'_>,
        ty: TypeId,
        region: Region,
        bounds: List,
        depth: u32,
    ) -> Result<Term> {
        let mut work = self.scratch.object.take().unwrap_or_default();
        work.bounds.clear();
        work.arguments.clear();
        work.ends.clear();
        let mut complete = true;
        for index in 0..self.types.object_bound_list(bounds).len() {
            let bound = self.types.object_bound_list(bounds)[index];
            let bound = if let ObjectBound::SelfOutlives(region) = bound {
                ObjectBound::SelfOutlives(self.substitute_region(region, depth))
            } else if let Some(inputs) = bound.inputs() {
                let child = if inputs.binders == 0 {
                    depth
                } else {
                    self.callable_child(ty, depth, inputs.binders)?
                };
                for &argument in self.types.arguments.get(inputs.arguments) {
                    let argument = self.select_argument(lookup, argument, child)?;
                    let argument = match argument {
                        Argument::Type(ty) => {
                            let ty = self.terms.root(ty);
                            complete &= ty.concrete().is_some();
                            Argument::Type(ty)
                        }
                        Argument::Const(value) => {
                            let value = self.terms.const_root(value);
                            complete &= !matches!(value, ConstArgument::Infer(_));
                            Argument::Const(value)
                        }
                    };
                    work.arguments.push(argument);
                }
                let region_inputs = self.select_regions(inputs.lifetimes, child);
                let result = bound
                    .result()
                    .map(|result| self.terms.root(self.selected(result, child)));
                complete &= result.is_none_or(|result| result.concrete().is_some());
                bound.try_map(
                    |inputs| store::ObjectInputs {
                        lifetimes: region_inputs,
                        ..inputs
                    },
                    |_| result.ok_or(crate::source::Missing("object equality result")),
                )?
            } else {
                bound.map(|inputs| inputs, |_| unreachable!())
            };
            work.bounds.push(bound);
            work.ends.push(work.arguments.len());
        }
        let region = self.substitute_region(region, depth);
        let mut start = 0;
        let result = if complete {
            work.canonical.clear();
            for (&bound, &end) in work.bounds.iter().zip(&work.ends) {
                work.canonical.push(bound.try_map(
                    |inputs| store::ObjectInputs {
                        arguments: self.types.arguments.intern(&work.arguments[start..end]),
                        ..inputs
                    },
                    Term::resolved_type,
                )?);
                start = end;
            }
            let bounds = self.types.intern_object_bounds(&work.canonical);
            self.types.intern(Shape::Object(region, bounds)).into()
        } else {
            for (bound, &end) in work.bounds.iter_mut().zip(&work.ends) {
                *bound = bound.map(
                    |inputs| store::ObjectInputs {
                        arguments: self
                            .terms
                            .defer_object_arguments(&work.arguments[start..end]),
                        ..inputs
                    },
                    |result| result,
                );
                start = end;
            }
            self.terms.defer_object(region, &work.bounds)?
        };
        if work.arguments.capacity() <= 256 && work.bounds.capacity() <= 256 {
            self.scratch.object = Some(work);
        }
        Ok(result)
    }

    fn finish_term(&mut self, term: Term) -> Result<TypeId> {
        self.terms
            .finish(self.types, term)
            .map_err(|error| self.graph.type_diagnostic(self.source, error.message()))
    }

    fn select_children(&mut self, list: List, depth: u32) {
        let types = &self.types;
        let substituted = &self.scratch.substituted;
        self.scratch.children.extend(
            types
                .lists
                .get(list)
                .iter()
                .map(|&ty| substituted.get((ty, depth)).unwrap_or(ty.into())),
        );
    }
}
