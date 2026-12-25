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

const OVERLAP_REJECT_DEPTH: u8 = 8;
const INFERENCE_REJECT_DEPTH: u8 = 4;
const OVERLAP_WORK_LIMIT: usize = 1_000_000;

enum ViewArg<N> {
    Type(N),
    Const(ConstArgument),
    Open,
}

trait TypeView {
    type Node: Copy;

    fn resolve(&mut self, node: Self::Node) -> Self::Node;
    fn canonical_id(node: Self::Node) -> Option<TypeId>;
    fn shape(&mut self, types: &Types, node: Self::Node) -> Option<Shape<Self::Node>>;
    fn list_len(&self, types: &Types, owner: Self::Node, list: List) -> usize;
    fn list_child(&self, types: &Types, owner: Self::Node, list: List, index: usize) -> Self::Node;
    fn arg_count(&self, types: &Types, owner: Self::Node, list: List) -> usize;
    fn arg(
        &mut self,
        types: &Types,
        owner: Self::Node,
        list: List,
        index: usize,
    ) -> ViewArg<Self::Node>;
}

struct CanonicalView;

impl TypeView for CanonicalView {
    type Node = TypeId;

    fn resolve(&mut self, node: TypeId) -> TypeId {
        node
    }

    fn canonical_id(node: TypeId) -> Option<TypeId> {
        Some(node)
    }

    fn shape(&mut self, types: &Types, node: TypeId) -> Option<Shape<TypeId>> {
        Some(types.get(node))
    }

    fn list_len(&self, types: &Types, _: TypeId, list: List) -> usize {
        types.lists.get(list).len()
    }

    fn list_child(&self, types: &Types, _: TypeId, list: List, index: usize) -> TypeId {
        types.lists.get(list)[index]
    }

    fn arg_count(&self, types: &Types, _: TypeId, list: List) -> usize {
        types.arguments.get(list).len()
    }

    fn arg(&mut self, types: &Types, _: TypeId, list: List, index: usize) -> ViewArg<TypeId> {
        canonical_view_arg(types.arguments.get(list)[index])
    }
}

struct TermView<'a>(&'a mut Terms);

impl TypeView for TermView<'_> {
    type Node = Term;

    fn resolve(&mut self, node: Term) -> Term {
        self.0.root(node)
    }

    fn canonical_id(node: Term) -> Option<TypeId> {
        node.concrete()
    }

    fn shape(&mut self, types: &Types, node: Term) -> Option<Shape<Term>> {
        self.0.shape(types, node)
    }

    fn list_len(&self, types: &Types, owner: Term, list: List) -> usize {
        self.0.list_len(types, owner, list)
    }

    fn list_child(&self, types: &Types, owner: Term, list: List, index: usize) -> Term {
        self.0.list_child(types, owner, list, index)
    }

    fn arg_count(&self, types: &Types, owner: Term, list: List) -> usize {
        self.0.item_arguments(types, owner, list).len()
    }

    fn arg(&mut self, types: &Types, owner: Term, list: List, index: usize) -> ViewArg<Term> {
        term_view_arg(self.0, self.0.item_arguments(types, owner, list)[index])
    }
}

fn canonical_view_arg(argument: Argument) -> ViewArg<TypeId> {
    match argument {
        Argument::Type(term) => term.concrete().map_or(ViewArg::Open, ViewArg::Type),
        Argument::Const(value) => ViewArg::Const(value),
    }
}

fn term_view_arg(terms: &mut Terms, argument: Argument) -> ViewArg<Term> {
    match argument {
        Argument::Type(term) => ViewArg::Type(term),
        Argument::Const(value) => ViewArg::Const(terms.const_root(value)),
    }
}

fn spend_compare_step(work: &mut Option<&mut usize>) -> std::result::Result<(), ()> {
    if let Some(counter) = work.as_deref_mut() {
        *counter += 1;
        if *counter > OVERLAP_WORK_LIMIT {
            return Err(());
        }
    }
    Ok(())
}

fn is_open_constructor<T>(shape: Shape<T>) -> bool {
    matches!(
        shape,
        Shape::Parameter(..) | Shape::Projection(..) | Shape::Opaque(..) | Shape::Pattern(..)
    )
}

fn argument_may_unify<L: TypeView, R: TypeView>(
    types: &Types,
    (left_view, right_view): (&mut L, &mut R),
    (left, right): (ViewArg<L::Node>, ViewArg<R::Node>),
    depth: u8,
    work: &mut Option<&mut usize>,
) -> std::result::Result<bool, ()> {
    match (left, right) {
        (ViewArg::Type(a), ViewArg::Type(b)) => {
            types_may_unify(types, (left_view, right_view), (a, b), depth, work)
        }
        (ViewArg::Const(a), ViewArg::Const(b)) => {
            spend_compare_step(work)?;
            Ok(!a.is_closed() || !b.is_closed() || a == b)
        }
        _ => {
            spend_compare_step(work)?;
            Ok(true)
        }
    }
}

