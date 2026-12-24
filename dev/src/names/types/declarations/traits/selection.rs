use super::{
    Application, Argument, Checker, Class, ConstArgument, DefId, HashMap, Implementation, List,
    Predicate, Region, Result, Shape, Site, Substitute, Term, Terms, TraitTable, TypeId,
    TypedCrate, Types, store,
};

type CandidateHead = (DefId, Head);
type CandidateBucket = (DefId, Option<Head>);

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct ArgumentKey {
    trait_args: List,
    nominal_args: List,
}

impl ArgumentKey {
    pub(super) const OPEN: Self = Self {
        trait_args: List::EMPTY,
        nominal_args: List::EMPTY,
    };

    pub(super) fn new(trait_args: Option<List>, nominal_args: Option<List>) -> Self {
        Self {
            trait_args: trait_args.unwrap_or(List::EMPTY),
            nominal_args: nominal_args.unwrap_or(List::EMPTY),
        }
    }

    fn source(self) -> Option<ArgumentSource> {
        match (
            self.trait_args != List::EMPTY,
            self.nominal_args != List::EMPTY,
        ) {
            (true, true) => Some(ArgumentSource::Both),
            (true, false) => Some(ArgumentSource::Trait),
            (false, true) => Some(ArgumentSource::Nominal),
            (false, false) => None,
        }
    }

