use super::{
    BinaryOp, Body, Children, Class, IntType, NEVER, NodeId, PendingOp, Primitive, Result, Shape,
    Site, Syntax, Term, TypeId, UNIT, Value, layout, store,
};
use crate::assembly::{
    FloatAssembly, MaskedMode, MaskedMove, MemoryAssembly, OperandKind, ScalarAssembly,
    StreamingMove,
};

impl Body<'_, '_> {
    pub(super) fn assembly_expression(
        &mut self,
        syntax: Syntax,
        site: Site,
        hint: Option<Term>,
        reachable: bool,
    ) -> Result<Value> {
        let child = |id| site.child(id);
        Ok(match syntax {
            Syntax::StreamingStore(op, inputs, address_first) => {
                self.streaming_store(site, op, inputs, address_first, reachable)?
            }
            Syntax::StreamingLoad(op, address) => {
                self.streaming_load(site, op, child(address), hint, reachable)?
            }
            Syntax::AssemblyAssignment(place, result) => self.assign(
                site,
                BinaryOp::Assign,
                child(place),
                child(result),
                reachable,
            )?,
            Syntax::InlineAssembly(template, inputs) => {
                self.inline_assembly_inputs(site, template, inputs, reachable)?
                    .0
            }
            Syntax::AssemblyOutputs(packet, writes) => {
                self.assembly_outputs(site, child(packet), writes, reachable)?
            }
            Syntax::AssemblyWord(_, wide) => self.assembly_word(site, hint, wide)?,
            Syntax::CpuId(inputs, _) => {
                self.assembly_packet(site, inputs, IntType::U32, 4, reachable)?
            }
            Syntax::DivideWide(inputs, _) => {
                self.assembly_packet(site, inputs, IntType::U64, 2, reachable)?
            }
            Syntax::MemoryAssembly(op, inputs, order) => {
                self.memory_assembly(site, op, inputs, order, reachable)?
            }
            Syntax::AssemblyPointer(_) => self.assembly_pointer(site, hint)?,
            Syntax::AssemblyRegisterValue(_) => Value::new(hint.ok_or_else(|| {
                self.checker
                    .error(site, "assembly register output requires a typed place")
            })?),
            Syntax::NakedAssembly(template, inputs) => {
                self.check_naked_assembly(site)?;
                self.assembly_inputs(site, template, inputs, reachable)?.0
            }
            Syntax::GlobalAssembly(template, inputs) => {
                self.assembly_inputs(site, template, inputs, reachable)?.0
            }
            Syntax::FloatAssembly(op, inputs, _) => {
                self.float_assembly(site, op, inputs, reachable)?
            }
            Syntax::MaskedAssembly(op, inputs, order) => {
                self.masked_assembly(site, (op, inputs, order), hint, reachable)?
            }
            Syntax::ScalarAssembly(op, inputs, invert) => {
                self.scalar_assembly(site, op, inputs, invert, reachable)?
            }
            _ => {
                return Err(self
                    .checker
                    .error(site, "unsupported expression in scalar profile"));
            }
        })
    }

    pub(super) fn streaming_store(
        &mut self,
        site: Site,
        op: StreamingMove,
        inputs: [NodeId; 2],
        address_first: bool,
        reachable: bool,
    ) -> Result<Value> {
        self.check_assembly_context(site, op)?;
        let mut diverges = false;
        for (index, input) in inputs.into_iter().enumerate() {
            let input = site.child(input);
            let value = self.expression(input, None, reachable && !diverges)?;
            diverges |= value.diverges;
            if self.is_never(value.term) {
                continue;
            }
            if (index == 0) == address_first {
                self.check_assembly_address(input, value.term)?;
            } else {
                self.check_assembly_value(input, value.term, op.describe().operand)?;
            }
        }
        let mut value = Value::new(UNIT);
        value.diverges = diverges;
        Ok(value)
    }

    pub(super) fn streaming_load(
        &mut self,
        site: Site,
        op: StreamingMove,
        address: Site,
        hint: Option<Term>,
        reachable: bool,
    ) -> Result<Value> {
        self.check_assembly_context(site, op)?;
        let value = self.expression(address, None, reachable)?;
        if self.is_never(value.term) {
            return Ok(Value::never());
        }
        self.check_assembly_address(address, value.term)?;
        let ty = hint.unwrap_or_else(|| self.scratch.terms.variable(Class::Any));
        let kind = op.describe().operand;
        let (ty, shape) = self.shape(ty);
        if shape.is_none() {
            self.scratch
                .operations
                .push((site, PendingOp::AssemblyOutput(ty, kind)));
        } else {
            self.check_assembly_value(site, ty, kind)?;
        }
        let mut result = Value::new(ty);
        result.diverges = value.diverges;
        Ok(result)
    }