fn applied_args_may_unify<L: TypeView, R: TypeView>(
    types: &Types,
    (left_view, right_view): (&mut L, &mut R),
    (left, left_args): (L::Node, List),
    (right, right_args): (R::Node, List),
    depth: u8,
    work: &mut Option<&mut usize>,
) -> std::result::Result<bool, ()> {
    if depth == 0 {
        return Ok(true);
    }
    let len = left_view.arg_count(types, left, left_args);
    if len != right_view.arg_count(types, right, right_args) {
        return Ok(false);
    }
    for index in 0..len {
        let a = left_view.arg(types, left, left_args, index);
        let b = right_view.arg(types, right, right_args, index);
        if !argument_may_unify(types, (left_view, right_view), (a, b), depth, work)? {
            return Ok(false);
        }
    }
    Ok(true)
}

fn list_may_unify<L: TypeView, R: TypeView>(
    types: &Types,
    (left_view, right_view): (&mut L, &mut R),
    (left, left_list): (L::Node, List),
    (right, right_list): (R::Node, List),
    depth: u8,
    work: &mut Option<&mut usize>,
) -> std::result::Result<bool, ()> {
    let len = left_view.list_len(types, left, left_list);
    if len != right_view.list_len(types, right, right_list) {
        return Ok(false);
    }
    if depth == 0 {
        return Ok(true);
    }
    for index in 0..len {
        let a = left_view.list_child(types, left, left_list, index);
        let b = right_view.list_child(types, right, right_list, index);
        if !types_may_unify(types, (left_view, right_view), (a, b), depth, work)? {
            return Ok(false);
        }
    }
    Ok(true)
}

