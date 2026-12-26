use crate::fasthash::HashSet;
use crate::on_demand::OnDemand;

use crate::literal::number::{FloatType, IntType};

use super::declarations::generics::{Argument, ConstArgument};
use super::store::{
    List, Lists, NEVER, OpaqueId, Primitive, Region, Shape, TypeId, Types, array_length,
};

mod transactions;
pub(super) use transactions::Checkpoint;
use transactions::Journal;
mod alpha;
mod expected;
mod objects;
use alpha::Alpha;
mod provenance;
pub(super) use provenance::ProjectionProvenance;
mod watch;
pub(super) use watch::Dependency;
mod settled;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(super) struct Term(u32);

impl From<TypeId> for Term {
    fn from(ty: TypeId) -> Self {
        assert!(
            ty.ordinal() < Self::CANONICAL,
            "canonical type arena exhausted"
        );
        Self(ty.ordinal() | Self::CANONICAL)
    }
}

impl Term {
    const CANONICAL: u32 = 1 << 31;

    pub(super) fn concrete(self) -> Option<TypeId> {
        (self.0 & Self::CANONICAL != 0).then(|| self.canonical_type())
    }

    // An interned shape contains only canonical arguments. Inference still
    // uses the same packed word, so never turn an open variable into a type
    // by masking off its tag. Callers handling open terms use concrete or
    // resolved_type instead.
    pub(super) fn canonical_type(self) -> TypeId {
        assert!(
            self.0 & Self::CANONICAL != 0,
            "unresolved type in canonical shape"
        );
        TypeId::new((self.0 & !Self::CANONICAL) as usize)
    }

    pub(super) fn resolved_type(self) -> Result<TypeId, super::Missing> {
        self.concrete()
            .ok_or(super::Missing("concrete type after inference"))
    }

    // A term that has not settled cannot establish that an application is
    // closed, or that checking projections and lifetimes can be skipped.
    pub(super) fn may_have_regions(self, types: &Types) -> bool {
        self.concrete().is_none_or(|ty| types.has_regions(ty))
    }

    pub(super) fn may_have_parameters(self, types: &Types) -> bool {
        self.concrete().is_none_or(|ty| types.has_parameters(ty))
    }

    pub(super) fn may_contain_projection(self, types: &Types) -> bool {
        self.concrete()
            .is_none_or(|ty| types.contains_projection(ty))
    }

    pub(super) fn in_local_run(self, first: Self, count: usize) -> bool {
        self.concrete().is_none() && (self.0.wrapping_sub(first.0) as usize) < count
    }
}

impl<T: Copy> Shape<T> {
    pub(super) fn map<U>(
        self,
        mut child: impl FnMut(T) -> U,
        mut list: impl FnMut(List) -> List,
    ) -> Shape<U> {
        match self.try_map(
            |value| Ok::<U, std::convert::Infallible>(child(value)),
            |values| Ok(list(values)),
        ) {
            Ok(shape) => shape,
            Err(never) => match never {},
        }
    }

    pub(super) fn try_map<U, E>(
        self,
        mut child: impl FnMut(T) -> Result<U, E>,
        mut list: impl FnMut(List) -> Result<List, E>,
    ) -> Result<Shape<U>, E> {
        Ok(match self {
            Self::Never => Shape::Never,
            Self::Foreign(def) => Shape::Foreign(def),
            Self::Primitive(kind) => Shape::Primitive(kind),
            Self::Tuple(fields) => Shape::Tuple(list(fields)?),
            Self::Array(element, length) => Shape::Array(child(element)?, length),
            Self::DependentArray(element, param) => Shape::DependentArray(child(element)?, param),
            Self::Pattern(base, domain) => Shape::Pattern(child(base)?, domain),
            Self::Parameter(def, flags) => Shape::Parameter(def, flags),
            Self::Projection(def, subject, regions, arguments) => {
                Shape::Projection(def, child(subject)?, regions, arguments)
            }
            Self::Opaque(def, flags, regions, arguments) => {
                Shape::Opaque(def, flags, regions, arguments)
            }
            Self::Future(def, regions, arguments) => Shape::Future(def, regions, arguments),
            Self::Generator(def, item, arguments) => Shape::Generator(def, child(item)?, arguments),
            Self::Coroutine(def, arguments) => Shape::Coroutine(def, arguments),
            Self::Object(region, bounds) => Shape::Object(region, bounds),
            Self::Slice(element) => Shape::Slice(child(element)?),
            Self::Pointer(mutable, pointee) => Shape::Pointer(mutable, child(pointee)?),
            Self::Reference(mutable, region, referent) => {
                Shape::Reference(mutable, region, child(referent)?)
            }
            Self::Function {
                binders,
                parameters,
                result,
                unsafe_,
                abi,
                variadic,
            } => Shape::Function {
                binders,
                parameters: list(parameters)?,
                result: child(result)?,
                unsafe_,
                abi,
                variadic,
            },
            Self::Item(def, signature, arguments, lifetimes) => {
                Shape::Item(def, child(signature)?, arguments, lifetimes)
            }
            Self::Closure(id, signature, arguments, env) => {
                Shape::Closure(id, child(signature)?, arguments, child(env)?)
            }
            Self::Aggregate(def, index, regions, arguments) => {
                Shape::Aggregate(def, index, regions, arguments)
            }
        })
    }
}