    fn for_head(self, head: Option<Head>) -> Self {
        if matches!(head, Some(Head::Nominal(_))) {
            self
        } else {
            Self {
                nominal_args: List::EMPTY,
                ..self
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum ArgumentSource {
    Trait,
    Nominal,
    Both,
}

impl ArgumentSource {
    fn key(self, types: &Types, application: Application) -> ArgumentKey {
        ArgumentKey::new(
            (self != Self::Nominal && exact_arguments(types, application.arguments))
                .then_some(application.arguments),
            (self != Self::Trait)
                .then(|| nominal_arguments(types, application.subject))
                .flatten(),
        )
    }
}

pub(super) fn nominal_arguments(types: &Types, subject: TypeId) -> Option<List> {
    let Shape::Aggregate(_, _, _, arguments) = types.get(subject) else {
        return None;
    };
    // The nominal head establishes the constructor. Its lifetime slots are
    // still ordinary proof equations, including when all mixed args are rigid.
    (arguments != List::EMPTY && exact_arguments(types, arguments)).then_some(arguments)
}

pub(super) fn nominal_term_arguments(
    types: &mut Types,
    terms: &Terms,
    subject: Term,
) -> Option<List> {
    if let Some(subject) = subject.concrete() {
        return nominal_arguments(types, subject);
    }
    let Some(Shape::Aggregate(_, _, _, arguments)) = terms.shape(types, subject) else {
        return None;
    };
    let arguments = terms.deferred_arguments(arguments);
    // A deferred nominal can have fully known inputs. Index those values
    // without materializing the nominal before its projection is selected.
    (!arguments.is_empty() && arguments.iter().all(|&arg| exact_argument(types, arg)))
        .then(|| types.arguments.intern(arguments))
}

#[derive(Default)]
pub(super) struct ArgumentCandidates {
    buckets: HashMap<(CandidateBucket, bool, ArgumentSource), ByArgument>,
    referents: Option<Box<HashMap<(CandidateBucket, bool), ByReferent>>>,
}

#[derive(Default)]
struct ByArgument {
    exact: HashMap<ArgumentKey, Indices>,
    open: Vec<u32>,
}

#[derive(Default)]
struct ByReferent {
    known: HashMap<ReferentHead, Indices>,
    open: Vec<u32>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum ReferentHead {
    Nominal(DefId),
    Array,
    Slice,
}

#[derive(Clone, Copy)]
pub(super) enum CandidateFilter {
    Arguments(ArgumentKey),
    Referent(ReferentHead),
}

impl From<ArgumentKey> for CandidateFilter {
    fn from(key: ArgumentKey) -> Self {
        Self::Arguments(key)
    }
}

impl ReferentHead {
    fn of<T: Copy>(shape: Shape<T>) -> Option<Self> {
        match shape {
            Shape::Aggregate(def, ..) => Some(Self::Nominal(def)),
            Shape::Array(..) | Shape::DependentArray(..) => Some(Self::Array),
            Shape::Slice(_) => Some(Self::Slice),
            _ => None,
        }
    }

    pub(super) fn in_operand(types: &Types, terms: &Terms, root: Term) -> Option<Self> {
        let Shape::Reference(_, _, child) = terms.shape(types, root)? else {
            return None;
        };
        Self::of(terms.shape(types, terms.find_root(child))?)
    }
}

impl ByReferent {
    fn insert(&mut self, types: &Types, application: Application, index: u32) {
        let Shape::Reference(_, _, child) = types.get(application.subject) else {
            unreachable!()
        };
        if let Some(head) = ReferentHead::of(types.get(child)) {
            insert_index(&mut self.known, head, index);
        } else {
            // A parameter, projection or other unfixed referent may match
            // any head. The normal proof still considers those headers.
            self.open.push(index);
        }
    }

    fn matching(&self, head: ReferentHead) -> CandidateGroups<'_> {
        [
            self.known.get(&head).map_or(&[], Indices::as_slice),
            &self.open,
            &[],
            &[],
        ]
    }
}

#[derive(Default)]
pub(super) struct RigidArguments {
    positions: HashMap<(CandidateBucket, bool, usize), RigidPosition>,
}

#[derive(Default)]
struct RigidPosition {
    known: HashMap<RigidArgument, Indices>,
    open: Vec<u32>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum RigidArgument {
    Exact(Argument),
    Nominal(DefId),
    Tuple(usize),
}

impl RigidArgument {
    fn of(types: &Types, argument: Argument) -> Option<Self> {
        if let Some(definition) = nominal_head(types, argument) {
            return Some(Self::Nominal(definition));
        }
        if let Argument::Type(ty) = argument
            && let Some(ty) = ty.concrete()
            && let Shape::Tuple(fields) = types.get(ty)
        {
            return Some(Self::Tuple(types.lists.get(fields).len()));
        }
        exact_argument(types, argument).then_some(Self::Exact(argument))
    }
}

pub(in crate::names::types::declarations) fn compatible_header(
    types: &Types,
    terms: &mut Terms,
    candidate: Application,
    subject: Term,
    resolved: Option<List>,
    actual: &[Argument],
) -> bool {
    compatible_arguments(types, terms, candidate.arguments, resolved, actual)
        && compatible_shape(types, terms, candidate.subject, subject, 3)
}

// Known arguments can eliminate a header even while the complete goal is
// unresolved. Keep every uncertain match for full unification and proof.
pub(in crate::names::types::declarations) fn compatible_arguments(
    types: &Types,
    terms: &mut Terms,
    expected: List,
    resolved: Option<List>,
    actual: &[Argument],
) -> bool {
    if Some(expected) == resolved || actual.is_empty() {
        return true;
    }
    let actual = resolved.map_or(actual, |list| types.arguments.get(list));
    types
        .arguments
        .get(expected)
        .iter()
        .zip(actual)
        .all(|(&expected, &actual)| compatible_argument(types, terms, expected, actual, 3))
}

fn compatible_argument(
    types: &Types,
    terms: &mut Terms,
    expected: Argument,
    actual: Argument,
    depth: u8,
) -> bool {
    match (expected, actual) {
        (Argument::Type(left), Argument::Type(right)) => left
            .concrete()
            .is_none_or(|ty| compatible_shape(types, terms, ty, right, depth)),
        (Argument::Const(left), Argument::Const(right)) if left.is_closed() => {
            let right = terms.const_root(right);
            matches!(right, ConstArgument::Infer(_)) || left == right
        }
        _ => true,
    }
}

fn compatible_shape(
    types: &Types,
    terms: &mut Terms,
    left: TypeId,
    right: Term,
    depth: u8,
) -> bool {
    let head = Head::of(types, left);
    if matches!(head, Head::Parameter | Head::Projection(_)) {
        return true;
    }
    let right = terms.root(right);
    let Some(right_shape) = terms.shape(types, right) else {
        return true;
    };
    if matches!(right_shape, Shape::Projection(..)) {
        return true;
    }
    if head != Head::of_shape(types, right, right_shape) {
        return false;
    }
    if depth == 0 {
        return true;
    }
    match (types.get(left), right_shape) {
        (Shape::Tuple(left_list), Shape::Tuple(right_list)) => {
            let left_items = types.lists.get(left_list);
            if left_items.len() != terms.list_len(types, right, right_list) {
                return false;
            }
            for (index, &left_item) in left_items.iter().enumerate() {
                let right_item = terms.list_child(types, right, right_list, index);
                if !compatible_shape(types, terms, left_item, right_item, depth - 1) {
                    return false;
                }
            }
            true
        }
        (Shape::Aggregate(_, _, _, left_args), Shape::Aggregate(_, _, _, right_args)) => {
            let left_items = types.arguments.get(left_args);
            for (index, &left_arg) in left_items.iter().enumerate() {
                let right_arg = terms.item_arguments(types, right, right_args)[index];
                if !compatible_argument(types, terms, left_arg, right_arg, depth - 1) {
                    return false;
                }
            }
            true
        }
        (Shape::Reference(_, _, left_inner), Shape::Reference(_, _, right_inner))
        | (Shape::Pointer(_, left_inner), Shape::Pointer(_, right_inner))
        | (Shape::Slice(left_inner), Shape::Slice(right_inner)) => {
            compatible_shape(types, terms, left_inner, right_inner, depth - 1)
        }
        (Shape::Array(left_elem, left_len), Shape::Array(right_elem, right_len)) => {
            left_len == right_len
                && compatible_shape(types, terms, left_elem, right_elem, depth - 1)
        }
        (
            Shape::Array(left_elem, _) | Shape::DependentArray(left_elem, _),
            Shape::DependentArray(right_elem, _),
        )
        | (Shape::DependentArray(left_elem, _), Shape::Array(right_elem, _)) => {
            compatible_shape(types, terms, left_elem, right_elem, depth - 1)
        }
        _ => true,
    }
}

pub(super) fn static_headers_compatible(
    types: &Types,
    left: Application,
    right: Application,
) -> bool {
    if !static_types_compatible(types, left.subject, right.subject, 4) {
        return false;
    }
    types
        .arguments
        .get(left.arguments)
        .iter()
        .zip(types.arguments.get(right.arguments))
        .all(|(&a, &b)| static_arguments_compatible(types, a, b, 4))
}

fn static_arguments_compatible(types: &Types, left: Argument, right: Argument, depth: u8) -> bool {
    match (left, right) {
        (Argument::Type(a), Argument::Type(b)) => match (a.concrete(), b.concrete()) {
            (Some(a), Some(b)) => static_types_compatible(types, a, b, depth),
            _ => true,
        },
        (Argument::Const(a), Argument::Const(b)) if a.is_closed() && b.is_closed() => a == b,
        _ => true,
    }
}

fn static_types_compatible(types: &Types, left: TypeId, right: TypeId, depth: u8) -> bool {
    if left == right {
        return true;
    }
    let (left_shape, right_shape) = (types.get(left), types.get(right));
    if matches!(
        left_shape,
        Shape::Parameter(..)
            | Shape::Projection(..)
            | Shape::Opaque(..)
            | Shape::Future(..)
            | Shape::Object(..)
            | Shape::Function { .. }
            | Shape::Item(..)
            | Shape::Closure(..)
            | Shape::Pattern(..)
    ) || matches!(
        right_shape,
        Shape::Parameter(..)
            | Shape::Projection(..)
            | Shape::Opaque(..)
            | Shape::Future(..)
            | Shape::Object(..)
            | Shape::Function { .. }
            | Shape::Item(..)
            | Shape::Closure(..)
            | Shape::Pattern(..)
    ) {
        return true;
    }
    match (left_shape, right_shape) {
        (Shape::Aggregate(d1, _, _, a1), Shape::Aggregate(d2, _, _, a2)) => {
            d1 == d2
                && (depth == 0
                    || types
                        .arguments
                        .get(a1)
                        .iter()
                        .zip(types.arguments.get(a2))
                        .all(|(&x, &y)| static_arguments_compatible(types, x, y, depth - 1)))
        }
        (Shape::Tuple(l1), Shape::Tuple(l2)) => {
            let (s1, s2) = (types.lists.get(l1), types.lists.get(l2));
            s1.len() == s2.len()
                && (depth == 0
                    || s1
                        .iter()
                        .zip(s2)
                        .all(|(&x, &y)| static_types_compatible(types, x, y, depth - 1)))
        }
        (Shape::Reference(m1, _, i1), Shape::Reference(m2, _, i2))
        | (Shape::Pointer(m1, i1), Shape::Pointer(m2, i2)) => {
            m1 == m2 && (depth == 0 || static_types_compatible(types, i1, i2, depth - 1))
        }
        (Shape::Array(e1, n1), Shape::Array(e2, n2)) => {
            n1 == n2 && (depth == 0 || static_types_compatible(types, e1, e2, depth - 1))
        }
        (Shape::Array(e1, _) | Shape::DependentArray(e1, _), Shape::DependentArray(e2, _))
        | (Shape::DependentArray(e1, _), Shape::Array(e2, _))
        | (Shape::Slice(e1), Shape::Slice(e2)) => {
            depth == 0 || static_types_compatible(types, e1, e2, depth - 1)
        }
        (Shape::Primitive(p1), Shape::Primitive(p2)) => p1 == p2,
        (Shape::Never, Shape::Never) => true,
        _ => false,
    }
}

fn nominal_head(types: &Types, argument: Argument) -> Option<DefId> {
    if let Argument::Type(ty) = argument
        && let Shape::Aggregate(definition, ..) = types.get(ty.concrete()?)
    {
        return Some(definition);
    }
    None
}

// W<W<T>> has no exact argument key but cannot match W<P> for another
// nominal P. Keep parameters, projections and all other open inputs.
fn compatible_nominal_arguments(types: &Types, pattern: TypeId, actual: List) -> bool {
    let Shape::Aggregate(_, _, _, expected) = types.get(pattern) else {
        return true;
    };
    types
        .arguments
        .get(expected)
        .iter()
        .zip(types.arguments.get(actual))
        .all(|(&left, &right)| {
            nominal_head(types, left)
                .zip(nominal_head(types, right))
                .is_none_or(|(a, b)| a == b)
        })
}

#[derive(Default)]
pub(super) struct HeaderScan {
    pub(super) first: Option<u32>,
    pub(super) multiple: bool,
    pub(super) rejected: usize,
}

impl HeaderScan {
    /// Stop at two possible headers. Only competing candidates need the
    /// nominal preview. A lone impl still gets one committed match.
    pub(super) fn consider(
        &mut self,
        program: &TypedCrate,
        terms: &mut Terms,
        receiver: Term,
        arguments: Option<List>,
        actual: &[Argument],
        index: u32,
    ) -> bool {
        let types = &program.types;
        let headers = &program.traits.implementations;
        let candidate = headers[index as usize].application;
        if !compatible_header(types, terms, candidate, receiver, arguments, actual) {
            self.rejected += 1;
            return false;
        }
        let Some(previous) = self.first else {
            self.first = Some(index);
            return false;
        };
        if let Some(subject) = receiver.concrete()
            && let Shape::Aggregate(_, _, _, inputs) = types.get(subject)
            && inputs != List::EMPTY
        {
            if !compatible_nominal_arguments(types, candidate.subject, inputs) {
                self.rejected += 1;
                return false;
            }
            let earlier = headers[previous as usize].application;
            if !compatible_nominal_arguments(types, earlier.subject, inputs) {
                self.rejected += 1;
                self.first = Some(index);
                return false;
            }
        }
        self.multiple = true;
        true
    }
}

pub(super) type CandidateGroups<'a> = [&'a [u32]; 4];

pub(super) fn next_candidate(groups: &mut CandidateGroups<'_>) -> Option<u32> {
    let (index, _) = groups
        .iter()
        .enumerate()
        .filter_map(|(index, group)| Some((index, *group.first()?)))
        .min_by_key(|&(_, candidate)| candidate)?;
    groups[index].split_off_first().copied()
}

pub(super) enum Indices {
    One(u32),
    Many(Vec<u32>),
}

impl Indices {
    pub(super) fn push(&mut self, index: u32) {
        match self {
            Self::One(first) => *self = Self::Many(vec![*first, index]),
            Self::Many(indices) => indices.push(index),
        }
    }

    pub(super) fn as_slice(&self) -> &[u32] {
        match self {
            Self::One(index) => std::slice::from_ref(index),
            Self::Many(indices) => indices,
        }
    }
}

pub(in crate::names::types::declarations) fn closed_arguments(
    types: &Types,
    arguments: List,
) -> bool {
    types
        .arguments
        .get(arguments)
        .iter()
        .all(|argument| match *argument {
            Argument::Type(ty) => ty
                .concrete()
                .and_then(|ty| super::receivers::closed_shape(types, ty))
                .is_some(),
            Argument::Const(value) if value.is_closed() => true,
            Argument::Const(_) => false,
        })
}

pub(in crate::names::types::declarations) fn exact_arguments(
    types: &Types,
    arguments: List,
) -> bool {
    // Interned identity is sufficient only for these shapes. In particular,
    // callable equality can ignore unused lifetime binders.
    types
        .arguments
        .get(arguments)
        .iter()
        .all(|&argument| exact_argument(types, argument))
}

pub(super) fn exact_argument(types: &Types, argument: Argument) -> bool {
    match argument {
        Argument::Type(ty) => ty
            .concrete()
            .is_some_and(|ty| Head::rigid_referent(types, ty)),
        Argument::Const(value) if value.is_closed() => true,
        Argument::Const(_) => false,
    }
}

impl ArgumentCandidates {
    pub(super) fn prepare(
        &mut self,
        typed: &TypedCrate,
        bucket: CandidateBucket,
        closed: bool,
        key: ArgumentKey,
    ) {
        self.prepare_group(
            typed,
            bucket,
            closed,
            key,
            typed.traits.candidate_group(bucket, closed),
        );
    }

    pub(super) fn prepare_group(
        &mut self,
        typed: &TypedCrate,
        bucket: CandidateBucket,
        closed: bool,
        key: ArgumentKey,
        candidates: &[u32],
    ) {
        let Some(source) = key.for_head(bucket.1).source() else {
            return;
        };
        if candidates.len() > 4 {
            self.buckets
                .entry((bucket, closed, source))
                .or_insert_with(|| {
                    let mut by_argument = ByArgument::default();
                    for &index in candidates {
                        let application = typed.traits.implementations[index as usize].application;
                        by_argument.insert(source.key(&typed.types, application), index);
                    }
                    by_argument
                });
        }
    }

    pub(super) fn matching(
        &self,
        bucket: CandidateBucket,
        closed: bool,
        key: ArgumentKey,
    ) -> Option<CandidateGroups<'_>> {
        let key = key.for_head(bucket.1);
        Some(
            self.buckets
                .get(&(bucket, closed, key.source()?))?
                .matching(key),
        )
    }

    pub(super) fn insert(
        &mut self,
        types: &Types,
        (head, open): (CandidateHead, bool),
        application: Application,
        index: u32,
    ) {
        let bucket = (head.0, Some(head.1));
        if let Some(referents) = &mut self.referents {
            if let Some(group) = referents.get_mut(&(bucket, false)) {
                group.insert(types, application, index);
            }
            if open && let Some(group) = referents.get_mut(&(bucket, true)) {
                group.insert(types, application, index);
            }
        }
        for source in [
            ArgumentSource::Trait,
            ArgumentSource::Nominal,
            ArgumentSource::Both,
        ] {
            if let Some(by_argument) = self.buckets.get_mut(&(bucket, false, source)) {
                by_argument.insert(source.key(types, application), index);
            }
            if open && let Some(by_argument) = self.buckets.get_mut(&(bucket, true, source)) {
                by_argument.insert(source.key(types, application), index);
            }
        }
    }
}

impl ByArgument {
    fn matching(&self, key: ArgumentKey) -> CandidateGroups<'_> {
        let get = |key| self.exact.get(&key).map_or(&[][..], Indices::as_slice);
        let mut groups = [get(key), &self.open, &[], &[]];
        if key.source() == Some(ArgumentSource::Both) {
            // A peer can have one rigid input list and one open list.
            groups[2] = get(ArgumentKey {
                nominal_args: List::EMPTY,
                ..key
            });
            groups[3] = get(ArgumentKey {
                trait_args: List::EMPTY,
                ..key
            });
        }
        groups
    }

    fn insert(&mut self, key: ArgumentKey, index: u32) {
        if key == ArgumentKey::OPEN {
            self.open.push(index);
        } else {
            insert_index(&mut self.exact, key, index);
        }
    }
}

pub(super) fn insert_index<K: Eq + std::hash::Hash>(
    map: &mut HashMap<K, Indices>,
    key: K,
    index: u32,
) {
    use std::collections::hash_map::Entry;
    match map.entry(key) {
        Entry::Occupied(mut entry) => entry.get_mut().push(index),
        Entry::Vacant(entry) => {
            entry.insert(Indices::One(index));
        }
    }
}

impl RigidArguments {
    pub(super) fn narrow(
        &mut self,
        crate_data: &TypedCrate,
        bucket: CandidateBucket,
        closed: bool,
        trait_arguments: List,
        candidates: &[u32],
        mut best_count: usize,
    ) -> Option<CandidateGroups<'_>> {
        let types = &crate_data.types;
        let mut best = None;
        for (position, &argument) in types.arguments.get(trait_arguments).iter().enumerate() {
            let Some(argument) = RigidArgument::of(types, argument) else {
                continue;
            };
            let indexed = self
                .positions
                .entry((bucket, closed, position))
                .or_insert_with(|| {
                    let mut indexed = RigidPosition::default();
                    for &index in candidates {
                        let arguments = crate_data.traits.implementations[index as usize]
                            .application
                            .arguments;
                        let peer = types.arguments.get(arguments)[position];
                        if let Some(peer) = RigidArgument::of(types, peer) {
                            insert_index(&mut indexed.known, peer, index);
                        } else {
                            indexed.open.push(index);
                        }
                    }
                    indexed
                });
            let count = indexed
                .matches(argument)
                .iter()
                .map(|group| group.len())
                .sum();
            if count < best_count {
                best = Some((position, argument));
                best_count = count;
                if count == 0 {
                    break;
                }
            }
        }
        let (position, argument) = best?;
        Some(self.positions[&(bucket, closed, position)].matches(argument))
    }
}

impl RigidPosition {
    fn matches(&self, argument: RigidArgument) -> CandidateGroups<'_> {
        let known = self.known.get(&argument).map_or(&[][..], Indices::as_slice);
        [known, &self.open, &[], &[]]
    }
}

