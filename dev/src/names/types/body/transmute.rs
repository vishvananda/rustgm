use super::{Body, DefId, Primitive, Result, Shape, Site};

impl Body<'_, '_> {
    pub(super) fn finish_transmute_calls(&mut self) -> Result<()> {
        for index in 0..self.scratch.transmute_calls.len() {
            let (site, signature) = self.scratch.transmute_calls[index];
            let signature = self.finish_term(signature)?;
            let types = &self.checker.typed.types;
            let Shape::Function {
                parameters, result, ..
            } = types.get(signature)
            else {
                unreachable!();
            };
            let input = types.lists.get(parameters)[0];
            if (self.execution.const_function || self.associated_initializer())
                && matches!(types.get(input), Shape::Pointer(..))
                && matches!(types.get(result), Shape::Primitive(Primitive::Integer(_)))
                && let Some(attributes) = &mut self.checker.attributes
            {
                attributes.ptr_to_integer_transmute(self.checker.graph, site)?;
            }
            if !self.const_query && input != result {
                self.checker
                    .transmute_uses
                    .get_or_insert_with(Box::default)
                    .record(site, input, result);
            }
        }
        self.scratch.transmute_calls.clear();
        Ok(())
    }

    pub(super) fn require_reifiable(&self, def: DefId, site: Site) -> Result<()> {
        if self
            .checker
            .graph
            .source_intrinsic(def)
            .is_some_and(crate::names::source_bindings::SourceIntrinsic::direct)
            // The standalone pointer methods have an ordinary Rust ABI.
            // Their backing intrinsic itself remains direct-call only.
            && !self.checker.graph.pointer_add.is_some_and(|methods| {
                methods.iter().any(|entry| entry.method == def)
            })
        {
            return Err(self.checker.error(
                site,
                "source intrinsic cannot be coerced or cast to a function pointer",
            ));
        }
        if let Some(crate::names::types::instances::IntrinsicOp::X86(operation)) =
            self.checker.native_target_intrinsic(def)
            && operation.instruction().has_immediate()
        {
            return Err(self.checker.error(
                site,
                "x86 intrinsic with immediate operands requires a direct call",
            ));
        }
        Ok(())
    }
}
