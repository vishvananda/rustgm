use super::{Checker, DefId, List, Result, Selection, Shape, Site, TypeId, store};

impl Selection {
    pub(super) fn resolve_slice_cursor(
        &mut self,
        checker: &mut Checker<'_>,
        subject: TypeId,
        (item, cursor): (TypeId, TypeId),
        conversion: bool,
    ) -> Option<(DefId, List, List)> {
        let (headers, _) = checker.graph.slice_cursors.as_deref()?;
        let types = &mut checker.typed.types;
        let (mutable, _, _) = checker.graph.slice_cursor_parts(types, cursor)?;
        let header = headers[usize::from(mutable)];
        let (method, result) = if conversion {
            if subject == cursor {
                return None;
            }
            let Shape::Reference(_, _, referent) = types.get(subject) else {
                return None;
            };
            let method = if matches!(types.get(referent), Shape::Slice(_)) {
                header.slice
            } else {
                header.array
            };
            (method, cursor)
        } else {
            let option = checker.graph.external_option.as_ref()?.0.definition;
            let template = checker
                .typed
                .definitions
                .get(option.index())
                .copied()
                .flatten()?;
            let Shape::Aggregate(_, nominal, regions, _) = types.get(template) else {
                return None;
            };
            let arguments = types.arguments.intern(&[item.into()]);
            let result = types.intern(Shape::Aggregate(option, nominal, regions, arguments));
            (header.next, result)
        };
        let arguments = types.arguments.intern(&[subject.into(), result.into()]);
        Some((method, arguments, List::EMPTY))
    }

    pub(super) fn prepare_iterator_call(
        &mut self,
        checker: &mut Checker<'_>,
        site: Site,
        index: usize,
    ) -> Result<()> {
        let Some(&(header, _)) = checker.graph.iteration.as_deref() else {
            return Ok(());
        };
        let instance = &self.instances.bodies[index];
        if instance.def != header.reference_next {
            return Ok(());
        }
        let symbol = instance.symbol;
        let arguments = instance.arguments;
        let types = &mut checker.typed.types;
        let Shape::Function {
            parameters, result, ..
        } = types.get(instance.signature)
        else {
            unreachable!()
        };
        let receiver = types.lists.get(parameters)[0];
        let Shape::Reference(_, region, inner) = types.get(receiver) else {
            unreachable!()
        };
        let Shape::Reference(_, _, referent) = types.get(inner) else {
            unreachable!()
        };
        let borrow = types.intern(Shape::Reference(true, region, referent));
        let parameters = types.lists.intern(&[borrow]);
        let signature = types.intern(Shape::Function {
            binders: 1,
            parameters,
            result,
            unsafe_: false,
            abi: store::Abi::Rust,
            variadic: false,
        });
        let method = header.iterator.method;
        let item = types.intern(Shape::Item(method, signature, arguments, List::EMPTY));
        self.select_callable(checker, site, None, item, method, arguments)?;
        self.storage
            .charge(size_of::<(DefId, TypeId)>(), checker, site)?;
        self.instances
            .iterator_calls
            .get_or_insert_with(Box::default)
            .insert(symbol, item);
        Ok(())
    }
}