    fn check_assembly_context(&mut self, site: Site, operation: StreamingMove) -> Result<()> {
        self.check_assembly_runtime(site)?;
        self.check_assembly_feature(site, operation.describe().feature)
    }

    pub(super) fn check_assembly_feature(&self, site: Site, feature: &str) -> Result<()> {
        if !crate::cfg::baseline_target_feature(feature.as_bytes())
            && !self.enabled_target_features().enables(feature)
        {
            return Err(self
                .checker
                .graph
                .type_diagnostic(site, format!("assembly requires target feature {feature}")));
        }
        Ok(())
    }

    pub(super) fn check_assembly_runtime(&mut self, site: Site) -> Result<()> {
        if self.const_query
            || self.execution.const_function
            || self.initializer.is_some()
            || self.const_argument.in_discriminant
        {
            return Err(self
                .checker
                .error(site, "inline assembly cannot appear in constant evaluation"));
        }
        self.require_unsafe(site, "inline assembly requires an unsafe context")
    }

    pub(super) fn assembly_packet<const N: usize>(
        &mut self,
        site: Site,
        inputs: [NodeId; N],
        word: IntType,
        outputs: usize,
        reachable: bool,
    ) -> Result<Value> {
        self.check_assembly_runtime(site)?;
        let mut diverges = false;
        for input in inputs {
            let input = site.child(input);
            let value = self.expression(input, None, reachable && !diverges)?;
            diverges |= value.diverges;
            if !self.is_never(value.term) {
                self.check_assembly_integer(input, value.term, word.width())?;
            }
        }
        let types = &mut self.checker.typed.types;
        let words = types
            .lists
            .intern(&[Primitive::Integer(word).ty(); 4][..outputs]);
        let mut value = Value::new(types.intern(Shape::Tuple(words)));
        value.diverges = diverges;
        Ok(value)
    }

    pub(super) fn memory_assembly(
        &mut self,
        site: Site,
        op: MemoryAssembly,
        inputs: Children,
        order: u16,
        reachable: bool,
    ) -> Result<Value> {
        self.check_assembly_runtime(site)?;
        let graph = self.checker.graph;
        let mut diverges = false;
        let mut pointers = [None; 2];
        for (index, node) in graph
            .modules
            .file(site.file)
            .arena
            .children(inputs)
            .enumerate()
        {
            let input = site.child(node);
            let value = self.expression(input, None, reachable && !diverges)?;
            diverges |= value.diverges;
            if self.is_never(value.term) {
                continue;
            }
            let role = ((order >> (3 * index)) & 7) as usize;
            let bits = op.operands()[role].bits();
            if bits.is_empty() {
                self.check_assembly_address(input, value.term)?;
                pointers[role - 1] = self.scratch.terms.root(value.term).concrete();
            } else if !matches!(self.shape(value.term).1, Some(Shape::Primitive(Primitive::Integer(width))) if bits.contains(&width.width()))
            {
                self.check_assembly_integer(input, value.term, bits[0])?;
            }
        }
        let types = &mut self.checker.typed.types;
        let ty = if op.outputs() == 0 {
            UNIT
        } else {
            let retained = &pointers[usize::from(op.retained() == 2)..][..op.outputs()];
            let mut fields = [UNIT; 2];
            for (field, ty) in fields.iter_mut().zip(retained) {
                *field = ty.unwrap_or_else(|| {
                    types.intern(Shape::Pointer(false, Primitive::Integer(IntType::U8).ty()))
                });
            }
            let fields = types.lists.intern(&fields[..op.outputs()]);
            types.intern(Shape::Tuple(fields))
        };
        let mut value = Value::new(ty);
        value.diverges = diverges;
        Ok(value)
    }

    pub(super) fn check_naked_assembly(&self, site: Site) -> Result<()> {
        if self
            .scratch
            .closure_contract_owner
            .and_then(|def| self.checker.typed.naked_assembly.as_deref()?.get(&def))
            .is_none_or(|&body| body != site)
        {
            return Err(self
                .checker
                .error(site, "naked_asm requires a naked function body"));
        }
        Ok(())
    }

    pub(super) fn assembly_pointer(&mut self, site: Site, hint: Option<Term>) -> Result<Value> {
        let ty = hint.ok_or_else(|| {
            self.checker
                .error(site, "assembly pointer output requires a typed place")
        })?;
        self.check_assembly_address(site, ty)?;
        Ok(Value::new(ty))
    }

