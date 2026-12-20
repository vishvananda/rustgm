use super::{
    Body, BodyScratch, Checker, Children, Function, IntType, Kind, Missing, Operation, PendingOp,
    Primitive, Result, Shape, Site, Syntax, Term, UNIT, Value, store,
};
use crate::assembly::{AssemblyRegister, template::OperandClass};

impl Checker<'_> {
    pub(super) fn type_global_assembly(
        &mut self,
        function: Function,
        scratch: &mut BodyScratch,
    ) -> Result<()> {
        let module = Body::owner_module(self, function.def);
        let site = function.body;
        let mut body = Body::new(self, scratch, site, module, Some(UNIT.into()), None);
        body.scratch.closure_contract_owner = Some(function.def);
        body.expect(site, UNIT.into(), site, true)?;
        body.finish()?;
        self.prepare_applications()
    }

    pub(super) fn register_global_assembly_bodies(&mut self) {
        if self.graph.global_assembly.is_empty() {
            return;
        }
        let signature = self.typed.types.intern(Shape::Function {
            binders: 0,
            parameters: store::List::EMPTY,
            result: UNIT,
            unsafe_: false,
            abi: store::Abi::Rust,
            variadic: false,
        });
        self.typed
            .functions
            .extend(
                self.graph
                    .global_assembly
                    .iter()
                    .map(|&(def, site)| Function {
                        hints: crate::names::types::store::CodegenHints::default(),
                        def,
                        source: site,
                        signature,
                        body: site,
                        parameters: (0, 0),
                        facts: 0,
                    }),
            );
    }
}

impl Body<'_, '_> {
    pub(super) fn inline_assembly_inputs(
        &mut self,
        site: Site,
        template: u32,
        inputs: Children,
        reachable: bool,
    ) -> Result<(Value, Vec<Term>)> {
        self.check_assembly_runtime(site)?;
        self.assembly_inputs(site, template, inputs, reachable)
    }

    pub(super) fn assembly_inputs(
        &mut self,
        site: Site,
        template: u32,
        inputs: Children,
        reachable: bool,
    ) -> Result<(Value, Vec<Term>)> {
        let spec = self
            .checker
            .typed
            .inline_assembly
            .get(template as usize)
            .ok_or(Missing("inline assembly"))?
            .clone();
        self.checker.typed.body_features.requires_unwind |= spec.may_unwind();
        let arena = &self.checker.graph.modules.file(site.file).arena;
        let mut expressions = arena.children(inputs);
        let mut types = if spec.outputs == 0 {
            Vec::new()
        } else {
            Vec::with_capacity(usize::from(spec.inputs))
        };
        let mut diverges = false;
        for operand in &spec.operands {
            let feature = match operand.class {
                OperandClass::Register(AssemblyRegister::Ymm) => Some("avx"),
                OperandClass::Register(AssemblyRegister::Zmm | AssemblyRegister::Mask) => {
                    Some("avx512f")
                }
                class => class
                    .explicit()
                    .and_then(crate::assembly::ExplicitRegister::required_feature),
            };
            if let Some(feature) = feature
                && !(operand.discard && !operand.input && operand.class.explicit().is_some())
            {
                self.check_assembly_feature(site, feature)?;
            }
            if !operand.input {
                continue;
            }
            let input = site.child(expressions.next().ok_or(Missing("expression"))?);
            let reachable = reachable && !diverges;
            let value = if operand.class == OperandClass::Symbol {
                self.inline_assembly_symbol(input, reachable)?
            } else {
                self.expression(input, None, reachable)?
            };
            diverges |= value.diverges;
            if !self.is_never(value.term) {
                self.scratch.operations.push((
                    input,
                    PendingOp::InlineOperand(operand.class, value.term, None),
                ));
            }
            if spec.outputs != 0 {
                types.push(value.term);
            }
        }
        let value = if spec.diverges() {
            Value::never()
        } else {
            let mut value = Value::new(UNIT);
            value.diverges = diverges;
            value
        };
        Ok((value, types))
    }

    fn inline_assembly_symbol(&mut self, input: Site, reachable: bool) -> Result<Value> {
        if !matches!(
            self.checker.syntax(input),
            Syntax::Name | Syntax::Path(..) | Syntax::Applied(..) | Syntax::Qualified(..)
        ) {
            return Err(self
                .checker
                .error(input, "assembly sym requires a function or static path"));
        }
        let previous = self.raw_address_direct.replace(input);
        let value = self.expression_in_context(input, None, reachable, true);
        self.raw_address_direct = previous;
        let value = value?;
        let def = if let Some(Shape::Item(def, ..)) = self.shape(value.term).1
            && self.checker.graph.def(def).kind == Kind::Function
        {
            self.require_reifiable(def, input)?;
            if reachable {
                self.record_callable(input, value.term);
            }
            def
        } else if let Some(&def) = self.checker.references.get(&input)
            && self.checker.graph.def(def).kind == Kind::Static
        {
            def
        } else {
            return Err(self
                .checker
                .error(input, "assembly sym requires a function or static"));
        };
        self.scratch
            .operations
            .push((input, PendingOp::Known(Operation::AssemblySymbol(def))));
        Ok(value)
    }

    pub(super) fn inline_assembly_outputs(
        &mut self,
        packet: Site,
        (template, inputs): (u32, Children),
        (site, writes): (Site, Children),
        reachable: bool,
    ) -> Result<Value> {
        let (packet_value, types) =
            self.inline_assembly_inputs(packet, template, inputs, reachable)?;
        let spec = self
            .checker
            .typed
            .inline_assembly
            .get(template as usize)
            .ok_or(Missing("inline assembly"))?
            .clone();
        let mut types = types.into_iter();
        let labelled = spec.labels != 0;
        let mut output_types =
            Vec::with_capacity(usize::from(spec.outputs) + usize::from(labelled));
        let arena = &self.checker.graph.modules.file(site.file).arena;
        let mut writes = arena.children(writes);
        let mut diverges = packet_value.diverges;
        let operands = if spec.outputs == 0 {
            &[]
        } else {
            &*spec.operands
        };
        for operand in operands {
            let input = operand
                .input
                .then(|| types.next().ok_or(Missing("assembly input type")))
                .transpose()?;
            if !operand.output || operand.discard {
                continue;
            }
            let write = site.child(writes.next().ok_or(Missing("recorded write"))?);
            let Syntax::AssemblyAssignment(_, result) = self.checker.syntax(write) else {
                unreachable!();
            };
            let result = write.child(result);
            let start = self.scratch.nodes.len();
            let assignment = self.expression(write, Some(UNIT.into()), reachable && !diverges)?;
            diverges |= assignment.diverges;
            let output = self.scratch.nodes[start..]
                .iter()
                .rev()
                .find_map(|&(node, ty)| (node == result).then_some(ty))
                .ok_or_else(|| {
                    self.checker
                        .error(write, "assembly output requires a typed place")
                })?;
            let input = input.filter(|&ty| !self.is_never(ty));
            self.scratch.operations.push((
                result,
                PendingOp::InlineOperand(
                    operand.class,
                    input.unwrap_or(output),
                    input.map(|_| output),
                ),
            ));
            output_types.push(output);
        }
        let tag = Primitive::Integer(IntType::U32).ty();
        if labelled {
            output_types.push(tag.into());
        }
        let tuple = self.scratch.terms.structure(
            &mut self.checker.typed.types,
            Shape::Tuple(store::List::EMPTY),
            &output_types,
        );
        self.record(packet, tuple, None, None);
        let mut result = Value::new(if labelled { tag } else { UNIT });
        result.diverges = diverges;
        Ok(result)
    }
}
