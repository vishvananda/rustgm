use super::{Argument, List, Shape, TypeId, Types};

#[derive(Clone, Copy)]
pub(in crate::names::types) enum Child {
    Direct(TypeId),
    Opaque(List),
    Projection(TypeId, List),
    Future(List),
    Function(u32, List, TypeId),
    Pattern(TypeId),
    Object(List),
    Item(TypeId, List),
    Closure(TypeId, List, TypeId),
    Generator(TypeId, List),
    Coroutine(List),
}

impl Types {
    pub(super) fn record_opaque_summary(&mut self, id: TypeId, shape: Shape<TypeId>) {
        if matches!(shape, Shape::Opaque(..))
            || self.opaque_containing.get().is_some() && self.shape_contains_opaque(shape)
        {
            let bits = self.opaque_containing.ensure();
            let word = id.index() / 64;
            if word >= bits.len() {
                bits.resize(word + 1, 0);
            }
            bits[word] |= 1 << (id.index() % 64);
        }
    }

    pub(super) fn rewind_opaque_summary(&mut self, shapes: usize) {
        if let Some(bits) = self.opaque_containing.get_mut() {
            bits.truncate(shapes.div_ceil(64));
            let remainder = shapes % 64;
            if remainder != 0
                && let Some(word) = bits.get_mut(shapes / 64)
            {
                *word &= (1 << remainder) - 1;
            }
        }
    }

    pub(in crate::names::types) fn contains_opaque(&self, ty: TypeId) -> bool {
        self.opaque_containing
            .get()
            .and_then(|bits| bits.get(ty.index() / 64))
            .is_some_and(|word| word & (1 << (ty.index() % 64)) != 0)
    }

    pub(in crate::names::types) fn for_each_type_argument(
        &self,
        list: List,
        mut visit: impl FnMut(TypeId),
    ) {
        for &arg in self.arguments.get(list) {
            if let Argument::Type(term) = arg
                && let Some(inner) = term.concrete()
            {
                visit(inner);
            }
        }
    }

    pub(in crate::names::types) fn for_each_child(&self, ty: TypeId, mut visit: impl FnMut(Child)) {
        match self.get(ty) {
            Shape::Reference(_, _, inner)
            | Shape::Pointer(_, inner)
            | Shape::Slice(inner)
            | Shape::Array(inner, _)
            | Shape::DependentArray(inner, _) => visit(Child::Direct(inner)),
            Shape::Tuple(items) => {
                for &item in self.lists.get(items) {
                    visit(Child::Direct(item));
                }
            }
            Shape::Aggregate(_, _, _, args) => {
                self.for_each_type_argument(args, |inner| visit(Child::Direct(inner)));
            }
            Shape::Opaque(_, _, _, args) => visit(Child::Opaque(args)),
            Shape::Projection(_, base, _, args) => visit(Child::Projection(base, args)),
            Shape::Future(_, _, args) => visit(Child::Future(args)),
            Shape::Function {
                binders,
                parameters,
                result,
                ..
            } => visit(Child::Function(binders, parameters, result)),
            Shape::Pattern(inner, _) => visit(Child::Pattern(inner)),
            Shape::Object(_, bounds) => visit(Child::Object(bounds)),
            Shape::Item(_, signature, args, _) => visit(Child::Item(signature, args)),
            Shape::Closure(_, signature, args, env) => {
                visit(Child::Closure(signature, args, env));
            }
            Shape::Generator(_, item, args) => visit(Child::Generator(item, args)),
            Shape::Coroutine(_, args) => visit(Child::Coroutine(args)),
            Shape::Never | Shape::Primitive(_) | Shape::Parameter(..) | Shape::Foreign(_) => {}
        }
    }

    fn shape_contains_opaque(&self, shape: Shape<TypeId>) -> bool {
        let types = |list| {
            self.lists
                .get(list)
                .iter()
                .any(|&ty| self.contains_opaque(ty))
        };
        let arguments = |list| {
            self.arguments
                .get(list)
                .iter()
                .any(|argument| match *argument {
                    Argument::Type(ty) => ty.concrete().is_none_or(|id| self.contains_opaque(id)),
                    Argument::Const(_) => false,
                })
        };
        match shape {
            Shape::Opaque(..) => true,
            Shape::Projection(_, base, _, args) => {
                self.contains_opaque(base)
                    || arguments(args)
                    || arguments(self.arguments.family_arguments(args).1)
            }
            Shape::Object(_, bounds) => self.object_bound_list(bounds).iter().any(|bound| {
                bound
                    .inputs()
                    .is_some_and(|inputs| arguments(inputs.arguments))
                    || bound.result().is_some_and(|ty| self.contains_opaque(ty))
            }),
            Shape::Aggregate(_, _, _, args)
            | Shape::Future(_, _, args)
            | Shape::Coroutine(_, args) => arguments(args),
            Shape::Generator(_, item, args) => self.contains_opaque(item) || arguments(args),
            Shape::Item(_, signature, args, _) => {
                self.contains_opaque(signature) || arguments(args)
            }
            Shape::Closure(_, signature, args, env) => {
                self.contains_opaque(signature) || self.contains_opaque(env) || arguments(args)
            }
            Shape::Function {
                parameters, result, ..
            } => self.contains_opaque(result) || types(parameters),
            Shape::Tuple(list) => types(list),
            Shape::Pointer(_, child)
            | Shape::Reference(_, _, child)
            | Shape::Array(child, _)
            | Shape::DependentArray(child, _)
            | Shape::Pattern(child, _)
            | Shape::Slice(child) => self.contains_opaque(child),
            _ => false,
        }
    }
}

#[cfg(test)]
mod opaque_summary_tests {
    use super::super::*;

    #[test]
    fn shared_dag_opaque_summary_and_rewind() {
        let mut types = Types::default();
        let mut plain = Primitive::Integer(IntType::U8).ty();
        for _ in 0..24 {
            let list = types.lists.intern(&[plain, plain]);
            plain = types.intern(Shape::Tuple(list));
        }
        assert!(!types.contains_opaque(plain));

        let checkpoint = types.checkpoint();
        let opaque = types.intern(Shape::Opaque(
            OpaqueId {
                owner: super::super::super::DefId::new(1),
                index: 0,
            },
            0,
            List::EMPTY,
            List::EMPTY,
        ));
        let mut with_opaque = opaque;
        for _ in 0..24 {
            let list = types.lists.intern(&[with_opaque, with_opaque]);
            with_opaque = types.intern(Shape::Tuple(list));
        }
        assert!(types.contains_opaque(opaque));
        assert!(types.contains_opaque(with_opaque));
        assert!(!types.contains_opaque(plain));

        types.rewind(checkpoint);
        let rewind_list = types.lists.intern(&[plain, plain]);
        let after_rewind = types.intern(Shape::Tuple(rewind_list));
        assert!(!types.contains_opaque(after_rewind));
    }
}