    pub(super) fn assembly_outputs(
        &mut self,
        site: Site,
        packet: Site,
        writes: Children,
        reachable: bool,
    ) -> Result<Value> {
        if let Syntax::InlineAssembly(template, inputs) = self.checker.syntax(packet) {
            return self.inline_assembly_outputs(
                packet,
                (template, inputs),
                (site, writes),
                reachable,
            );
        }
        let packet = self.expression(packet, None, reachable)?;
        let mut diverges = packet.diverges;
        let graph = self.checker.graph;
        let arena = &graph.modules.file(site.file).arena;
        for assignment in arena.children(writes) {
            diverges |= self
                .expression(
                    site.child(assignment),
                    Some(UNIT.into()),
                    reachable && !diverges,
                )?
                .diverges;
        }
        let mut value = Value::new(UNIT);
        value.diverges = diverges;
        Ok(value)
    }

    pub(super) fn assembly_word(
        &mut self,
        site: Site,
        hint: Option<Term>,
        wide: bool,
    ) -> Result<Value> {
        let width = if wide { IntType::U64 } else { IntType::U32 };
        let ty = hint
            .map(|hint| self.shape(hint))
            .and_then(|(ty, shape)| shape.map(|_| ty))
            .unwrap_or_else(|| Primitive::Integer(width).ty().into());
        self.check_assembly_integer(site, ty, width.width())?;
        Ok(Value::new(ty))
    }

    pub(super) fn float_assembly(
        &mut self,
        site: Site,
        op: FloatAssembly,
        inputs: [Option<NodeId>; 3],
        reachable: bool,
    ) -> Result<Value> {
        self.check_assembly_runtime(site)?;
        self.check_assembly_feature(site, "sse2")?;
        let ty = Primitive::Float(op.float()).ty();
        let mut diverges = false;
        for input in inputs.into_iter().flatten() {
            let input = site.child(input);
            let value = self.expect(input, ty.into(), input, reachable && !diverges)?;
            diverges |= value.diverges;
        }
        let mut result = Value::new(ty);
        result.diverges = diverges;
        Ok(result)
    }

    pub(super) fn masked_assembly(
        &mut self,
        site: Site,
        (op, inputs, order): (MaskedMove, [Option<NodeId>; 3], u8),
        hint: Option<Term>,
        reachable: bool,
    ) -> Result<Value> {
        self.check_assembly_runtime(site)?;
        let (_, mode, feature) = op.describe();
        self.check_assembly_feature(site, feature)?;
        let mut diverges = false;
        let mut vector = None;
        for (index, input) in inputs.into_iter().flatten().enumerate() {
            let input = site.child(input);
            let value = self.expression(input, None, reachable && !diverges)?;
            diverges |= value.diverges;
            if !self.is_never(value.term) {
                match (order >> (2 * index)) & 3 {
                    0 => self.check_assembly_address(input, value.term)?,
                    1 => self.check_assembly_integer(input, value.term, 8)?,
                    2 => {
                        self.check_assembly_value(input, value.term, OperandKind::Vector16)?;
                        vector = Some(value.term);
                    }
                    _ => unreachable!(),
                }
            }
        }
        let result = if mode == MaskedMode::Store {
            UNIT.into()
        } else {
            let result = hint
                .filter(|&ty| self.shape(ty).1.is_some())
                .or(vector)
                .ok_or_else(|| {
                    self.checker
                        .error(site, "masked assembly output requires a typed place")
                })?;
            self.check_assembly_value(site, result, OperandKind::Vector16)?;
            result
        };
        let mut result = Value::new(result);
        result.diverges = diverges;
        Ok(result)
    }

    pub(super) fn scalar_assembly(
        &mut self,
        site: Site,
        op: ScalarAssembly,
        inputs: [Option<NodeId>; 2],
        invert: bool,
        reachable: bool,
    ) -> Result<Value> {
        self.check_assembly_runtime(site)?;
        let result = match op {
            ScalarAssembly::ReadFlags => Primitive::Integer(IntType::U64).ty(),
            ScalarAssembly::WriteFlags => UNIT,
            ScalarAssembly::Bit(..) => Primitive::Integer(IntType::U8).ty(),
            ScalarAssembly::RegisterBarrier { .. } => {
                return self.register_barrier(site, inputs, reachable);
            }
        };
        let mut diverges = false;
        for (index, input) in inputs.into_iter().flatten().enumerate() {
            let input = site.child(input);
            let value = self.expression(input, None, reachable && !diverges)?;
            diverges |= value.diverges;
            if self.is_never(value.term) {
                continue;
            }
            match op {
                ScalarAssembly::WriteFlags => self.check_assembly_integer(input, value.term, 64)?,
                ScalarAssembly::Bit(..) if (index == 0) != invert => {
                    self.check_assembly_address(input, value.term)?;
                }
                ScalarAssembly::Bit(_, wide) => {
                    self.check_assembly_integer(input, value.term, if wide { 64 } else { 32 })?;
                }
                ScalarAssembly::ReadFlags | ScalarAssembly::RegisterBarrier { .. } => {
                    unreachable!()
                }
            }
        }
        let mut value = Value::new(result);
        value.diverges = diverges;
        Ok(value)
    }