impl TraitTable {
    fn candidate_group(&self, bucket: CandidateBucket, closed: bool) -> &[u32] {
        if let Some(head) = bucket.1 {
            self.candidates_for((bucket.0, head), closed)
        } else {
            // The headless index is used only after coherence, when this
            // complete list can no longer gain implementations.
            let Ok(results) = self.results() else {
                unreachable!("headless candidate lookup before coherence");
            };
            results.projection_impls(bucket.0)
        }
    }

    pub(in crate::names::types) fn release_candidate_arguments(&mut self) {
        self.argument_candidates = None;
    }

    pub(super) fn proof_candidates(
        &self,
        bucket: CandidateBucket,
        closed: bool,
        filter: CandidateFilter,
    ) -> CandidateGroups<'_> {
        self.argument_candidates
            .as_ref()
            .and_then(|index| match filter {
                CandidateFilter::Arguments(arguments) => index.matching(bucket, closed, arguments),
                CandidateFilter::Referent(head) => Some(
                    index
                        .referents
                        .as_ref()?
                        .get(&(bucket, closed))?
                        .matching(head),
                ),
            })
            .unwrap_or_else(|| [self.candidate_group(bucket, closed), &[], &[], &[]])
    }

    pub(super) fn next_proof_candidate(
        &self,
        bucket: CandidateBucket,
        closed: bool,
        filter: CandidateFilter,
        counts: [usize; 4],
        positions: &mut [usize; 4],
    ) -> Option<u32> {
        let candidates = self.proof_candidates(bucket, closed, filter);
        let (index, bucket) = (0..4)
            .filter(|&bucket| positions[bucket] < counts[bucket])
            .map(|bucket| (candidates[bucket][positions[bucket]], bucket))
            .min()?;
        positions[bucket] += 1;
        Some(index)
    }
}

