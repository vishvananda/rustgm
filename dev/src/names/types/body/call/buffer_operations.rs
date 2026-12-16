use super::{
    Body, Children, DefId, Literal, MemoryOp, NEVER, Result, Shape, Site, Syntax, Term, TypeId,
    UNIT,
};
use crate::fasthash::HashSet;
use crate::names::types::declarations::generics::Argument;

impl Body<'_, '_> {
    pub(in crate::names::types::body) fn record_zero_binding(
        &mut self,
        binding: DefId,
        pattern: Site,
        initializer: Site,
    ) {
        if self.checker.graph.memory.is_some()
            && !self.checker.graph.source_options.cap_lints
            && !matches!(
                self.checker.syntax(pattern),
                Syntax::Binding { mutable: true, .. }
            )
            && self.checker.attributes.is_some()
            && self.is_written_zero(initializer)
        {
            self.checker
                .attributes
                .as_mut()
                .unwrap()
                .record_zero_binding(binding);
        }
    }

    fn is_written_zero(&self, mut site: Site) -> bool {
        loop {
            site = self.transparent(site);
            match self.checker.syntax(site) {
                Syntax::Cast(operand, _) | Syntax::Block(_, _, Some(operand)) => {
                    site = site.child(operand);
                }
                Syntax::Literal(id) => {
                    return self.checker.literal(site, id, |literal| {
                        matches!(literal, Literal::Integer(value) if value.magnitude() == 0)
                    });
                }
                Syntax::Name | Syntax::Path(..) => {
                    return self
                        .checker
                        .attributes
                        .as_ref()
                        .zip(self.checker.references.get(&site))
                        .is_some_and(|(attributes, &def)| attributes.binding_is_zero(def));
                }
                _ => return false,
            }
        }
    }

    pub(super) fn record_null_arguments(
        &mut self,
        site: Site,
        operation: MemoryOp,
        signature: Term,
        arguments: Children,
    ) {
        if self.checker.graph.source_options.cap_lints || self.checker.attributes.is_none() {
            return;
        }
        let pointers = if operation == MemoryOp::WriteBytes {
            1
        } else {
            2
        };
        for arg in self
            .checker
            .children(site, arguments)
            .filter(|&arg| self.checker.active(arg))
            .take(pointers)
        {
            if self.is_written_zero(arg) {
                self.scratch
                    .null_argument_calls
                    .get_or_insert_with(Box::default)
                    .push((arg, signature));
            }
        }
    }

    pub(in crate::names::types::body) fn finish_null_argument_calls(&mut self) -> Result<()> {
        let Some(mut calls) = self.scratch.null_argument_calls.take() else {
            return Ok(());
        };
        for (arg, signature) in calls.drain(..) {
            let signature = self.finish_term(signature)?;
            let types = &self.checker.typed.types;
            let Shape::Function { parameters, .. } = types.get(signature) else {
                unreachable!()
            };
            let Shape::Pointer(_, element) = types.get(types.lists.get(parameters)[0]) else {
                unreachable!()
            };
            if !self.trivially_byte_aligned_zst(element, arg)?
                && let Some(attributes) = &mut self.checker.attributes
            {
                attributes.invalid_null_argument(self.checker.graph, arg)?;
            }
        }
        self.scratch.null_argument_calls = Some(calls);
        Ok(())
    }

    fn trivially_byte_aligned_zst(&mut self, mut ty: TypeId, site: Site) -> Result<bool> {
        let mut pending = Vec::new();
        let mut checked = HashSet::default();
        loop {
            match self.checker.typed.types.get(ty) {
                _ if ty == UNIT || ty == NEVER => {}
                Shape::Array(element, _) => {
                    // This lint only proves an array zero-sized from the element type.
                    ty = element;
                    continue;
                }
                Shape::Tuple(fields) => {
                    if checked.insert(ty) {
                        pending.extend_from_slice(self.checker.typed.types.lists.get(fields));
                    }
                }
                Shape::Aggregate(_, id, _, arguments) => {
                    if checked.insert(ty) {
                        let typed = &self.checker.typed;
                        let nominal = &typed.aggregates.nominals[id as usize];
                        if nominal.repr.align > 1
                            || nominal.variants.len() > 1
                            || (nominal.is_enum
                                && (nominal.repr.integer.is_some() || nominal.repr.c))
                            || typed.types.arguments.get(arguments).iter().any(
                                |arg| matches!(arg, Argument::Const(value) if !value.is_closed()),
                            )
                        {
                            return Ok(false);
                        }
                        let fields = self
                            .checker
                            .typed
                            .aggregates
                            .variants(id)
                            .first()
                            .map(|variant| variant.fields.clone());
                        if let Some(fields) = fields.filter(|fields| !fields.is_empty()) {
                            self.checker.prepare_const_value_fields(ty)?;
                            for field in fields {
                                let field = self
                                    .checker
                                    .resolve_applied_field(site, ty, field)?
                                    .unwrap_or_else(|| {
                                        self.checker.typed.aggregates.field_type(ty, field)
                                    });
                                pending.push(field);
                            }
                        }
                    }
                }
                _ => return Ok(false),
            }
            let Some(next) = pending.pop() else {
                return Ok(true);
            };
            ty = next;
        }
    }
}