    fn register_barrier(
        &mut self,
        site: Site,
        inputs: [Option<NodeId>; 2],
        reachable: bool,
    ) -> Result<Value> {
        let mut fields = [Term::from(UNIT); 2];
        let mut diverges = false;
        let count = inputs.iter().flatten().count();
        for (field, input) in fields.iter_mut().zip(inputs.into_iter().flatten()) {
            let input = site.child(input);
            let value = self.expression(input, None, reachable && !diverges)?;
            diverges |= value.diverges;
            let (term, _) = self.shape(value.term);
            if term.concrete() == Some(NEVER) {
                continue;
            }
            if let Some(ty) = term.concrete() {
                self.check_general_register(input, ty)?;
            } else {
                self.scratch
                    .operations
                    .push((input, PendingOp::AssemblyRegister(term)));
            }
            *field = term;
        }
        let tuple = self.scratch.terms.structure(
            &mut self.checker.typed.types,
            Shape::Tuple(store::List::EMPTY),
            &fields[..count],
        );
        let mut value = Value::new(tuple);
        value.diverges = diverges;
        Ok(value)
    }

    pub(super) fn check_general_register(&self, site: Site, ty: TypeId) -> Result<()> {
        if self.checker.typed.types.general_register_value(ty) {
            Ok(())
        } else {
            Err(self
                .checker
                .error(site, "invalid value type for general assembly register"))
        }
    }

    fn check_assembly_integer(&mut self, site: Site, term: Term, bits: u32) -> Result<()> {
        let (root, shape) = self.shape(term);
        match shape {
            Some(Shape::Primitive(Primitive::Integer(width))) if width.width() == bits => Ok(()),
            None => {
                let default = match bits {
                    8 => IntType::U8,
                    32 => IntType::I32,
                    64 => IntType::I64,
                    _ => unreachable!(),
                };
                self.unify(root, Primitive::Integer(default).ty().into(), site)
            }
            _ => Err(self.checker.error(
                site,
                "assembly register input must be an integer of the instruction's width",
            )),
        }
    }

    fn check_assembly_address(&mut self, site: Site, term: Term) -> Result<()> {
        let typed = &self.checker.typed;
        if self.scratch.terms.root(term).concrete().is_some_and(|ty| {
            matches!(typed.types.get(ty), Shape::Pointer(_, pointee) if typed.types.sized(pointee))
        }) {
            Ok(())
        } else {
            Err(self.checker.error(site, "assembly address must be a thin raw pointer"))
        }
    }

    pub(super) fn check_assembly_value(
        &mut self,
        site: Site,
        term: Term,
        kind: OperandKind,
    ) -> Result<()> {
        use OperandKind::{Float32, Float64, Int32, Int64, Vector16, Vector32, Vector64};
        let typed = &self.checker.typed;
        let valid = self.scratch.terms.root(term).concrete().is_some_and(|ty| {
            match (kind, typed.types.get(ty)) {
                (Int32 | Int64, Shape::Primitive(store::Primitive::Integer(width))) => width.width() == kind.bytes() * 8,
                (Float32, Shape::Primitive(store::Primitive::Float(crate::literal::number::FloatType::F32)))
                | (Float64, Shape::Primitive(store::Primitive::Float(crate::literal::number::FloatType::F64))) => true,
                (Float32 | Float64 | Vector16 | Vector32 | Vector64, Shape::Aggregate(_, nominal, ..))
                    if typed.aggregates.nominals[nominal as usize].repr.simd =>
                {
                    let bytes = if matches!(kind, Float32 | Float64) { 16 } else { kind.bytes() };
                    matches!(layout::simd::lanes(&typed.types, &typed.aggregates, self.checker.graph, ty, nominal),
                        Ok((Some(width), Some(count))) if width * count == bytes)
                }
                _ => false,
            }
        });
        if valid {
            Ok(())
        } else {
            let message = match kind {
                Vector16 => "streaming store xmm_reg input must be a full-width 128-bit SIMD value",
                Vector32 | Vector64 => {
                    "streaming assembly requires a full-width SIMD value of the register's size"
                }
                Float32 | Float64 => {
                    "streaming assembly requires a float of the instruction's width or a 128-bit SIMD value"
                }
                Int32 | Int64 => {
                    "streaming store reg input must be an integer of the instruction's width"
                }
            };
            Err(self.checker.error(site, message))
        }
    }
}
