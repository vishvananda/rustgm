use super::{Checker, List, Region, Shape, instances, store};
use crate::names::external::AssignmentHeader;

impl Checker<'_> {
    pub(in crate::names::types) fn reserve_assignment_method(&mut self, header: &AssignmentHeader) {
        let typed = &mut self.typed;
        if typed.definitions[header.method.index()].is_some() {
            return;
        }
        let types = &mut typed.types;
        for (slot, parameter) in header.parameters.into_iter().enumerate() {
            types
                .parameter_origins
                .insert(parameter, (header.method, slot as u32));
        }
        let [subject, operand] = header
            .parameters
            .map(|def| types.parameter(def, true, false, false));
        let receiver = types.intern(Shape::Reference(
            true,
            Region::Bound { depth: 0, index: 0 },
            subject,
        ));
        let parameters = types.lists.intern(&[receiver, operand]);
        let signature = types.intern(Shape::Function {
            binders: 1,
            parameters,
            result: store::UNIT,
            unsafe_: false,
            abi: store::Abi::Rust,
            variadic: false,
        });
        let item = types.intern(Shape::Item(
            header.method,
            signature,
            List::EMPTY,
            List::EMPTY,
        ));
        typed.definitions[header.method.index()] = Some(item);
        typed.templates.insert(
            header.method,
            instances::Template::new(header.parameters.into_iter()),
        );
    }
}