impl Shape<TypeId> {
    pub(super) fn map_types(self) -> Shape<Term> {
        self.map(Into::into, |list| list)
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum Class {
    Any,
    Integer,
    Float,
}

#[derive(Clone, Copy)]
enum Entry {
    Variable {
        class: Class,
        rank: u8,
        bottom: bool,
        generic: bool,
        pending_operand: bool,
        captured: bool,
    },
    Link(Term),
    // A deferred nominal argument points into the caller's frame.
    // Inference follows the link. Publication also lifts the argument.
    CallerArgument(Term),
    Shape(u32),
    ShapeWithCallerChild(u32),
    ShapeWithCallerInputs(u32),
    Object(u32),
}

#[cfg(test)]
const _: () = assert!(std::mem::size_of::<Entry>() == 8);

/// A shared closure hole and the caller's binding it had before a resumed
/// body saw it in its own frame.
pub(super) struct SettledHole(Term, Entry);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Failure {
    Mismatch,
    OpaqueProjection,
    Occurs,
    Unresolved,
    EscapingTraitBinder,
    FamilyLifetimeIdentity,
    CallableLifetimeIdentity,
    Budget,
}

impl Failure {
    pub(super) fn message(self) -> &'static str {
        match self {
            Self::Mismatch | Self::EscapingTraitBinder => "incompatible types",
            Self::FamilyLifetimeIdentity => "invalid lifetime constraint identity",
            Self::CallableLifetimeIdentity => super::regions::OUTLIVES,
            Self::OpaqueProjection => "associated type projection requires normalization",
            Self::Occurs => "type variable occurs in its own type",
            Self::Unresolved => "type annotations needed",
            Self::Budget => "type inference work budget exhausted",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Relation {
    Equal,
    CallPremise,
    MethodSignature,
    ProjectionResult,
    TraitEqual,
    CallableProof,
    CallableInference { inputs_only: bool },
    ClosureInference,
    TraitHeader,
    LocalTraitHeader(u32),
    Coerce,
    CoerceObjectRegions,
    ObjectInference,
    FunctionPointer,
}

fn same_applied_constructor<T>(left: Shape<T>, right: Shape<T>) -> bool {
    match (left, right) {
        (Shape::Aggregate(left, ..), Shape::Aggregate(right, ..))
        | (Shape::Coroutine(left, ..), Shape::Coroutine(right, ..)) => left == right,
        (Shape::Opaque(left, ..), Shape::Opaque(right, ..))
        | (Shape::Future(left, ..), Shape::Future(right, ..)) => left == right,
        _ => false,
    }
}

fn applied_constructor<T: Copy>(shape: Shape<T>) -> (List, List) {
    match shape {
        Shape::Aggregate(_, _, regions, arguments)
        | Shape::Opaque(_, _, regions, arguments)
        | Shape::Future(_, regions, arguments) => (regions, arguments),
        Shape::Coroutine(_, arguments) => (List::EMPTY, arguments),
        _ => unreachable!(),
    }
}

type Pair = (Term, Term, u32);
// The pair stores either an ordinary nesting depth or an alpha frame.
// Entering a projected family input starts a local invariant comparison.
const FAMILY_INPUT: u32 = 1 << 31;
const OBJECT_INPUT: u32 = 1 << 30;
const INVARIANT_INPUT: u32 = FAMILY_INPUT | OBJECT_INPUT;
#[cfg(test)]
const _: () = assert!(std::mem::size_of::<Pair>() == 12);

fn lift_caller_type(types: &mut Types, ty: TypeId) -> TypeId {
    use super::regions::substitute::{Substituter, shift};
    Substituter::default().rewrite(types, ty, 0, &|region, nesting| match region {
        Region::Bound { depth, .. } if depth >= nesting => shift(region, 1),
        _ => region,
    })
}

fn captures_inner_region(region: Region, depth: u32) -> bool {
    matches!(region, Region::Bound { depth: binder, .. } if binder < depth)
}

pub(super) struct Terms {
    entries: Vec<Entry>,
    shapes: Vec<Shape<Term>>,
    pending: Vec<(Term, bool)>,
    canonical_children: Vec<TypeId>,
    lists: Lists<Term>,
    arguments: Lists<Argument>,
    generic_children: Vec<Argument>,
    consts: Vec<ConstArgument>,
    pairs: Vec<Pair>,
    pub(super) dispatch_borrow: Option<(Term, bool, Region)>,
    pub(super) binders_changed: bool,
    pub(super) projection_mismatch: bool,
    pub(super) region_pairs: Vec<(Region, Region)>,
    walk: Vec<Term>,
    seen: Vec<u32>,
    generation: u32,
    compared: HashSet<Pair>,
    budget: usize,
    pub(super) never_fallback: TypeId,
    journal: OnDemand<Journal>,
    observers: Option<Box<watch::Observers>>,
    numeric_observers: Option<Box<watch::NumericObservers>>,
    binding_revision: u64,
    frame: settled::Frame,
    objects: OnDemand<objects::ObjectTable>,
}

impl Default for Terms {
    fn default() -> Self {
        Self {
            entries: Vec::new(),
            shapes: Vec::new(),
            pending: Vec::new(),
            canonical_children: Vec::new(),
            lists: Lists::default(),
            arguments: Lists::default(),
            generic_children: Vec::new(),
            consts: Vec::new(),
            pairs: Vec::new(),
            dispatch_borrow: None,
            binders_changed: false,
            projection_mismatch: false,
            region_pairs: Vec::new(),
            walk: Vec::new(),
            seen: Vec::new(),
            generation: 0,
            compared: HashSet::default(),
            budget: 8_000_000,
            never_fallback: NEVER,
            journal: OnDemand::default(),
            observers: None,
            numeric_observers: None,
            binding_revision: 0,
            frame: settled::Frame::default(),
            objects: OnDemand::default(),
        }
    }
}

impl Terms {
    pub(super) fn reset(&mut self) {
        self.entries.clear();
        self.shapes.clear();
        self.pending.clear();
        self.lists.clear();
        self.arguments.clear();
        if let Some(objects) = self.objects.get_mut() {
            objects.clear();
        }
        self.consts.clear();
        self.pairs.clear();
        self.walk.clear();
        self.compared.clear();
        self.budget = 8_000_000;
        self.frame = settled::Frame::default();
        self.binding_revision = 0;
        self.numeric_observers = None;
        self.stop_observing();
    }

    pub(in crate::names::types) fn binding_revision(&self) -> u64 {
        self.binding_revision
    }

    pub(super) fn const_variable(&mut self) -> u32 {
        let index = crate::arena_index::offset(self.consts.len());
        self.consts.push(ConstArgument::Infer(index));
        index
    }

    pub(super) fn const_root(&mut self, mut value: ConstArgument) -> ConstArgument {
        let start = value;
        while let ConstArgument::Infer(index) = value {
            let next = self.consts[index as usize];
            if next == value {
                break;
            }
            value = next;
        }
        if let ConstArgument::Infer(index) = start
            && self.consts[index as usize] != value
        {
            self.set_const(index, value);
        }
        value
    }

    pub(super) fn unify_consts(
        &mut self,
        left: ConstArgument,
        right: ConstArgument,
    ) -> Result<(), Failure> {
        let left = self.const_root(left);
        let right = self.const_root(right);
        if left != right {
            match (left, right) {
                (ConstArgument::Infer(left), ConstArgument::Infer(right))
                    if self.prefer_caller_root(left, right, true) == Some(true) =>
                {
                    self.set_const(right, ConstArgument::Infer(left));
                }
                (ConstArgument::Infer(index), value) | (value, ConstArgument::Infer(index)) => {
                    self.set_const(index, value);
                }
                _ => return Err(Failure::Mismatch),
            }
        }
        Ok(())
    }

    pub(super) fn item(
        &mut self,
        def: super::DefId,
        signature: Term,
        lifetimes: List,
        arguments: &[Argument],
    ) -> Term {
        let arguments = self.arguments.intern(arguments);
        self.defer_structure(Shape::Item(def, signature, arguments, lifetimes), &[])
    }

    pub(super) fn closure(
        &mut self,
        id: super::ClosureId,
        signature: Term,
        arguments: &[Argument],
        env: Term,
    ) -> Term {
        let arguments = self.arguments.intern(arguments);
        self.defer_structure(Shape::Closure(id, signature, arguments, env), &[])
    }

    pub(super) fn select_item_lifetimes(&mut self, term: Term, lifetimes: List) {
        let term = self.root(term);
        if term.concrete().is_none()
            && let Entry::Shape(index) = self.entries[term.0 as usize]
            && let Shape::Item(_, _, _, selected) = &mut self.shapes[index as usize]
            && *selected == List::EMPTY
        {
            *selected = lifetimes;
        }
    }

    pub(super) fn select_item_signature(&mut self, term: Term, signature: Term) {
        let term = self.root(term);
        if term.concrete().is_none()
            && let Entry::Shape(index) = self.entries[term.0 as usize]
            && let Shape::Item(_, selected, ..) = &mut self.shapes[index as usize]
        {
            *selected = signature;
        }
    }

    pub(super) fn nominal(
        &mut self,
        types: &mut Types,
        def: super::DefId,
        index: u32,
        regions: List,
        arguments: &[Argument],
    ) -> Term {
        if arguments.iter().all(|arg| match arg {
            Argument::Type(ty) => ty.concrete().is_some(),
            Argument::Const(value) => !matches!(value, ConstArgument::Infer(_)),
        }) {
            let arguments = types.arguments.intern(arguments);
            return types
                .intern(Shape::Aggregate(def, index, regions, arguments))
                .into();
        }
        self.defer_nominal(def, index, regions, arguments)
    }

    pub(super) fn defer_nominal(
        &mut self,
        def: super::DefId,
        index: u32,
        regions: List,
        arguments: &[Argument],
    ) -> Term {
        let arguments = self.arguments.intern(arguments);
        self.defer_structure(Shape::Aggregate(def, index, regions, arguments), &[])
    }

    pub(super) fn opaque(
        &mut self,
        types: &mut Types,
        owner: OpaqueId,
        flags: u8,
        regions: List,
        arguments: &[Argument],
    ) -> Term {
        if arguments.iter().all(|argument| match argument {
            Argument::Type(ty) => ty.concrete().is_some(),
            Argument::Const(value) => !matches!(value, ConstArgument::Infer(_)),
        }) {
            let arguments = types.arguments.intern(arguments);
            return types
                .intern(Shape::Opaque(owner, flags, regions, arguments))
                .into();
        }
        self.defer_opaque(owner, flags, regions, arguments)
    }

    pub(super) fn defer_opaque(
        &mut self,
        owner: OpaqueId,
        flags: u8,
        regions: List,
        arguments: &[Argument],
    ) -> Term {
        let arguments = self.arguments.intern(arguments);
        self.defer_structure(Shape::Opaque(owner, flags, regions, arguments), &[])
    }

    pub(super) fn future(
        &mut self,
        types: &mut Types,
        owner: OpaqueId,
        regions: List,
        arguments: &[Argument],
    ) -> Term {
        if arguments.iter().all(|argument| match argument {
            Argument::Type(ty) => ty.concrete().is_some(),
            Argument::Const(value) => !matches!(value, ConstArgument::Infer(_)),
        }) {
            let arguments = types.arguments.intern(arguments);
            types
                .intern(Shape::Future(owner, regions, arguments))
                .into()
        } else {
            let arguments = self.arguments.intern(arguments);
            self.defer_structure(Shape::Future(owner, regions, arguments), &[])
        }
    }

    pub(super) fn generator(
        &mut self,
        types: &mut Types,
        def: super::DefId,
        item: Term,
        arguments: &[Argument],
    ) -> Term {
        if let Some(item) = item.concrete()
            && arguments.iter().all(|argument| match argument {
                Argument::Type(ty) => ty.concrete().is_some(),
                Argument::Const(value) => !matches!(value, ConstArgument::Infer(_)),
            })
        {
            let arguments = types.arguments.intern(arguments);
            types.intern(Shape::Generator(def, item, arguments)).into()
        } else {
            let arguments = self.arguments.intern(arguments);
            self.defer_structure(Shape::Generator(def, item, arguments), &[])
        }
    }

    pub(super) fn coroutine(
        &mut self,
        types: &mut Types,
        def: super::DefId,
        arguments: &[Argument],
    ) -> Term {
        if arguments.iter().all(|argument| match argument {
            Argument::Type(ty) => ty.concrete().is_some(),
            Argument::Const(value) => !matches!(value, ConstArgument::Infer(_)),
        }) {
            let arguments = types.arguments.intern(arguments);
            types.intern(Shape::Coroutine(def, arguments)).into()
        } else {
            let arguments = self.arguments.intern(arguments);
            self.defer_structure(Shape::Coroutine(def, arguments), &[])
        }
    }

    pub(super) fn item_arguments<'a>(
        &'a self,
        types: &'a Types,
        term: Term,
        arguments: List,
    ) -> &'a [Argument] {
        if term.concrete().is_some() {
            types.arguments.get(arguments)
        } else {
            self.deferred_arguments(arguments)
        }
    }

    pub(super) fn deferred_arguments(&self, arguments: List) -> &[Argument] {
        self.arguments.get(arguments)
    }

    fn spend(&mut self) -> Result<(), Failure> {
        self.budget = self.budget.checked_sub(1).ok_or(Failure::Budget)?;
        Ok(())
    }

    fn push(&mut self, entry: Entry) -> Term {
        let index = crate::arena_index::offset(self.entries.len());
        assert!(
            index < Term::CANONICAL,
            "inference variable arena exhausted"
        );
        let term = Term(index);
        self.entries.push(entry);
        term
    }

    pub(super) fn variable(&mut self, class: Class) -> Term {
        self.push(Entry::Variable {
            class,
            rank: 0,
            bottom: false,
            generic: false,
            pending_operand: false,
            captured: false,
        })
    }

    pub(super) fn mark_generic_argument(&mut self, term: Term) {
        let root = self.root(term);
        if root.concrete().is_none()
            && let Entry::Variable { generic, .. } = &mut self.entries[root.0 as usize]
        {
            *generic = true;
        }
    }

    pub(super) fn is_generic_argument(&self, root: Term) -> bool {
        root.concrete().is_none()
            && matches!(
                self.entries[root.0 as usize],
                Entry::Variable { generic: true, .. }
            )
    }

    // Track an open capture through unions. A later argument can fill
    // this slot after the closure has finished checking its body.
    pub(super) fn mark_captured_input(&mut self, term: Term) {
        let root = self.root(term);
        if let Some((class, rank, bottom, generic, pending_operand, false)) = self.var(root) {
            self.set_entry(
                root,
                Entry::Variable {
                    class,
                    rank,
                    bottom,
                    generic,
                    pending_operand,
                    captured: true,
                },
            );
        }
    }

    pub(super) fn is_captured_input(&self, root: Term) -> bool {
        matches!(self.var(root), Some((.., true)))
    }

    pub(super) fn mark_open_operator_operand(&mut self, term: Term) {
        let root = self.root(term);
        if let Some((class, rank, bottom, generic, false, captured)) = self.var(root) {
            self.set_entry(
                root,
                Entry::Variable {
                    class,
                    rank,
                    bottom,
                    generic,
                    pending_operand: true,
                    captured,
                },
            );
        }
    }

    pub(super) fn is_open_operator_operand(&self, root: Term) -> bool {
        matches!(
            self.var(root),
            Some((Class::Any, _, _, true, ..) | (Class::Any, _, _, _, true, _))
        )
    }

    pub(super) fn variable_class(&self, root: Term) -> Option<Class> {
        if root.concrete().is_some() {
            return None;
        }
        match self.entries[root.0 as usize] {
            Entry::Variable { class, .. } => Some(class),
            _ => None,
        }
    }

    pub(super) fn find_root(&self, term: Term) -> Term {
        let mut root = term;
        while root.concrete().is_none() {
            match self.entries[root.0 as usize] {
                Entry::Link(next) | Entry::CallerArgument(next) => root = next,
                _ => break,
            }
        }
        root
    }

    pub(super) fn root(&mut self, term: Term) -> Term {
        let root = self.find_root(term);
        let mut current = term;
        while current != root {
            current = match self.entries[current.0 as usize] {
                Entry::CallerArgument(next) => next,
                Entry::Link(next) => {
                    if next != root {
                        self.set_entry(current, Entry::Link(root));
                    }
                    next
                }
                _ => unreachable!(),
            };
        }
        root
    }

    pub(super) fn shape(&self, types: &Types, term: Term) -> Option<Shape<Term>> {
        if let Some(ty) = term.concrete() {
            return Some(types.get(ty).map(Into::into, |list| list));
        }
        match self.entries[term.0 as usize] {
            Entry::Shape(index)
            | Entry::ShapeWithCallerInputs(index)
            | Entry::ShapeWithCallerChild(index) => Some(self.shapes[index as usize]),
            _ => None,
        }
    }

    pub(super) fn is_aggregate_reference(&self, types: &Types, root: Term) -> bool {
        matches!(self.shape(types, root), Some(Shape::Reference(_, _, referent))
            if matches!(self.shape(types, self.find_root(referent)), Some(Shape::Aggregate(..))))
    }

    pub(super) fn list_len(&self, types: &Types, owner: Term, list: List) -> usize {
        if owner.concrete().is_some() {
            types.lists.get(list).len()
        } else {
            self.lists.get(list).len()
        }
    }

    pub(super) fn list_child(&self, types: &Types, owner: Term, list: List, index: usize) -> Term {
        if owner.concrete().is_some() {
            types.lists.get(list)[index].into()
        } else {
            self.lists.get(list)[index]
        }
    }

    pub(super) fn structure(
        &mut self,
        types: &mut Types,
        shape: Shape<Term>,
        children: &[Term],
    ) -> Term {
        let inference_length = matches!(
            shape, Shape::DependentArray(_, parameter)
                if matches!(ConstArgument::from_array_parameter(parameter), ConstArgument::Infer(_))
        );
        // Keep the list local until the result can be interned with it.
        if !inference_length
            && !matches!(shape, Shape::Function { result, .. } if result.concrete().is_none())
            && let Ok(concrete) =
                shape.try_map(Term::resolved_type, |_| self.concrete_list(types, children))
        {
            return types.intern(concrete).into();
        }
        self.defer_structure(shape, children)
    }

    pub(super) fn concrete_list(
        &mut self,
        types: &mut Types,
        children: &[Term],
    ) -> Result<List, super::Missing> {
        if children.is_empty() {
            return Ok(List::EMPTY);
        }
        self.canonical_children.clear();
        for child in children {
            self.canonical_children.push(child.resolved_type()?);
        }
        Ok(types.lists.intern(&self.canonical_children))
    }

    pub(super) fn defer_structure(&mut self, shape: Shape<Term>, children: &[Term]) -> Term {
        let list = self.lists.intern(children);
        let index = crate::arena_index::offset(self.shapes.len());
        self.shapes.push(shape.map(|child| child, |_| list));
        self.push(Entry::Shape(index))
    }

    pub(super) fn safe_feature_signature(&mut self, types: &mut Types, signature: Term) -> Term {
        let signature = self.root(signature);
        let Some(Shape::Function {
            binders,
            parameters,
            result,
            abi,
            variadic,
            ..
        }) = self.shape(types, signature)
        else {
            unreachable!("feature-bearing function item has a signature");
        };
        let shape = Shape::Function {
            binders,
            parameters,
            result,
            abi,
            variadic,
            unsafe_: false,
        };
        if signature.concrete().is_some()
            && let Ok(concrete) = shape.try_map(Term::resolved_type, Ok)
        {
            return types.intern(concrete).into();
        }
        let index = crate::arena_index::offset(self.shapes.len());
        self.shapes.push(shape);
        self.push(Entry::Shape(index))
    }

    pub(super) fn retain_caller_inputs(&mut self, term: Term) {
        if term.concrete().is_none()
            && let Entry::Shape(index) = self.entries[term.0 as usize]
        {
            self.set_entry(term, Entry::ShapeWithCallerInputs(index));
        }
    }

    pub(super) fn has_caller_component(&self, signature: Term) -> bool {
        signature.concrete().is_none()
            && matches!(
                self.entries[signature.0 as usize],
                Entry::ShapeWithCallerChild(_) | Entry::ShapeWithCallerInputs(_)
            )
    }

    pub(super) fn has_caller_child(&self, signature: Term) -> bool {
        signature.concrete().is_none()
            && matches!(
                self.entries[signature.0 as usize],
                Entry::ShapeWithCallerChild(_)
            )
    }

    pub(super) fn caller_argument(&mut self, term: Term) -> Term {
        self.push(Entry::CallerArgument(term))
    }

    pub(super) fn retain_caller_child(&mut self, term: Term) {
        let Entry::Shape(index) = self.entries[term.0 as usize] else {
            unreachable!();
        };
        self.set_entry(term, Entry::ShapeWithCallerChild(index));
    }

    /// Show a resumed closure body the shared hole its caller settled, in
    /// the body's own frame. The caller's binding returns with
    /// `restore_hole` once the body is finished.
    pub(super) fn translate_hole(&mut self, hole: Term, translated: TypeId) -> Option<SettledHole> {
        if hole.concrete().is_some() {
            return None;
        }
        let previous = self.entries[hole.0 as usize];
        if matches!(previous, Entry::Variable { .. }) {
            return None;
        }
        self.set_entry(hole, Entry::Link(translated.into()));
        Some(SettledHole(hole, previous))
    }

    pub(super) fn restore_hole(&mut self, SettledHole(hole, previous): SettledHole) {
        self.set_entry(hole, previous);
    }

    /// The inference terms reachable from `term` that are not yet
    /// canonical types: open holes and the structures that hold them.
    pub(super) fn open_terms(&mut self, types: &Types, term: Term) -> Vec<Term> {
        let mut holes = Vec::new();
        self.walk.clear();
        if self.seen.len() < self.entries.len() {
            self.seen.resize(self.entries.len(), 0);
        }
        self.generation = self.generation.wrapping_add(1);
        if self.generation == 0 {
            self.seen.fill(0);
            self.generation = 1;
        }
        self.walk.push(term);
        while let Some(term) = self.walk.pop() {
            let term = self.root(term);
            if term.concrete().is_some() {
                continue;
            }
            let stamp = &mut self.seen[term.0 as usize];
            if *stamp == self.generation {
                continue;
            }
            *stamp = self.generation;
            if let Some(shape) = self.shape(types, term) {
                holes.push(term);
                self.push_children(types, term, shape);
            } else if self.variable_class(term) == Some(Class::Any) {
                holes.push(term);
            }
        }
        holes
    }

    fn push_children(&mut self, types: &Types, term: Term, shape: Shape<Term>) {
        match shape {
            Shape::Tuple(list)
            | Shape::Function {
                parameters: list, ..
            } => {
                for index in (0..self.list_len(types, term, list)).rev() {
                    self.walk.push(self.list_child(types, term, list, index));
                }
                if let Shape::Function { result, .. } = shape {
                    self.walk.push(result);
                }
            }
            Shape::Item(_, signature, arguments, ..)
            | Shape::Closure(_, signature, arguments, _)
            | Shape::Generator(_, signature, arguments) => {
                self.walk.push(signature);
                if let Shape::Closure(_, _, _, env) = shape {
                    self.walk.push(env);
                }
                self.walk
                    .extend(
                        self.arguments
                            .get(arguments)
                            .iter()
                            .filter_map(|arg| match arg {
                                Argument::Type(ty) => Some(*ty),
                                Argument::Const(_) => None,
                            }),
                    );
            }
            Shape::Aggregate(_, _, _, arguments)
            | Shape::Opaque(_, _, _, arguments)
            | Shape::Coroutine(_, arguments)
            | Shape::Future(_, _, arguments) => {
                let inputs = self
                    .arguments
                    .get(arguments)
                    .iter()
                    .filter_map(|arg| match *arg {
                        Argument::Type(ty) => Some(ty),
                        Argument::Const(_) => None,
                    });
                if matches!(shape, Shape::Opaque(..)) {
                    self.walk.extend(inputs.rev());
                } else {
                    self.walk.extend(inputs);
                }
            }
            Shape::Array(child, _)
            | Shape::DependentArray(child, _)
            | Shape::Pattern(child, _)
            | Shape::Slice(child)
            | Shape::Pointer(_, child)
            | Shape::Reference(_, _, child) => self.walk.push(child),
            _ => {}
        }
    }

    fn occurs(&mut self, types: &Types, needle: Term, value: Term) -> Result<(), Failure> {
        self.walk.clear();
        if self.seen.len() < self.entries.len() {
            self.seen.resize(self.entries.len(), 0);
        }
        self.generation = self.generation.wrapping_add(1);
        if self.generation == 0 {
            self.seen.fill(0);
            self.generation = 1;
        }
        self.walk.push(value);
        while let Some(term) = self.walk.pop() {
            let term = self.root(term);
            if term == needle {
                return Err(Failure::Occurs);
            }
            if term.concrete().is_some() {
                continue;
            }
            let stamp = &mut self.seen[term.0 as usize];
            if *stamp == self.generation {
                continue;
            }
            *stamp = self.generation;
            self.spend()?;
            if let Some(shape) = self.shape(types, term) {
                self.push_children(types, term, shape);
            } else if let Entry::Object(index) = self.entries[term.0 as usize] {
                self.push_object_children(index);
            }
        }
        Ok(())
    }

    fn accepts(class: Class, shape: Option<Shape<Term>>) -> bool {
        match class {
            Class::Any => true,
            Class::Integer => matches!(shape, Some(Shape::Primitive(Primitive::Integer(_)))),
            Class::Float => matches!(shape, Some(Shape::Primitive(Primitive::Float(_)))),
        }
    }

    fn var(&self, term: Term) -> Option<(Class, u8, bool, bool, bool, bool)> {
        term.concrete()
            .is_none()
            .then(|| match self.entries[term.0 as usize] {
                Entry::Variable {
                    class,
                    rank,
                    bottom,
                    generic,
                    pending_operand,
                    captured,
                } => Some((class, rank, bottom, generic, pending_operand, captured)),
                _ => None,
            })
            .flatten()
    }

    pub(super) fn bottom(&mut self, term: Term) {
        let term = self.root(term);
        if let Some((Class::Any, rank, _, generic, pending_operand, captured)) = self.var(term) {
            self.entries[term.0 as usize] = Entry::Variable {
                class: Class::Any,
                rank,
                bottom: true,
                generic,
                pending_operand,
                captured,
            };
        }
    }

    fn start_relation(&mut self) {
        self.region_pairs.clear();
        self.clear_object_equalities();
        self.binders_changed = false;
        self.projection_mismatch = false;
        self.pairs.clear();
        if self.compared.capacity() > 1024 {
            self.compared = HashSet::default();
        } else {
            self.compared.clear();
        }
    }

    pub(super) fn relate(
        &mut self,
        types: &Types,
        left: Term,
        right: Term,
        relation: Relation,
        contracts: bool,
    ) -> Result<(), Failure> {
        self.relate_in_scope(types, left, right, relation, contracts, &mut None)
    }

    fn relate_in_scope(
        &mut self,
        types: &Types,
        left: Term,
        right: Term,
        relation: Relation,
        contracts: bool,
        alpha: &mut Option<Alpha>,
    ) -> Result<(), Failure> {
        self.start_relation();
        let allow_safe = relation == Relation::FunctionPointer;
        let trait_equal = matches!(
            relation,
            Relation::TraitEqual
                | Relation::CallableProof
                | Relation::CallableInference { .. }
                | Relation::ClosureInference
                | Relation::TraitHeader
                | Relation::LocalTraitHeader(_)
        );
        if trait_equal && alpha.is_none() {
            *alpha = Some(Alpha::new(relation == Relation::CallableProof));
        }
        let track_regions = relation == Relation::TraitHeader;
        let header_binders = match relation {
            Relation::TraitHeader => 1,
            Relation::LocalTraitHeader(nesting) => nesting,
            _ => 0,
        };
        let mut escapes_binder = false;
        self.pairs.push((left, right, 0));
        let original = (self.root(left), self.root(right));
        while let Some((left, right, scope)) = self.pairs.pop() {
            self.spend()?;
            let left = self.root(left);
            let right = self.root(right);
            let invariant = scope & INVARIANT_INPUT != 0;
            let rigid = trait_equal || invariant;
            let depth = scope & !INVARIANT_INPUT;
            if left == right
                && (!rigid
                    || depth == 0 && !track_regions
                    || left.concrete().is_some_and(|ty| !types.has_regions(ty))
                    || self.var(left).is_some())
            {
                continue;
            }
            if self.relate_variables(
                types,
                (left, right),
                (rigid, scope, alpha.as_mut(), header_binders),
                &mut escapes_binder,
            )? {
                continue;
            }

            if !self.compared.insert((left, right, scope)) {
                continue;
            }
            let (Some(left_shape), Some(right_shape)) =
                (self.shape(types, left), self.shape(types, right))
            else {
                self.relate_open_objects(
                    types,
                    left,
                    right,
                    (scope, rigid, contracts, relation),
                    alpha,
                )?;
                continue;
            };
            let region_start = self.region_pairs.len();
            let lists = match (left_shape, right_shape) {
                (Shape::Tuple(a), Shape::Tuple(b)) => Some((a, b, scope)),
                (Shape::Object(a, ab), Shape::Object(b, bb)) if ab == bb => {
                    if rigid {
                        if let Some(pair) = alpha
                            .get_or_insert_with(Alpha::default)
                            .align(depth, a, b, invariant)?
                            && (track_regions || pair.0 != pair.1)
                        {
                            self.region_pairs.push(pair);
                        }
                    } else if a != b {
                        if !contracts
                            && (captures_inner_region(a, depth) || captures_inner_region(b, depth))
                        {
                            return Err(Failure::Mismatch);
                        }
                        self.region_pairs.push((a, b));
                    }
                    None
                }
                (Shape::Object(..), Shape::Object(..)) if contracts => {
                    self.relate_open_objects(
                        types,
                        left,
                        right,
                        (scope, rigid, contracts, relation),
                        alpha,
                    )?;
                    None
                }
                (
                    Shape::Function {
                        binders: a,
                        parameters: aps,
                        result: ar,
                        unsafe_: au,
                        abi: ac,
                        variadic: av,
                    },
                    Shape::Function {
                        binders: b,
                        parameters: bps,
                        result: br,
                        unsafe_: bu,
                        abi: bc,
                        variadic: bv,
                    },
                ) if ac == bc
                    && av == bv
                    && (a == b || contracts && !invariant)
                    && (au == bu
                        || (allow_safe
                            && !au
                            && bu
                            && !invariant
                            && original == (left, right)
                            && depth == 0)) =>
                {
                    let child_scope = if rigid {
                        let alpha = alpha.get_or_insert_with(Alpha::default);
                        if matches!(
                            relation,
                            Relation::CallableProof | Relation::CallableInference { .. }
                        ) && original == (left, right)
                            && b == 0
                        {
                            alpha.unquantified_requirement = true;
                        }
                        if matches!(
                            relation,
                            Relation::CallableInference { .. } | Relation::CallableProof
                        ) && original == (left, right)
                            && a > b
                        {
                            // The caller can fix some lifetimes of a more
                            // general callable and quantify the others.
                            alpha.allow_outer_opening();
                        }
                        if relation == Relation::ClosureInference
                            && original == (left, right)
                            && a > b
                        {
                            // Open the actual closure's extra slots in the
                            // contextual signature for type inference.
                            alpha.instantiate_outer_inputs();
                        }
                        alpha.enter(depth) | (scope & INVARIANT_INPUT)
                    } else {
                        self.binders_changed |= a != b;
                        depth + 1
                    };
                    if original != (left, right)
                        || !matches!(relation, Relation::CallableInference { inputs_only: true })
                    {
                        self.pairs.push((ar, br, child_scope));
                    }
                    Some((aps, bps, child_scope))
                }
                (
                    Shape::Aggregate(..)
                    | Shape::Opaque(..)
                    | Shape::Future(..)
                    | Shape::Coroutine(..),
                    Shape::Aggregate(..)
                    | Shape::Opaque(..)
                    | Shape::Future(..)
                    | Shape::Coroutine(..),
                ) if same_applied_constructor(left_shape, right_shape) => {
                    self.relate_applied_arguments(
                        types,
                        [(left, left_shape), (right, right_shape)],
                        (
                            scope,
                            depth,
                            contracts,
                            invariant && relation == Relation::MethodSignature,
                        ),
                        track_regions,
                        rigid.then(|| alpha.get_or_insert_with(Alpha::default)),
                    )?;
                    None
                }
                (Shape::Item(ldef, l, la, ..), Shape::Item(rdef, r, ra, ..)) if ldef == rdef => {
                    self.relate_item_arguments(types, (left, la), (right, ra), scope)?;
                    self.pairs.push((l, r, scope));
                    None
                }
                (Shape::Closure(lid, l, la, le), Shape::Closure(rid, r, ra, re)) if lid == rid => {
                    self.pairs.push((le, re, scope));
                    self.relate_item_arguments(types, (left, la), (right, ra), scope)?;
                    self.pairs.push((l, r, scope));
                    None
                }
                (
                    Shape::Projection(lmember, ls, lr, la),
                    Shape::Projection(rmember, rs, rr, ra),
                ) if lmember == rmember => {
                    // These are canonical, rigid inputs. Matching them can
                    // demand region equations but cannot infer a Self type,
                    // a type argument or a const argument from the result.
                    let left_regions = types.region_lists.get(lr);
                    let right_regions = types.region_lists.get(rr);
                    let (lf_regions, lf_args) = types.arguments.family_arguments(la);
                    let (rf_regions, rf_args) = types.arguments.family_arguments(ra);
                    let left_family = types.region_lists.get(lf_regions);
                    let right_family = types.region_lists.get(rf_regions);
                    if left_regions.len() != right_regions.len()
                        || left_family.len() != right_family.len()
                    {
                        return Err(Failure::Mismatch);
                    }
                    for (&left, &right) in left_regions
                        .iter()
                        .zip(right_regions)
                        .chain(left_family.iter().zip(right_family))
                    {
                        if rigid {
                            let alpha = alpha.get_or_insert_with(Alpha::default);
                            if let Some(pair) = alpha.align(
                                depth,
                                left,
                                right,
                                invariant && relation == Relation::MethodSignature,
                            )? && (track_regions || pair.0 != pair.1)
                            {
                                self.region_pairs.push(pair);
                            }
                        } else if left != right {
                            if !contracts
                                && (captures_inner_region(left, depth)
                                    || captures_inner_region(right, depth))
                            {
                                return Err(Failure::Mismatch);
                            }
                            self.region_pairs.push((left, right));
                        }
                    }
                    let inputs = if !rigid && (lf_regions != List::EMPTY || lf_args != List::EMPTY)
                    {
                        alpha.get_or_insert_with(Alpha::default);
                        FAMILY_INPUT
                    } else {
                        scope
                    };
                    self.relate_item_arguments(types, (left, la), (right, ra), inputs)?;
                    if lf_args != List::EMPTY || rf_args != List::EMPTY {
                        self.relate_item_arguments(
                            types,
                            (left, lf_args),
                            (right, rf_args),
                            inputs,
                        )?;
                    }
                    self.pairs.push((ls, rs, inputs));
                    None
                }
                (Shape::Generator(def_a, a, args_a), Shape::Generator(def_b, b, args_b))
                    if def_a == def_b =>
                {
                    self.pairs.push((a, b, scope));
                    self.relate_item_arguments(types, (left, args_a), (right, args_b), scope)?;
                    None
                }
                (Shape::Array(a, al), Shape::Array(b, bl)) if al == bl => {
                    self.pairs.push((a, b, scope));
                    None
                }
                (Shape::Pattern(a, left), Shape::Pattern(b, right)) if left == right => {
                    self.pairs.push((a, b, scope));
                    None
                }
                (Shape::DependentArray(a, al), Shape::DependentArray(b, bl)) => {
                    self.unify_consts(
                        ConstArgument::from_array_parameter(al),
                        ConstArgument::from_array_parameter(bl),
                    )?;
                    self.pairs.push((a, b, scope));
                    None
                }
                (Shape::DependentArray(a, al), Shape::Array(b, bl))
                | (Shape::Array(b, bl), Shape::DependentArray(a, al)) => {
                    self.unify_consts(
                        ConstArgument::from_array_parameter(al),
                        ConstArgument::array_length(array_length(bl)),
                    )?;
                    self.pairs.push((a, b, scope));
                    None
                }
                (Shape::Slice(a), Shape::Slice(b)) => {
                    self.pairs.push((a, b, scope));
                    None
                }
                (Shape::Pointer(am, a), Shape::Pointer(bm, b)) if am == bm => {
                    self.pairs.push((a, b, scope));
                    None
                }
                (Shape::Reference(am, ar, a), Shape::Reference(bm, br, b)) if am == bm => {
                    if rigid {
                        let alpha = alpha.get_or_insert_with(Alpha::default);
                        if let Some(pair) = alpha.align(
                            depth,
                            ar,
                            br,
                            invariant && relation == Relation::MethodSignature,
                        )? && (track_regions || pair.0 != pair.1)
                        {
                            self.region_pairs.push(pair);
                        }
                    } else if ar != br {
                        if !contracts
                            && (captures_inner_region(ar, depth)
                                || captures_inner_region(br, depth))
                        {
                            return Err(Failure::Mismatch);
                        }
                        self.region_pairs.push((ar, br));
                    }
                    self.pairs.push((a, b, scope));
                    None
                }
                (Shape::Parameter(a, _), Shape::Parameter(b, _)) if a == b => None,
                _ if left == right => None,
                (Shape::Projection(..), _) | (_, Shape::Projection(..)) if trait_equal => {
                    if !escapes_binder {
                        return Err(Failure::OpaqueProjection);
                    }
                    None
                }
                _ => {
                    self.projection_mismatch = matches!(left_shape, Shape::Projection(..))
                        != matches!(right_shape, Shape::Projection(..));
                    return Err(Failure::Mismatch);
                }
            };
            self.relate_object_input_regions(scope, relation, region_start)?;
            if let Some((a, b, child_scope)) = lists {
                let reverse = relation == Relation::ProjectionResult
                    && matches!(left_shape, Shape::Tuple(..));
                self.relate_list(types, (left, a), (right, b), child_scope, reverse)?;
            }
        }
        if escapes_binder {
            Err(Failure::EscapingTraitBinder)
        } else if alpha
            .as_ref()
            .is_some_and(Alpha::callable_lifetime_mismatch)
        {
            Err(Failure::CallableLifetimeIdentity)
        } else {
            Ok(())
        }
    }

    #[inline]
    fn relate_variables(
        &mut self,
        types: &Types,
        (left, right): (Term, Term),
        (rigid, scope, mut alpha, header_binders): (bool, u32, Option<&mut Alpha>, u32),
        escapes_binder: &mut bool,
    ) -> Result<bool, Failure> {
        let depth = scope & !INVARIANT_INPUT;
        match (self.var(left), self.var(right)) {
            (Some((a, ra, ba, ga, oa, ca)), Some((b, rb, bb, gb, ob, cb))) => {
                let class = if a == Class::Any {
                    b
                } else if b == Class::Any || a == b {
                    a
                } else {
                    return Err(Failure::Mismatch);
                };
                let prefer_left = self.prefer_caller_root(left.0, right.0, false);
                let (root, leaf) = if prefer_left.unwrap_or(ra >= rb) {
                    (left, right)
                } else {
                    (right, left)
                };
                self.set_entry(leaf, Entry::Link(root));
                self.set_entry(
                    root,
                    Entry::Variable {
                        class,
                        rank: ra.max(rb) + u8::from(ra == rb),
                        bottom: ba || bb,
                        generic: ga || gb,
                        pending_operand: oa || ob,
                        captured: ca || cb,
                    },
                );
                return Ok(true);
            }
            (Some((class, ..)), None) | (None, Some((class, ..))) => {
                let (var, value) = if self.var(left).is_some() {
                    (left, right)
                } else {
                    (right, left)
                };
                if !Self::accepts(class, self.shape(types, value)) {
                    return Err(Failure::Mismatch);
                }
                if value.concrete().is_none() {
                    self.occurs(types, var, value)?;
                }
                if rigid
                    && let Some(alpha) = alpha.as_deref_mut()
                    && depth != 0
                    && self.captures_trait_binder(types, value, alpha.depth(depth))?
                {
                    alpha.reject_binder_capture()?;
                    // In a preview of for<'a> FnMut(&'a mut I), an item
                    // taking &'a mut &'b str cannot assign &'b str to I.
                    // Use the caller's borrow for the outer reference and
                    // compare its referent under the original binder.
                    if let Some((input, mutable, region)) = self.dispatch_borrow
                        && var == right
                        && var == self.find_root(input)
                        && alpha.depth(depth) == 1
                        && !alpha.callable_lifetime_mismatch()
                    {
                        let view = match self.shape(types, value) {
                            Some(Shape::Reference(mode, Region::Bound { depth: 0, .. }, _))
                                if !mode || mutable =>
                            {
                                let referent = self.variable(Class::Any);
                                self.defer_structure(Shape::Reference(mode, region, referent), &[])
                            }
                            // A mapper can inspect a field before its caller
                            // supplies the input lifetime. Share the tuple
                            // shape and relate each element under the binder.
                            // No caller variable takes a bound region.
                            Some(Shape::Tuple(fields)) => {
                                let count = self.list_len(types, value, fields);
                                let mut elements = Vec::new();
                                for _ in 0..count {
                                    self.spend()?;
                                    elements.push(self.variable(Class::Any));
                                }
                                self.defer_structure(Shape::Tuple(List::EMPTY), &elements)
                            }
                            _ => return Ok(true),
                        };
                        self.set_entry(var, Entry::Link(view));
                        self.pairs.push((value, view, scope));
                    }
                    return Ok(true);
                }
                if header_binders != 0
                    && var == right
                    && self.captures_trait_binder(
                        types,
                        value,
                        alpha.ok_or(Failure::EscapingTraitBinder)?.depth(depth) + header_binders,
                    )?
                {
                    // A caller hole cannot capture the header binder. A
                    // sibling equation can still rule out this candidate.
                    *escapes_binder = true;
                    return Ok(true);
                }
                self.set_entry(var, Entry::Link(value));
                return Ok(true);
            }
            (None, None) => {}
        }
        Ok(false)
    }

    fn relate_list(
        &mut self,
        types: &Types,
        (left, a): (Term, List),
        (right, b): (Term, List),
        scope: u32,
        reverse: bool,
    ) -> Result<(), Failure> {
        let count = self.list_len(types, left, a);
        if count != self.list_len(types, right, b) {
            return Err(Failure::Mismatch);
        }
        for position in 0..count {
            let index = if reverse {
                position
            } else {
                count - 1 - position
            };
            self.pairs.push((
                self.list_child(types, left, a, index),
                self.list_child(types, right, b, index),
                scope,
            ));
        }
        Ok(())
    }

    fn relate_applied_arguments(
        &mut self,
        types: &Types,
        [(left, left_shape), (right, right_shape)]: [(Term, Shape<Term>); 2],
        (scope, depth, contracts, invariant): (u32, u32, bool, bool),
        track_regions: bool,
        mut alpha: Option<&mut Alpha>,
    ) -> Result<(), Failure> {
        let (l, la) = applied_constructor(left_shape);
        let (r, ra) = applied_constructor(right_shape);
        if !contracts && l != r {
            return Err(Failure::Mismatch);
        }
        self.relate_item_arguments(types, (left, la), (right, ra), scope)?;
        for (&left, &right) in types
            .region_lists
            .get(l)
            .iter()
            .zip(types.region_lists.get(r))
        {
            if let Some(alpha) = alpha.as_mut() {
                if let Some(pair) = alpha.align(depth, left, right, invariant)?
                    && (track_regions || pair.0 != pair.1)
                {
                    self.region_pairs.push(pair);
                }
            } else if left != right {
                self.region_pairs.push((left, right));
            }
        }
        Ok(())
    }

    fn relate_item_arguments(
        &mut self,
        types: &Types,
        (left, left_list): (Term, List),
        (right, right_list): (Term, List),
        scope: u32,
    ) -> Result<(), Failure> {
        let count = self.item_arguments(types, left, left_list).len();
        if count != self.item_arguments(types, right, right_list).len() {
            return Err(Failure::Mismatch);
        }
        for index in (0..count).rev() {
            let left = self.item_arguments(types, left, left_list)[index];
            let right = self.item_arguments(types, right, right_list)[index];
            match (left, right) {
                (Argument::Type(a), Argument::Type(b)) => self.pairs.push((a, b, scope)),
                (Argument::Const(a), Argument::Const(b)) => self.unify_consts(a, b)?,
                _ => unreachable!(),
            }
        }
        Ok(())
    }

    fn finish_shape(
        &mut self,
        types: &mut Types,
        term: Term,
        shape: Shape<Term>,
        resolve: impl Fn(&mut Self, Term) -> Term,
    ) -> Result<TypeId, Failure> {
        let shape = match shape {
            Shape::Item(_, _, arguments, ..)
            | Shape::Aggregate(_, _, _, arguments)
            | Shape::Closure(_, _, arguments, _)
            | Shape::Opaque(_, _, _, arguments)
            | Shape::Future(_, _, arguments)
            | Shape::Coroutine(_, arguments)
            | Shape::Generator(_, _, arguments) => {
                let arguments = self.finish_arguments(types, arguments, &resolve)?;
                match shape {
                    Shape::Item(def, signature, _, lifetimes) => {
                        Shape::Item(def, signature, arguments, lifetimes)
                    }
                    Shape::Closure(id, signature, _, env) => {
                        Shape::Closure(id, signature, arguments, env)
                    }
                    Shape::Aggregate(def, index, regions, _) => {
                        Shape::Aggregate(def, index, regions, arguments)
                    }
                    Shape::Opaque(def, flags, regions, _) => {
                        Shape::Opaque(def, flags, regions, arguments)
                    }
                    Shape::Future(def, regions, _) => Shape::Future(def, regions, arguments),
                    Shape::Generator(def, item, _) => Shape::Generator(def, item, arguments),
                    Shape::Coroutine(def, _) => Shape::Coroutine(def, arguments),
                    _ => unreachable!(),
                }
            }
            Shape::DependentArray(element, parameter) => {
                match self.const_root(ConstArgument::from_array_parameter(parameter)) {
                    value @ ConstArgument::Scalar { .. } => {
                        Shape::Array(element, value.array().ok_or(Failure::Unresolved)?)
                    }
                    ConstArgument::Parameter(def) => Shape::DependentArray(element, def),
                    ConstArgument::Infer(_)
                    | ConstArgument::Aggregate { .. }
                    | ConstArgument::Variant { .. } => return Err(Failure::Unresolved),
                }
            }
            other => other,
        };
        self.canonical_children.clear();
        let list = match shape {
            Shape::Tuple(list)
            | Shape::Function {
                parameters: list, ..
            } => {
                for index in 0..self.list_len(types, term, list) {
                    let child = self.list_child(types, term, list, index);
                    let ty = resolve(self, child).concrete().ok_or(Failure::Unresolved)?;
                    self.canonical_children.push(ty);
                }
                types.lists.intern(&self.canonical_children)
            }
            _ => List::EMPTY,
        };
        let mut shape = shape.try_map(
            |child| resolve(self, child).concrete().ok_or(Failure::Unresolved),
            |_| Ok(list),
        )?;
        if let Entry::ShapeWithCallerInputs(_) = self.entries[term.0 as usize] {
            use super::regions::substitute::{SignatureOrder, Substituter, shift};
            // This closure introduces no lifetimes. A tuple field supplied
            // by its caller may also be its result. Move both under the
            // signature, preserving previously exported and nested names.
            return Ok(Substituter::default().map_signature(
                types,
                shape,
                0,
                &|region, nesting| match region {
                    Region::Bound { depth, .. } if depth == nesting => shift(region, 1),
                    _ => region,
                },
                SignatureOrder::Inputs,
            ));
        }
        if let Entry::ShapeWithCallerChild(_) = self.entries[term.0 as usize] {
            // A closure result or inferred referent shared with the caller
            // settles in the caller's frame. Shift it under the signature's
            // binder on publication, after its type is known.
            let (Shape::Function { result: child, .. } | Shape::Reference(_, _, child)) =
                &mut shape
            else {
                unreachable!()
            };
            *child = lift_caller_type(types, *child);
        }
        Ok(types.intern(shape))
    }

    fn finish_arguments(
        &mut self,
        types: &mut Types,
        arguments: List,
        resolve: impl Fn(&mut Self, Term) -> Term,
    ) -> Result<List, Failure> {
        self.generic_children.clear();
        for index in 0..self.arguments.get(arguments).len() {
            let argument = match self.arguments.get(arguments)[index] {
                Argument::Type(ty)
                    if ty.concrete().is_none()
                        && matches!(self.entries[ty.0 as usize], Entry::CallerArgument(_)) =>
                {
                    let ty = resolve(self, ty).concrete().ok_or(Failure::Unresolved)?;
                    Argument::Type(lift_caller_type(types, ty).into())
                }
                Argument::Type(ty) => Argument::Type(resolve(self, ty)),
                Argument::Const(value) => match self.const_root(value) {
                    ConstArgument::Infer(_) => return Err(Failure::Unresolved),
                    value => Argument::Const(value),
                },
            };
            self.generic_children.push(argument);
        }
        Ok(types.arguments.intern(&self.generic_children))
    }

    pub(super) fn finish(&mut self, types: &mut Types, term: Term) -> Result<TypeId, Failure> {
        self.finish_with(types, term, true)
    }

    pub(super) fn finish_known(
        &mut self,
        types: &mut Types,
        term: Term,
    ) -> Result<Option<TypeId>, Failure> {
        match self.finish_with(types, term, false) {
            Ok(ty) => Ok(Some(ty)),
            Err(Failure::Unresolved) => Ok(None),
            Err(error) => Err(error),
        }
    }

    fn finish_with(
        &mut self,
        types: &mut Types,
        term: Term,
        default: bool,
    ) -> Result<TypeId, Failure> {
        self.pending.clear();
        let term = self.root(term);
        if let Some(ty) = term.concrete() {
            return Ok(ty);
        }
        self.pending.push((term, false));
        while let Some((term, finish)) = self.pending.pop() {
            let term = self.root(term);
            if term.concrete().is_some() {
                continue;
            }
            self.spend()?;
            let ty = match self.entries[term.0 as usize] {
                Entry::Variable { .. } if !default => return Err(Failure::Unresolved),
                Entry::Variable { class, bottom, .. } => match (class, bottom) {
                    (Class::Integer, _) => Primitive::Integer(IntType::I32).ty(),
                    (Class::Float, _) => Primitive::Float(FloatType::F64).ty(),
                    (Class::Any, true) => self.never_fallback,
                    (Class::Any, false) => return Err(Failure::Unresolved),
                },
                Entry::Shape(index)
                | Entry::ShapeWithCallerInputs(index)
                | Entry::ShapeWithCallerChild(index)
                    if finish =>
                {
                    self.finish_shape(types, term, self.shapes[index as usize], Self::root)?
                }
                Entry::Shape(index)
                | Entry::ShapeWithCallerInputs(index)
                | Entry::ShapeWithCallerChild(index) => {
                    self.pending.push((term, true));
                    self.walk.clear();
                    self.push_children(types, term, self.shapes[index as usize]);
                    self.pending
                        .extend(self.walk.iter().map(|&child| (child, false)));
                    continue;
                }
                Entry::Object(index) if finish => self.finish_object(types, index, Self::root)?,
                Entry::Object(index) => {
                    self.pending.push((term, true));
                    self.walk.clear();
                    self.push_object_children(index);
                    self.pending
                        .extend(self.walk.iter().map(|&child| (child, false)));
                    continue;
                }
                Entry::Link(_) | Entry::CallerArgument(_) => unreachable!(),
            };
            self.set_entry(term, Entry::Link(ty.into()));
        }
        self.root(term).concrete().ok_or(Failure::Unresolved)
    }
}