impl TypedCrate {
    pub(super) fn index_candidate_referents(&mut self, bucket: CandidateBucket, closed: bool) {
        if !matches!(bucket.1, Some(Head::Reference(_)))
            || self.traits.candidate_group(bucket, closed).len() <= 4
        {
            return;
        }
        let mut index = self.traits.argument_candidates.take().unwrap_or_default();
        index
            .referents
            .get_or_insert_with(Box::default)
            .entry((bucket, closed))
            .or_insert_with(|| {
                let mut by_referent = ByReferent::default();
                for &candidate in self.traits.candidate_group(bucket, closed) {
                    let application = self.traits.implementations[candidate as usize].application;
                    by_referent.insert(&self.types, application, candidate);
                }
                by_referent
            });
        self.traits.argument_candidates = Some(index);
    }

    pub(super) fn index_candidate_arguments(
        &mut self,
        bucket: CandidateBucket,
        closed: bool,
        key: ArgumentKey,
    ) {
        if key.for_head(bucket.1).source().is_none()
            || self.traits.candidate_group(bucket, closed).len() <= 4
        {
            return;
        }
        let mut index = self.traits.argument_candidates.take().unwrap_or_default();
        index.prepare(self, bucket, closed, key);
        self.traits.argument_candidates = Some(index);
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(in crate::names::types::declarations) enum Head {
    Parameter,
    Nominal(DefId),
    Projection(DefId),
    Opaque(store::OpaqueId),
    Object(Option<DefId>),
    Exact(TypeId),
    Reference(bool),
    ClosedReference(bool, TypeId),
    OpenReference(bool),
    Pointer(bool),
    Array,
    Pattern,
    Tuple,
    Slice,
    Callable,
    ClosedCallable(TypeId),
    OpenCallable,
}

impl Head {
    // A projected self type can normalize to any head after matching
    // the trait arguments. Search it with blanket implementations and
    // check the projection equation before accepting the candidate.
    pub(super) fn implementation(types: &Types, subject: TypeId) -> Self {
        match Self::of(types, subject) {
            Self::Projection(_) => Self::Parameter,
            head => head,
        }
    }

    pub(in crate::names::types::declarations) fn of(types: &Types, ty: TypeId) -> Self {
        Self::of_shape(types, ty.into(), types.get(ty).map_types())
    }

    pub(super) fn of_shape(types: &Types, ty: Term, shape: Shape<Term>) -> Self {
        match shape {
            Shape::Parameter(..) => Self::Parameter,
            Shape::Aggregate(def, ..) | Shape::Generator(def, ..) | Shape::Coroutine(def, _) => {
                Self::Nominal(def)
            }
            Shape::Projection(member, ..) => Self::Projection(member),
            Shape::Opaque(owner, ..) | Shape::Future(owner, ..) => Self::Opaque(owner),
            Shape::Object(_, bounds) => Self::Object(types.object_principal(bounds)),
            Shape::Reference(mutable, ..) => Self::Reference(mutable),
            Shape::Pointer(mutable, _) => Self::Pointer(mutable),
            Shape::Array(..) | Shape::DependentArray(..) => Self::Array,
            Shape::Pattern(..) => Self::Pattern,
            Shape::Tuple(_) => Self::Tuple,
            Shape::Slice(_) => Self::Slice,
            Shape::Function { .. } | Shape::Item(..) | Shape::Closure(..) => Self::Callable,
            _ => Self::Exact(ty.canonical_type()),
        }
    }

    // These referents have exact type identity under trait equality. Keep
    // callable and applied nominal referents in the general bucket, where
    // matching can relate their contents or instantiate parameters.
    pub(super) fn reference_header(types: &Types, mutable: bool, referent: TypeId) -> Self {
        if matches!(
            types.get(referent),
            Shape::Aggregate(_, _, List::EMPTY, List::EMPTY)
        ) || Self::rigid_referent(types, referent)
        {
            Self::ClosedReference(mutable, referent)
        } else {
            Self::OpenReference(mutable)
        }
    }

    pub(super) fn proof_heads(types: &Types, terms: &mut Terms, root: Term) -> [Option<Self>; 2] {
        if let Some(subject) = root.concrete() {
            return Self::known_heads(types, subject);
        }
        let Some(shape) = terms.shape(types, root) else {
            return [None, None];
        };
        if let Shape::Reference(mutable, _, child) = shape {
            return Self::reference_heads(types, mutable, terms.root(child).concrete());
        }
        [Some(Self::of_shape(types, root, shape)), None]
    }

    fn known_heads(types: &Types, subject: TypeId) -> [Option<Self>; 2] {
        let shape = types.get(subject);
        if let Shape::Reference(mutable, _, child) = shape {
            return Self::reference_heads(types, mutable, Some(child));
        }
        [
            Some(Self::of_shape(types, subject.into(), shape.map_types())),
            None,
        ]
    }

    fn reference_heads(types: &Types, mutable: bool, child: Option<TypeId>) -> [Option<Self>; 2] {
        if let Some(child) = child
            && let closed @ Self::ClosedReference(..) =
                Self::reference_header(types, mutable, child)
        {
            [Some(closed), Some(Self::OpenReference(mutable))]
        } else {
            [Some(Self::Reference(mutable)), None]
        }
    }

    pub(super) fn rigid_referent(types: &Types, mut child: TypeId) -> bool {
        if types.has_regions(child) || types.has_parameters(child) {
            return false;
        }
        loop {
            match types.get(child) {
                Shape::Array(element, _) | Shape::Slice(element) | Shape::Pointer(_, element) => {
                    child = element;
                }
                Shape::Primitive(_) | Shape::Never => return true,
                Shape::Tuple(list) => return list == List::EMPTY,
                _ => return false,
            }
        }
    }
}

impl TraitTable {
    pub(in crate::names::types) fn has_concrete_header(
        &self,
        types: &Types,
        definition: DefId,
        subject: TypeId,
    ) -> bool {
        Head::known_heads(types, subject)
            .into_iter()
            .flatten()
            .any(|head| self.candidates.contains_key(&(definition, head)))
    }

    pub(in crate::names::types) fn has_open_header(
        &self,
        types: &Types,
        definition: DefId,
        subject: TypeId,
    ) -> bool {
        Head::known_heads(types, subject)
            .into_iter()
            .flatten()
            .chain([Head::Parameter])
            .any(|head| self.open_candidates.contains_key(&(definition, head)))
    }
}

impl Checker<'_> {
    /// Whether an indexed impl of `definition` can have a type of `head`, or
    /// any type, as its subject.
    pub(in crate::names::types::declarations) fn indexed_candidate(
        &self,
        definition: DefId,
        head: Head,
    ) -> bool {
        [head, Head::Parameter].into_iter().any(|head| {
            !self
                .typed
                .traits
                .candidates_for((definition, head), false)
                .is_empty()
        })
    }

    /// Whether an impl of `definition` in the crate graph can have an
    /// application of the nominal `owner` as its subject.
    pub(in crate::names::types) fn has_nominal_candidate(
        &mut self,
        site: Site,
        definition: DefId,
        owner: DefId,
    ) -> Result<bool> {
        use crate::names::metadata::ImplHead;
        self.demand_imported_impls(site, definition, Some(ImplHead::Nominal(owner)))?;
        Ok(self.indexed_candidate(definition, Head::Nominal(owner)))
    }

    /// Whether an impl of `definition` in the crate graph has a bare type
    /// parameter as its subject, the only header that a rigid parameter or
    /// projection can match.
    pub(in crate::names::types) fn has_blanket_candidate(
        &mut self,
        site: Site,
        definition: DefId,
    ) -> Result<bool> {
        use crate::names::metadata::ImplHead;
        self.demand_imported_impls(site, definition, Some(ImplHead::Blanket))?;
        Ok(!self
            .typed
            .traits
            .candidates_for((definition, Head::Parameter), false)
            .is_empty())
    }

    pub(super) fn callable_heads(&mut self, root: TypeId) -> Option<[Head; 2]> {
        const LIMIT: usize = 64;

        // Only index signatures whose entire shape can be determined without
        // substitutions. Local and captured lifetimes are checked by proof.
        match self.typed.traits.callable_headers.get(&root).copied() {
            Some(found @ Head::ClosedCallable(_)) => return Some([found, Head::OpenCallable]),
            Some(Head::OpenCallable) => return None,
            _ => {}
        }
        if self.typed.types.has_parameters(root) {
            return None;
        }
        let types = &mut self.typed.types;
        let checkpoint = types.checkpoint();
        // Larger and unsupported shapes use the general callable bucket.

        let mut remaining = LIMIT;
        let erased = callable_shape(types, root, &mut remaining, &mut [TypeId::new(0); LIMIT]);
        if erased.is_none() {
            types.rewind(checkpoint);
        }
        erased.map(|ty| [Head::ClosedCallable(ty), Head::OpenCallable])
    }

    pub(super) fn refine_callable_heads(
        &mut self,
        definition: DefId,
        heads: [Option<Head>; 2],
        known: Option<TypeId>,
    ) -> [Option<Head>; 2] {
        let Some(known) = known.filter(|_| heads[0] == Some(Head::Callable)) else {
            return heads;
        };
        let traits = &self.typed.traits;
        let all = traits
            .candidates_for((definition, Head::Callable), false)
            .len();
        if all == 0
            || !self.listing.semantics
                && all
                    == traits
                        .candidates_for((definition, Head::OpenCallable), false)
                        .len()
        {
            return heads;
        }
        self.callable_heads(known)
            .map_or(heads, |refined| refined.map(Some))
    }
}

fn callable_shape(
    types: &mut Types,
    ty: TypeId,
    remaining: &mut usize,
    scratch: &mut [TypeId],
) -> Option<TypeId> {
    *remaining = remaining.checked_sub(1)?;
    let shape = match types.get(ty) {
        Shape::Never | Shape::Primitive(_) => return Some(ty),
        Shape::Tuple(list) if list == List::EMPTY => return Some(ty),
        Shape::Reference(mutable, _, child) => Shape::Reference(
            mutable,
            Region::Static,
            callable_shape(types, child, remaining, scratch)?,
        ),
        Shape::Function {
            parameters,
            result,
            unsafe_,
            abi,
            variadic,
            ..
        } => {
            let len = types.lists.get(parameters).len();
            if len >= *remaining {
                return None;
            }
            let (children, scratch) = scratch.split_at_mut_checked(len)?;
            for (index, child) in children.iter_mut().enumerate() {
                let parameter = types.lists.get(parameters)[index];
                *child = callable_shape(types, parameter, remaining, scratch)?;
            }
            let result = callable_shape(types, result, remaining, scratch)?;
            let parameters = types.lists.intern(children);
            Shape::Function {
                binders: 0,
                parameters,
                result,
                unsafe_,
                abi,
                variadic,
            }
        }
        _ => return None,
    };
    Some(types.intern(shape))
}

impl Checker<'_> {
    pub(in crate::names::types) fn select_trait_implementation(
        &mut self,
        source: Site,
        goal: Application,
    ) -> Result<Option<(Implementation, Vec<Argument>)>> {
        use crate::names::types::terms::{Failure, Relation};
        self.demand_impls_for_subject(source, goal.definition, goal.subject)?;
        if let Some(&header) = self.typed.traits.by_application.get(&goal) {
            let Some(header) = header else {
                return Ok(None);
            };
            let implementation = self.typed.traits.implementations[header.get() as usize - 1];
            if self
                .graph
                .policy_flag(implementation.owner, crate::names::api_policy::NEGATIVE)
            {
                return Ok(None);
            }
            if !self.parameterized(implementation.owner) && implementation.universals == 0 {
                return Ok(Some((implementation, Vec::new())));
            }
        }
        let heads = Head::known_heads(&self.typed.types, goal.subject);
        let [head, alternate] =
            self.refine_callable_heads(goal.definition, heads, Some(goal.subject));
        let traits = &self.typed.traits;
        let blanket = (head != Some(Head::Parameter)).then_some(Head::Parameter);
        // Use the same structural buckets as full proof before charging the
        // probes of parameterized headers.
        let buckets = [head, alternate, blanket].map(|head| {
            let key = (goal.definition, head?);
            Some((key, traits.candidates_for(key, true).len()))
        });
        let mut selected = None;
        for (key, index) in buckets
            .into_iter()
            .flatten()
            .flat_map(|(key, count)| (0..count).map(move |index| (key, index)))
        {
            self.spend_trait_work(source)?;
            let traits = &self.typed.traits;
            let implementation =
                traits.implementations[traits.candidates_for(key, true)[index] as usize];
            if implementation.universals != 0
                || implementation.application.lifetimes != goal.lifetimes
                || !self.parameterized(implementation.owner)
                || self
                    .typed
                    .associated
                    .predicates
                    .get(&implementation.owner)
                    .is_some_and(|predicates| {
                        predicates
                            .iter()
                            .any(|&(_, predicate)| !matches!(predicate, Predicate::Capability(..)))
                    })
            {
                continue;
            }
            let types = &self.typed.types;
            let target = implementation.application.subject;
            if !types.has_parameters(target) && target != goal.subject {
                continue;
            }
            let terms = self.trait_probe.get_or_insert_with(Default::default);
            terms.reset();
            let generics = &self.generics;
            let range = generics.range(implementation.owner);
            let arguments: Vec<_> = generics.parameters[range.clone()]
                .iter()
                .map(|parameter| match parameter.kind {
                    crate::syntax::items::GenericKind::Type => {
                        Argument::Type(terms.variable(Class::Any))
                    }
                    crate::syntax::items::GenericKind::Const => {
                        Argument::Const(ConstArgument::Infer(terms.const_variable()))
                    }
                    crate::syntax::items::GenericKind::Lifetime => unreachable!(),
                })
                .collect();
            let mut equations = Vec::new();
            let actuals = types.arguments.get(goal.arguments);
            let expected = types.arguments.get(implementation.application.arguments);
            let pairs: Vec<_> = expected
                .iter()
                .copied()
                .zip(actuals.iter().copied())
                .collect();
            let types = &mut self.typed.types;
            let substitute = |def| generics.argument(implementation.owner, &arguments, def);
            let mut subst = Substitute::new(types, terms, self.graph, source, substitute);
            equations.push((subst.apply(target)?, goal.subject.into()));
            let mut constants = Vec::new();
            for (left, right) in pairs {
                match (left, right) {
                    (Argument::Type(left), Argument::Type(right)) => {
                        equations.push((subst.apply(left.resolved_type()?)?, right));
                    }
                    (Argument::Const(left), Argument::Const(right)) => constants.push((
                        match left {
                            ConstArgument::Parameter(def) => match substitute(def) {
                                Some(Argument::Const(argument)) => argument,
                                _ => left,
                            },
                            _ => left,
                        },
                        right,
                    )),
                    _ => unreachable!(),
                }
            }
            if constants
                .into_iter()
                .any(|(a, b)| terms.unify_consts(a, b).is_err())
            {
                continue;
            }
            let mut compatible = true;
            for (left, right) in equations {
                match terms.relate(types, left, right, Relation::Equal, true) {
                    Ok(()) if terms.region_pairs.is_empty() && !terms.binders_changed => {}
                    Err(Failure::Budget) => {
                        return Err(self.graph.type_diagnostic(
                            source,
                            "trait implementation candidate work budget exhausted",
                        ));
                    }
                    _ => {
                        compatible = false;
                        break;
                    }
                }
            }
            if !compatible {
                continue;
            }
            let mut arguments_inferred = Vec::with_capacity(arguments.len());
            for (arg, parameter) in arguments.into_iter().zip(&generics.parameters[range]) {
                let arg = match arg {
                    Argument::Type(term) => {
                        use super::super::declarations::generics::{CLONE, COPY};

                        let Some(ty) = terms
                            .finish_known(types, term)
                            .map_err(|error| self.graph.type_diagnostic(source, error.message()))?
                        else {
                            break;
                        };

                        if (parameter.sized && !types.sized(ty))
                            || (parameter.required & COPY != 0 && !types.is_copy(ty))
                            || (parameter.required & CLONE != 0 && !types.is_clone(ty))
                        {
                            break;
                        }
                        ty.into()
                    }
                    Argument::Const(argument) => {
                        let argument = terms.const_root(argument);
                        if matches!(argument, ConstArgument::Infer(_)) {
                            break;
                        }
                        Argument::Const(argument)
                    }
                };
                arguments_inferred.push(arg);
            }
            if arguments_inferred.len() != generics.range(implementation.owner).len() {
                continue;
            }
            let requirements = self.typed.associated.predicates.get(&implementation.owner);
            if requirements.into_iter().flatten().any(|&(_, predicate)| {
                let Predicate::Capability(ty, _, _) = predicate else {
                    return true;
                };
                !matches!(types.get(ty), Shape::Parameter(..))
            }) {
                continue;
            }
            if self
                .graph
                .policy_flag(implementation.owner, crate::names::api_policy::NEGATIVE)
            {
                return Ok(None);
            }
            if selected
                .replace((implementation, arguments_inferred))
                .is_some()
            {
                return Ok(None);
            }
        }
        Ok(selected)
    }
}
