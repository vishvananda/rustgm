use super::{
    Abi, AggregateDeclarations, Application, Argument, Checker, DefId, IntType, List, Primitive,
    Region, Schema, Shape, TypeId, instances,
};
use crate::names::external::{ComparisonHeader, ComparisonMethod, ComparisonTrait};
use crate::source::Missing;

impl Checker<'_> {
    pub(in crate::names::types) fn library_equality_product(&self, definition: DefId) -> bool {
        self.graph
            .external_option
            .as_deref()
            .is_some_and(|(header, _)| header.definition == definition)
            || self
                .graph
                .external_result
                .as_deref()
                .is_some_and(|(header, _)| header.definition == definition)
            || self
                .graph
                .manually_drop
                .as_deref()
                .is_some_and(|(header, _)| header.definition == definition)
    }

    pub(in crate::names::types) fn reserve_comparison(
        &mut self,
    ) -> std::result::Result<(), Missing> {
        let Some(header) = self.graph.comparison.as_deref() else {
            return Ok(());
        };
        let first = header.declaration(ComparisonTrait::PartialEq);
        if first.is_none_or(|first| self.typed.traits.schemas.contains_key(&first.definition)) {
            return Ok(());
        }
        if let Some(option) = header.option
            && self.typed.definitions[option.definition.index()].is_none()
        {
            self.reserve_library_parameters(option.definition, &[option.parameter], header.source)?;
            AggregateDeclarations::declare_option(self, option, header.source)?;
        }
        let boolean = Primitive::Bool.ty();
        let (ordering, partial_result) = if let Some(option) = header.option
            && let Some(option) = self.typed.definitions[option.definition.index()]
        {
            let (definition, variants) = header.ordering()?;
            let ordering = AggregateDeclarations::declare_fieldless_library_enum(
                self,
                definition,
                header.source,
                IntType::I8,
                variants,
                [-1, 0, 1],
            )?;
            let Shape::Aggregate(def, nominal, lifetimes, _) = self.typed.types.get(option) else {
                return Err(Missing("expected library comparison type"));
            };
            let types = &mut self.typed.types;
            let arguments = types.arguments.intern(&[ordering.into()]);
            (
                ordering,
                types.intern(Shape::Aggregate(def, nominal, lifetimes, arguments)),
            )
        } else {
            (boolean, boolean)
        };
        for (kind, _) in header.declarations() {
            self.reserve_comparison_trait(header, kind, ordering, partial_result)?;
        }
        Ok(())
    }

    fn reserve_comparison_trait(
        &mut self,
        header: &ComparisonHeader,
        kind: ComparisonTrait,
        ordering: TypeId,
        partial_result: TypeId,
    ) -> std::result::Result<(), Missing> {
        let declaration = header
            .declaration(kind)
            .ok_or(Missing("comparison trait"))?;
        let definition = declaration.definition;
        let self_def = declaration.subject;
        let subject = self.typed.types.parameter(self_def, false, false, false);
        self.typed
            .types
            .parameter_origins
            .insert(self_def, (self_def, 0));
        self.typed.definitions[self_def.index()] = Some(subject);
        let operand = if let Some(rhs) = declaration.rhs {
            self.reserve_library_parameters(definition, &[rhs], header.source)?;
            let slot = self.generics.range(definition).start;
            self.generics.parameters[slot].default = Some(header.source);
            self.generics.parameters[slot].sized = false;
            self.generics.defaults.insert(rhs, subject.into());
            let ty = self.typed.types.parameter(rhs, false, false, false);
            self.typed
                .types
                .parameter_origins
                .insert(rhs, (definition, 0));
            self.typed.definitions[rhs.index()] = Some(ty);
            Some(ty)
        } else {
            None
        };
        let types = &mut self.typed.types;
        let arguments = operand.map_or(List::EMPTY, |rhs| types.arguments.intern(&[rhs.into()]));
        let traits = &mut self.typed.traits;
        let application = Application {
            definition,
            subject,
            arguments,
            lifetimes: List::EMPTY,
        };
        traits.schemas.insert(
            definition,
            Schema {
                self_def,
                lifetimes: 0,
                unsafe_: false,
                auto: false,
                sized_self: types.sized(subject),
            },
        );
        traits.identities.insert(definition, application);
        traits.library_methods.entry(definition).or_default();

        let parents: &[_] = match kind {
            ComparisonTrait::Eq | ComparisonTrait::PartialOrd => &[ComparisonTrait::PartialEq],
            ComparisonTrait::Ord => &[ComparisonTrait::Eq, ComparisonTrait::PartialOrd],
            ComparisonTrait::PartialEq => &[],
        };
        for &parent in parents {
            let arguments = match (parent, operand) {
                (ComparisonTrait::Eq, _) => List::EMPTY,
                (_, Some(_)) => arguments,
                (_, None) => types.arguments.intern(&[subject.into()]),
            };
            let parent = Application {
                definition: header
                    .declaration(parent)
                    .ok_or(Missing("comparison supertrait"))?
                    .definition,
                arguments,
                ..application
            };
            traits
                .supertraits
                .entry(definition)
                .or_default()
                .push((header.source, parent));
        }

        for &kind in kind.methods() {
            let method = header.method(kind)?;
            let owned = kind.owned();
            let parameters = if owned {
                let arity = if kind == ComparisonMethod::Clamp {
                    3
                } else {
                    2
                };
                types.lists.intern(&[subject; 3][..arity])
            } else {
                let inputs = [subject, operand.unwrap_or(subject)];
                let parameters = [0_u32, 1].map(|index| {
                    let region = Region::Bound { depth: 0, index };
                    types.intern(Shape::Reference(false, region, inputs[index as usize]))
                });
                types.lists.intern(&parameters)
            };
            let result = match kind {
                ComparisonMethod::Compare => ordering,
                ComparisonMethod::PartialCompare => partial_result,
                _ if owned => subject,
                _ => Primitive::Bool.ty(),
            };
            let signature = types.intern(Shape::Function {
                binders: if owned { 0 } else { 2 },
                parameters,
                result,
                unsafe_: false,
                abi: Abi::Rust,
                variadic: false,
            });
            let item = types.intern(Shape::Item(method, signature, List::EMPTY, List::EMPTY));
            self.typed.definitions[method.index()] = Some(item);
            self.typed.templates.insert(
                method,
                instances::Template::new(std::iter::once(self_def).chain(declaration.rhs)),
            );
            traits.method_traits.insert(method, (definition, self_def));
            traits
                .method_names
                .insert((definition, self.graph.def(method).name), method);
            traits
                .library_methods
                .get_mut(&definition)
                .ok_or(Missing("comparison method list"))?
                .push((method, u32::from(!owned)));
        }
        Ok(())
    }

    pub(in crate::names::types) fn has_comparison_source_candidates(
        &self,
        definition: DefId,
        subject: TypeId,
    ) -> bool {
        let traits = &self.typed.traits;
        traits
            .by_subject
            .get(&(definition, subject))
            .is_some_and(|choices| !choices.is_empty())
            || traits.has_open_header(&self.typed.types, definition, subject)
    }

    pub(in crate::names::types) fn builtin_comparison_scalar(
        &self,
        definition: DefId,
        subject: TypeId,
        rhs: Option<TypeId>,
    ) -> bool {
        let Some(header) = &self.graph.comparison else {
            return false;
        };
        let Some(kind) = header.trait_kind(definition) else {
            return false;
        };
        if rhs.is_some_and(|rhs| rhs != subject) {
            return false;
        }
        match self.typed.types.get(subject) {
            Shape::Primitive(Primitive::Integer(_) | Primitive::Bool | Primitive::Char) => true,
            Shape::Primitive(Primitive::Float(_)) => matches!(
                kind,
                ComparisonTrait::PartialEq | ComparisonTrait::PartialOrd
            ),
            Shape::Aggregate(def, ..) => {
                Some(def) == header.ordering_def()
                    || matches!(kind, ComparisonTrait::PartialEq | ComparisonTrait::Eq)
                        && self
                            .graph
                            .atomic_ordering
                            .as_ref()
                            .is_some_and(|atomic| atomic.definition == def)
            }
            _ => false,
        }
    }

    pub(in crate::names::types) fn derived_equality(
        &self,
        kind: ComparisonTrait,
        subject: TypeId,
        rhs: Option<TypeId>,
    ) -> Option<u32> {
        let flag = match kind {
            ComparisonTrait::PartialEq if rhs == Some(subject) => {
                super::super::super::equality::PARTIAL_EQ
            }
            ComparisonTrait::Eq => super::super::super::equality::EQ,
            _ => return None,
        };
        let Shape::Aggregate(_, nominal, ..) = self.typed.types.get(subject) else {
            return None;
        };
        (self.typed.aggregates.nominals[nominal as usize]
            .derives
            .equality
            & flag
            != 0)
            .then_some(nominal)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::names::types) enum ComparisonForward {
    Reference,
    Sequence,
}

