use super::{
    Abi, Argument, Checker, DefId, Graph, List, Region, Shape, Site, TypeId, Types, instances,
};
use crate::names::external::SliceCursorHeader;

impl Checker<'_> {
    pub(super) fn reserve_slice_iteration(&mut self) {
        let Some(&(headers, source)) = self.graph.slice_cursors.as_deref() else {
            return;
        };
        for (mutable, header) in [false, true].into_iter().zip(headers) {
            for (index, method) in [header.slice, header.array, header.next]
                .into_iter()
                .enumerate()
            {
                let [input, output] = header.application[index]
                    .map(|def| self.typed.types.parameter(def, true, false, false));
                let types = &mut self.typed.types;
                let receiver = if index == 2 {
                    types.intern(Shape::Reference(
                        true,
                        Region::Bound { depth: 0, index: 0 },
                        input,
                    ))
                } else {
                    input
                };
                self.record_slice_callable(
                    method,
                    &header.application[index],
                    receiver,
                    output,
                    u32::from(index == 2),
                );
            }
            let method = header.inherent;
            self.reserve_library_parameters(method, &[header.inherent_element], source);
            let element = self.typed.definitions[header.inherent_element.index()].unwrap();
            let template = self.typed.definitions[header.nominal.definition.index()].unwrap();
            let types = &mut self.typed.types;
            let region = Region::Bound { depth: 0, index: 0 };
            let slice = types.intern(Shape::Slice(element));
            let receiver = types.intern(Shape::Reference(mutable, region, slice));
            let Shape::Aggregate(def, nominal, regions, _) = types.get(template) else {
                unreachable!();
            };
            let arguments = types.arguments.intern(&[element.into()]);
            let output = types.intern(Shape::Aggregate(def, nominal, regions, arguments));
            self.record_slice_callable(method, &[header.inherent_element], receiver, output, 1);
        }
    }

    fn record_slice_callable(
        &mut self,
        method: DefId,
        parameters: &[DefId],
        receiver: TypeId,
        result: TypeId,
        binders: u32,
    ) {
        let types = &mut self.typed.types;
        for (slot, &parameter) in parameters.iter().enumerate() {
            types
                .parameter_origins
                .entry(parameter)
                .or_insert((method, slot as u32));
        }
        let inputs = types.lists.intern(&[receiver]);
        let signature = types.intern(Shape::Function {
            binders,
            parameters: inputs,
            result,
            unsafe_: false,
            abi: Abi::Rust,
            variadic: false,
        });
        self.typed.definitions[method.index()] =
            Some(types.intern(Shape::Item(method, signature, List::EMPTY, List::EMPTY)));
        self.typed
            .templates
            .insert(method, instances::Template::new(parameters.iter().copied()));
    }

    pub(in crate::names::types) fn slice_cursor_application(
        &mut self,
        subject: TypeId,
        conversion: bool,
    ) -> Option<(TypeId, TypeId)> {
        let (headers, _) = self.graph.slice_cursors.as_deref()?;
        let types = &mut self.typed.types;
        let (mutable, region, element, cursor) = if conversion {
            let Shape::Reference(mutable, region, referent) = types.get(subject) else {
                return None;
            };
            let (Shape::Slice(element)
            | Shape::Array(element, _)
            | Shape::DependentArray(element, _)) = types.get(referent)
            else {
                return None;
            };
            let template =
                self.typed.definitions[headers[usize::from(mutable)].nominal.definition.index()]?;
            let Shape::Aggregate(def, nominal, ..) = types.get(template) else {
                unreachable!();
            };
            let regions = types.region_lists.intern(&[region]);
            let arguments = types.arguments.intern(&[element.into()]);
            let cursor = types.intern(Shape::Aggregate(def, nominal, regions, arguments));
            (mutable, region, element, cursor)
        } else {
            let (mutable, region, element) = self.graph.slice_cursor_parts(types, subject)?;
            (mutable, region, element, subject)
        };
        let item = types.intern(Shape::Reference(mutable, region, element));
        Some((item, cursor))
    }
}

impl Graph {
    pub(in crate::names::types) fn slice_cursor_parts(
        &self,
        types: &Types,
        cursor: TypeId,
    ) -> Option<(bool, Region, TypeId)> {
        let (headers, _) = self.slice_cursors.as_deref()?;
        let Shape::Aggregate(def, _, regions, arguments) = types.get(cursor) else {
            return None;
        };
        let mutable = if def == headers[0].nominal.definition {
            false
        } else if def == headers[1].nominal.definition {
            true
        } else {
            return None;
        };
        let [Argument::Type(element)] = types.arguments.get(arguments) else {
            unreachable!();
        };
        Some((
            mutable,
            types.region_lists.get(regions)[0],
            element.concrete()?,
        ))
    }

    pub(in crate::names::types) fn slice_cursor_method(
        &self,
        def: DefId,
    ) -> Option<(SliceCursorHeader, Site)> {
        let (headers, source) = self.slice_cursors.as_deref()?;
        headers
            .iter()
            .find(|header| {
                [header.slice, header.array, header.next, header.inherent].contains(&def)
            })
            .map(|&header| (header, *source))
    }
}