fn types_may_unify<L: TypeView, R: TypeView>(
    types: &Types,
    (left_view, right_view): (&mut L, &mut R),
    (left, right): (L::Node, R::Node),
    depth: u8,
    work: &mut Option<&mut usize>,
) -> std::result::Result<bool, ()> {
    if depth == 0 {
        return Ok(true);
    }
    spend_compare_step(work)?;
    let left = left_view.resolve(left);
    let right = right_view.resolve(right);
    if let (Some(a), Some(b)) = (L::canonical_id(left), R::canonical_id(right))
        && a == b
    {
        return Ok(true);
    }
    let (Some(left_shape), Some(right_shape)) =
        (left_view.shape(types, left), right_view.shape(types, right))
    else {
        return Ok(true);
    };
    if is_open_constructor(left_shape) || is_open_constructor(right_shape) {
        return Ok(true);
    }
    let next = depth - 1;
    match (left_shape, right_shape) {
        (Shape::Never, Shape::Never) => Ok(true),
        (Shape::Primitive(a), Shape::Primitive(b)) => Ok(a == b),
        (Shape::Foreign(a), Shape::Foreign(b)) => Ok(a == b),
        (Shape::Reference(m1, _, i1), Shape::Reference(m2, _, i2))
        | (Shape::Pointer(m1, i1), Shape::Pointer(m2, i2)) => {
            Ok(m1 == m2 && types_may_unify(types, (left_view, right_view), (i1, i2), next, work)?)
        }
        (Shape::Slice(e1), Shape::Slice(e2)) => {
            types_may_unify(types, (left_view, right_view), (e1, e2), next, work)
        }
        (Shape::Array(e1, n1), Shape::Array(e2, n2)) => {
            Ok(n1 == n2 && types_may_unify(types, (left_view, right_view), (e1, e2), next, work)?)
        }
        (Shape::Array(e1, _) | Shape::DependentArray(e1, _), Shape::DependentArray(e2, _))
        | (Shape::DependentArray(e1, _), Shape::Array(e2, _)) => {
            types_may_unify(types, (left_view, right_view), (e1, e2), next, work)
        }
        (Shape::Tuple(l1), Shape::Tuple(l2)) => list_may_unify(
            types,
            (left_view, right_view),
            (left, l1),
            (right, l2),
            next,
            work,
        ),
        (Shape::Aggregate(d1, _, _, a1), Shape::Aggregate(d2, _, _, a2)) => Ok(d1 == d2
            && applied_args_may_unify(
                types,
                (left_view, right_view),
                (left, a1),
                (right, a2),
                next,
                work,
            )?),
        (
            Shape::Function {
                parameters: p1,
                result: r1,
                unsafe_: u1,
                abi: abi1,
                variadic: v1,
                ..
            },
            Shape::Function {
                parameters: p2,
                result: r2,
                unsafe_: u2,
                abi: abi2,
                variadic: v2,
                ..
            },
        ) => Ok(u1 == u2
            && abi1 == abi2
            && v1 == v2
            && list_may_unify(
                types,
                (left_view, right_view),
                (left, p1),
                (right, p2),
                next,
                work,
            )?
            && types_may_unify(types, (left_view, right_view), (r1, r2), next, work)?),
        (Shape::Object(_, b1), Shape::Object(_, b2)) => {
            Ok(types.object_principal(b1) == types.object_principal(b2))
        }
        (Shape::Future(id1, _, a1), Shape::Future(id2, _, a2)) => Ok(id1 == id2
            && applied_args_may_unify(
                types,
                (left_view, right_view),
                (left, a1),
                (right, a2),
                next,
                work,
            )?),
        (Shape::Coroutine(d1, a1), Shape::Coroutine(d2, a2)) => Ok(d1 == d2
            && applied_args_may_unify(
                types,
                (left_view, right_view),
                (left, a1),
                (right, a2),
                next,
                work,
            )?),
        (Shape::Generator(d1, i1, a1), Shape::Generator(d2, i2, a2)) => Ok(d1 == d2
            && types_may_unify(types, (left_view, right_view), (i1, i2), next, work)?
            && applied_args_may_unify(
                types,
                (left_view, right_view),
                (left, a1),
                (right, a2),
                next,
                work,
            )?),
        (Shape::Item(d1, ..), Shape::Item(d2, ..)) => Ok(d1 == d2),
        (Shape::Closure(c1, ..), Shape::Closure(c2, ..)) => Ok(c1 == c2),
        _ => Ok(false),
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
    if !compatible_arguments(types, terms, candidate.arguments, resolved, actual) {
        return false;
    }
    let mut left_view = CanonicalView;
    let mut right_view = TermView(terms);
    let mut no_budget = None;
    types_may_unify(
        types,
        (&mut left_view, &mut right_view),
        (candidate.subject, subject),
        INFERENCE_REJECT_DEPTH,
        &mut no_budget,
    )
    .unwrap_or(true)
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
    let mut left_view = CanonicalView;
    let mut right_view = TermView(terms);
    let mut no_budget = None;
    types
        .arguments
        .get(expected)
        .iter()
        .zip(actual)
        .all(|(&expected, &actual)| {
            let left = canonical_view_arg(expected);
            let right = term_view_arg(right_view.0, actual);
            argument_may_unify(
                types,
                (&mut left_view, &mut right_view),
                (left, right),
                INFERENCE_REJECT_DEPTH,
                &mut no_budget,
            )
            .unwrap_or(true)
        })
}

pub(super) fn static_headers_compatible(
    types: &Types,
    left: Application,
    right: Application,
    work: &mut usize,
) -> std::result::Result<bool, ()> {
    let mut left_view = CanonicalView;
    let mut right_view = CanonicalView;
    let mut budget = Some(work);
    if !types_may_unify(
        types,
        (&mut left_view, &mut right_view),
        (left.subject, right.subject),
        OVERLAP_REJECT_DEPTH,
        &mut budget,
    )? {
        return Ok(false);
    }
    if left.arguments == right.arguments {
        return Ok(true);
    }
    for (&a, &b) in types
        .arguments
        .get(left.arguments)
        .iter()
        .zip(types.arguments.get(right.arguments))
    {
        if !argument_may_unify(
            types,
            (&mut left_view, &mut right_view),
            (canonical_view_arg(a), canonical_view_arg(b)),
            OVERLAP_REJECT_DEPTH,
            &mut budget,
        )? {
            return Ok(false);
        }
    }
    Ok(true)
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

#[cfg(test)]
mod header_filter_tests {
    use super::*;
    use crate::names::types::store::{Abi, ObjectBound, ObjectInputs, OpaqueId, Primitive};
    use crate::numeric::IntType;

    fn app(definition: DefId, subject: TypeId, arguments: List) -> Application {
        Application {
            definition,
            subject,
            lifetimes: List::EMPTY,
            arguments,
        }
    }

    fn wrap_nominal(types: &mut Types, def: DefId, inner: TypeId, levels: usize) -> TypeId {
        let mut ty = inner;
        for _ in 0..levels {
            let args = types.arguments.intern(&[Argument::Type(ty.into())]);
            ty = types.intern(Shape::Aggregate(def, 0, List::EMPTY, args));
        }
        ty
    }

    #[test]
    fn overlap_filter_depth_boundary_and_rigid_constructors() {
        let mut types = Types::default();
        let trait_def = DefId::new(1);
        let wrap = DefId::new(2);
        let trait_a = DefId::new(3);
        let trait_b = DefId::new(4);
        let u8_ty = Primitive::Integer(IntType::U8).ty();
        let u16_ty = Primitive::Integer(IntType::U16).ty();

        // Depth 8: 7 wrappers + leaf = 8 constructor levels -> rejected early.
        let left8 = wrap_nominal(&mut types, wrap, u8_ty, 7);
        let right8 = wrap_nominal(&mut types, wrap, u16_ty, 7);
        let mut work = 0;
        assert_eq!(
            static_headers_compatible(
                &types,
                app(trait_def, left8, List::EMPTY),
                app(trait_def, right8, List::EMPTY),
                &mut work,
            ),
            Ok(false)
        );
        assert!((1..=8).contains(&work));

        // Depth 9: 8 wrappers + leaf = 9 constructor levels -> beyond depth 8, reaches full check.
        let left9 = wrap_nominal(&mut types, wrap, u8_ty, 8);
        let right9 = wrap_nominal(&mut types, wrap, u16_ty, 8);
        let mut work = 0;
        assert_eq!(
            static_headers_compatible(
                &types,
                app(trait_def, left9, List::EMPTY),
                app(trait_def, right9, List::EMPTY),
                &mut work,
            ),
            Ok(true)
        );
        assert!((1..=8).contains(&work));

        // Function safety, ABI, and arity.
        let params1 = types.lists.intern(&[u8_ty]);
        let params2 = types.lists.intern(&[u8_ty, u8_ty]);
        let safe_rust = types.intern(Shape::Function {
            binders: 0,
            parameters: params1,
            result: u8_ty,
            unsafe_: false,
            abi: Abi::Rust,
            variadic: false,
        });
        let unsafe_rust = types.intern(Shape::Function {
            binders: 0,
            parameters: params1,
            result: u8_ty,
            unsafe_: true,
            abi: Abi::Rust,
            variadic: false,
        });
        let safe_c = types.intern(Shape::Function {
            binders: 0,
            parameters: params1,
            result: u8_ty,
            unsafe_: false,
            abi: Abi::C,
            variadic: false,
        });
        let arity2 = types.intern(Shape::Function {
            binders: 0,
            parameters: params2,
            result: u8_ty,
            unsafe_: false,
            abi: Abi::Rust,
            variadic: false,
        });
        for (a, b) in [
            (safe_rust, unsafe_rust),
            (safe_rust, safe_c),
            (safe_rust, arity2),
        ] {
            let mut w = 0;
            assert_eq!(
                static_headers_compatible(
                    &types,
                    app(trait_def, a, List::EMPTY),
                    app(trait_def, b, List::EMPTY),
                    &mut w,
                ),
                Ok(false)
            );
        }

        // Object principals.
        let empty_inputs = ObjectInputs {
            binders: 0,
            lifetimes: List::EMPTY,
            arguments: List::EMPTY,
        };
        let bounds_a = types.intern_object_bounds(&[ObjectBound::Principal(trait_a, empty_inputs)]);
        let bounds_b = types.intern_object_bounds(&[ObjectBound::Principal(trait_b, empty_inputs)]);
        let obj_a = types.intern(Shape::Object(Region::Static, bounds_a));
        let obj_b = types.intern(Shape::Object(Region::Static, bounds_b));
        let mut w = 0;
        assert_eq!(
            static_headers_compatible(
                &types,
                app(trait_def, obj_a, List::EMPTY),
                app(trait_def, obj_b, List::EMPTY),
                &mut w,
            ),
            Ok(false)
        );

        // Opaque and parameter stay uncertain (may unify).
        let opaque = types.intern(Shape::Opaque(
            OpaqueId {
                owner: DefId::new(5),
                index: 0,
            },
            0,
            List::EMPTY,
            List::EMPTY,
        ));
        let param = types.parameter(DefId::new(6), true, false, false);
        for open in [opaque, param] {
            let mut w = 0;
            assert_eq!(
                static_headers_compatible(
                    &types,
                    app(trait_def, open, List::EMPTY),
                    app(trait_def, u8_ty, List::EMPTY),
                    &mut w,
                ),
                Ok(true)
            );
        }

        // Wide tuple charges per compared node pair and enforces budget.
        let left_items = vec![u8_ty; 64];
        let mut right_items = vec![u8_ty; 64];
        right_items[63] = u16_ty;
        let left_tup = types.intern(Shape::Tuple(types.lists.intern(&left_items)));
        let right_tup = types.intern(Shape::Tuple(types.lists.intern(&right_items)));
        let mut w = 0;
        assert_eq!(
            static_headers_compatible(
                &types,
                app(trait_def, left_tup, List::EMPTY),
                app(trait_def, right_tup, List::EMPTY),
                &mut w,
            ),
            Ok(false)
        );
        assert!((64..=65).contains(&w));
        let mut near_limit = OVERLAP_WORK_LIMIT - 10;
        assert_eq!(
            static_headers_compatible(
                &types,
                app(trait_def, left_tup, List::EMPTY),
                app(trait_def, right_tup, List::EMPTY),
                &mut near_limit,
            ),
            Err(())
        );
    }
}