pub(in crate::names::types) fn forwarded_comparison<T: Copy + From<TypeId>>(
    kind: ComparisonTrait,
    left: Shape<T>,
    right: Option<Shape<T>>,
    mut shape: impl FnMut(T) -> Option<Shape<T>>,
) -> Option<(ComparisonForward, T, Option<T>)> {
    use ComparisonForward::{Reference, Sequence};
    if right.is_none()
        && matches!(
            kind,
            ComparisonTrait::PartialEq | ComparisonTrait::PartialOrd
        )
    {
        return None;
    }

    if let Shape::Reference(left_mutable, _, left_inner) = left {
        if let Some(Shape::Reference(right_mutable, _, right_inner)) = right {
            return (kind == ComparisonTrait::PartialEq || left_mutable == right_mutable)
                .then_some((Reference, left_inner, Some(right_inner)));
        }
        if matches!(kind, ComparisonTrait::Eq | ComparisonTrait::Ord) {
            return Some((Reference, left_inner, None));
        }
    }
    if matches!(left, Shape::Primitive(Primitive::Str)) {
        let byte = Primitive::Integer(crate::literal::number::IntType::U8).ty();
        return right
            .is_none_or(|right| matches!(right, Shape::Primitive(Primitive::Str)))
            .then(|| (Sequence, byte.into(), right.map(|_| byte.into())));
    }
    let left = sequence_input(left, &mut shape)?;
    let right = match right {
        Some(right) => Some(sequence_input(right, &mut shape)?),
        None => None,
    };
    if let Some(right) = right {
        match (left.1, right.1) {
            (SequenceLength::Slice, SequenceLength::Slice) => {}
            (l, r) if l == r && !left.2 && !right.2 => {}
            (SequenceLength::Slice, _) | (_, SequenceLength::Slice)
                if kind == ComparisonTrait::PartialEq => {}
            _ => return None,
        }
        if kind != ComparisonTrait::PartialEq && (left.2 || right.2) {
            return None;
        }
    }
    Some((Sequence, left.0, right.map(|right| right.0)))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SequenceLength {
    Array([u32; 2]),
    DependentArray(DefId),
    Slice,
}

fn sequence_input<T: Copy>(
    input: Shape<T>,
    shape: &mut impl FnMut(T) -> Option<Shape<T>>,
) -> Option<(T, SequenceLength, bool)> {
    match input {
        Shape::Array(element, len) => Some((element, SequenceLength::Array(len), false)),
        Shape::DependentArray(element, len) => {
            Some((element, SequenceLength::DependentArray(len), false))
        }
        Shape::Slice(element) => Some((element, SequenceLength::Slice, false)),
        Shape::Reference(_, _, slice) => match shape(slice)? {
            Shape::Slice(element) => Some((element, SequenceLength::Slice, true)),
            _ => None,
        },
        _ => None,
    }
}

pub(super) fn comparison_application(
    checker: &Checker<'_>,
    goal: Application,
) -> Option<(ComparisonTrait, Option<TypeId>)> {
    let kind = checker
        .graph
        .comparison
        .as_ref()?
        .trait_kind(goal.definition)?;
    let rhs = match checker.typed.types.arguments.get(goal.arguments) {
        [Argument::Type(rhs)] => Some(rhs.concrete()?),
        [] => None,
        _ => return None,
    };
    Some((kind, rhs))
}

pub(super) fn equality_application(
    kind: ComparisonTrait,
    subject: TypeId,
    rhs: Option<TypeId>,
) -> bool {
    match kind {
        ComparisonTrait::PartialEq => rhs == Some(subject),
        ComparisonTrait::Eq => rhs.is_none(),
        _ => false,
    }
}
