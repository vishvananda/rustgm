//! Version thirteen's assembly columns are exact before any proof: dense
//! ordinals, partitioned ranges, inputs equal to the value's arguments,
//! well-formed placeholders and the initial assembly profile, whose comment
//! check comes last. The consumer still re-proves Copy inputs, CPU features
//! and lowering over its own body.
use super::{Context, DomainIndex, Work, g, s};
use crate::support::{crates::Scalar, initial_assembly as profile};

impl DomainIndex<'_, '_> {
    /// `unsafe_` is the defining header's own unsafety, the only context a
    /// recorded `UnsafeFunction` may name.
    pub(in super::super) fn assembly(
        &mut self,
        context: Context,
        original: &s::Original,
        unsafe_: bool,
        has_exceptional: bool,
        work: &mut Work,
    ) -> Result<(), &'static str> {
        let count = ordinals(original, work)?;
        let Some(rows) = original.assembly.as_deref() else {
            return if count == 0 {
                Ok(())
            } else {
                Err("source assembly column differs from its assembly values")
            };
        };
        if count == 0 || count != rows.instructions.len() {
            return Err("source assembly column differs from its assembly values");
        }
        if original.context != s::CallContext::Runtime {
            return Err(profile::CONSTANT);
        }
        if !partition(
            rows.instructions.iter().map(|row| row.templates),
            rows.templates.len(),
            work,
        )? {
            return Err("source assembly template ranges do not partition their column");
        }
        if !partition(
            rows.instructions.iter().map(|row| row.operands),
            rows.operands.len(),
            work,
        )? {
            return Err("source assembly operand ranges do not partition their column");
        }
        if !partition(
            rows.templates.iter().map(|row| row.pieces),
            rows.pieces.len(),
            work,
        )? {
            return Err("source assembly piece ranges do not partition their column");
        }
        let mut control_count = 0;
        for instruction in &rows.instructions {
            Self::site(original, instruction.site, work)?;
            instruction_profile(instruction, unsafe_, self.declaration_policies)?;
            let operands = instruction.operands.slice(&rows.operands)?;
            if self.declaration_policies {
                instruction_effects(instruction.options, operands)?;
            }
            control_count += usize::from(
                instruction.options & (profile::NORETURN | profile::MAY_UNWIND) != 0
                    || has_labels(operands),
            );
            self.assembly_types(context, operands, work)?;
            placeholders(rows, instruction, self.declaration_policies, work)?;
        }
        for value in &original.values {
            if let s::ValueKind::Assembly {
                instruction,
                arguments,
            } = value.kind
            {
                let row = &rows.instructions[instruction as usize];
                let operands = row.operands.slice(&rows.operands)?;
                let (result, diagnostic) = if has_labels(operands) {
                    (Scalar::U32, "source assembly label selector is not u32")
                } else {
                    (Scalar::Unit, "source assembly value is not a unit effect")
                };
                if self.headers.rows().types.get(value.ty.0 as usize)
                    != Some(&s::Type::Scalar(result))
                {
                    return Err(diagnostic);
                }
                self.inputs(original, operands, arguments, work)?;
            }
        }
        self.outputs(original, rows, work)?;
        if control_count != 0 || has_exceptional {
            control_positions(original, rows, control_count, work)?;
        }
        if !self.declaration_policies {
            for instruction in &rows.instructions {
                comments(rows, instruction, work)?;
            }
        }
        Ok(())
    }
    fn assembly_types(
        &mut self,
        context: Context,
        operands: &[s::AssemblyOperand],
        work: &mut Work,
    ) -> Result<(), &'static str> {
        for operand in operands {
            match operand.ty {
                Some(ty)
                    if !operand.untyped_output() && operand.class != s::AssemblyClass::Label =>
                {
                    self.types.root(self.headers, context, ty, work)?;
                }
                None if self.declaration_policies && operand.untyped_label() => {}
                None if self.declaration_policies && operand.untyped_output() => {
                    match operand.class {
                        s::AssemblyClass::General
                        | s::AssemblyClass::Byte
                        | s::AssemblyClass::Abcd
                        | s::AssemblyClass::Kreg
                        | s::AssemblyClass::X87(0..=7)
                        | s::AssemblyClass::Mmx(0..=7)
                        | s::AssemblyClass::Tile(0..=7) => {}
                        s::AssemblyClass::Explicit { base, bytes, xmm } => {
                            profile::fixed_register(base, bytes, xmm)?;
                        }
                        s::AssemblyClass::ExplicitMask(number) => {
                            profile::fixed_mask(number, false)?;
                        }
                        _ => return Err(profile::OUTPUT),
                    }
                }
                _ => return Err("source assembly operand has an invalid type for its destination"),
            }
        }
        Ok(())
    }
    /// Each operand is an input whose value is the next argument and whose
    /// type is that value's, in the profile's class.
    fn inputs(
        &self,
        original: &s::Original,
        operands: &[s::AssemblyOperand],
        arguments: g::Range,
        work: &mut Work,
    ) -> Result<(), &'static str> {
        let arguments = arguments.slice(&original.arguments)?;
        let mut inputs = arguments.iter();
        let mut aliases = RegisterAliases::default();
        for operand in operands {
            work.charge(1)?;
            if operand.output.writes() && !self.declaration_policies {
                return Err(profile::OUTPUT);
            }
            if operand.input.is_none()
                && !operand.output.writes()
                && !matches!(
                    operand.class,
                    s::AssemblyClass::StaticSymbol(_) | s::AssemblyClass::Label
                )
            {
                return Err("source assembly operand has neither input nor output");
            }
            if let Some(input) = operand.input {
                if inputs.next() != Some(&input) {
                    return Err("assembly input order differs from retained operands");
                }
                let value = original
                    .values
                    .get(input as usize)
                    .ok_or("assembly input type differs from retained operand")?;
                if Some(value.ty) != operand.ty {
                    return Err("assembly input type differs from retained operand");
                }
                if operand.class == s::AssemblyClass::Immediate
                    && !matches!(
                        value.kind,
                        s::ValueKind::Scalar(_) | s::ValueKind::InlineConstant(_)
                    )
                {
                    return Err(
                        "source assembly const operand requires an actual integer constant",
                    );
                }
                if operand.class == s::AssemblyClass::FunctionSymbol
                    && !matches!(value.kind, s::ValueKind::Function(_))
                {
                    return Err("source assembly sym operand requires its actual function item");
                }
            }
            if operand.late && !operand.output.writes() {
                return Err("source assembly input cannot be late");
            }
            if let Some(ty) = operand.ty {
                self.class(operand, ty, work)?;
            }
            fixed_alias(operand, &mut aliases)?;
        }
        if inputs.next().is_some() {
            return Err("assembly input order differs from retained operands");
        }
        Ok(())
    }
    fn outputs(
        &self,
        original: &s::Original,
        rows: &s::Assembly,
        work: &mut Work,
    ) -> Result<(), &'static str> {
        // The legacy vocabulary and input-only pass already exclude output nodes.
        if !self.declaration_policies {
            return Ok(());
        }
        let mut stores = crate::support::hash::HashMap::default();
        for statement in &original.statements {
            work.charge(1)?;
            if let s::Action::Store { place, value } = statement.action
                && matches!(
                    original.values.get(value as usize).map(|value| value.kind),
                    Some(s::ValueKind::AssemblyOutput { .. })
                )
                && stores.insert(value, place).is_some()
            {
                return Err("source assembly output has repeated stores");
            }
        }
        let mut outputs = vec![false; rows.operands.len()];
        for (index, value) in original.values.iter().enumerate() {
            let s::ValueKind::AssemblyOutput { effect, operand } = value.kind else {
                continue;
            };
            work.charge(1)?;
            let Some(s::Value {
                kind: s::ValueKind::Assembly { instruction, .. },
                ..
            }) = original.values.get(effect as usize)
            else {
                return Err("assembly output names another value kind");
            };
            let range = rows.instructions[*instruction as usize].operands;
            let operands = range.slice(&rows.operands)?;
            let output = operands
                .get(operand as usize)
                .ok_or("assembly output operand is stale")?;
            let place = output
                .output
                .place()
                .ok_or("assembly output has no typed place")?;
            if self.output_type(original, place, work)? != value.ty || effect as usize >= index {
                return Err("assembly output differs from its retained typed place");
            }
            self.check_tied_output(output, value.ty, work)?;
            let emitted = &mut outputs[range.start as usize + operand as usize];
            if *emitted
                || stores
                    .get(&u32::try_from(index).map_err(|_| "source value overflow")?)
                    .copied()
                    != Some(place)
            {
                return Err("source assembly output differs from its ordered store");
            }
            *emitted = true;
        }
        if outputs
            .iter()
            .zip(&rows.operands)
            .any(|(&emitted, operand)| emitted != operand.output.place().is_some())
        {
            return Err("source assembly output column differs from its output values");
        }
        Ok(())
    }

    fn output_type(
        &self,
        original: &s::Original,
        place: s::Place,
        work: &mut Work,
    ) -> Result<g::TypeRef, &'static str> {
        work.charge(1)?;
        match place {
            s::Place::Local(id) => original.locals.get(id as usize).map(|row| row.ty),
            s::Place::Projection(id) => original.projections.get(id as usize).map(|row| row.ty),
            s::Place::Temporary(id) => original.values.get(id as usize).map(|row| row.ty),
            s::Place::Static(id) => return Ok(self.headers.static_header(id, work)?.ty),
        }
        .ok_or("source assembly output place is unknown")
    }

    fn check_tied_output(
        &self,
        operand: &s::AssemblyOperand,
        output: g::TypeRef,
        work: &mut Work,
    ) -> Result<(), &'static str> {
        if operand.ty == Some(output) {
            return Ok(());
        }
        if operand.input.is_none() {
            return Err("assembly output type differs from retained place");
        }
        let types = &self.headers.rows().types;
        let width = |reference: g::TypeRef| match types.get(reference.0 as usize) {
            Some(s::Type::Scalar(scalar)) if scalar.is_integer() => Some(scalar.bit_width()),
            ty if pointer_word(types, ty) => Some(64),
            _ => None,
        };
        if operand
            .ty
            .and_then(width)
            .is_none_or(|bits| width(output) != Some(bits))
        {
            return Err(profile::TIED_TYPE);
        }
        self.class(operand, output, work)
    }
    /// A `reg` input is a raw pointer to a sized pointee; an `xmm_reg` input
    /// is a nominal the consumer's lowering proves a 128-bit vector.
    fn class(
        &self,
        operand: &s::AssemblyOperand,
        operand_type: g::TypeRef,
        work: &mut Work,
    ) -> Result<(), &'static str> {
        let types = &self.headers.rows().types;
        let ty = |reference: g::TypeRef| types.get(reference.0 as usize);
        match operand.class {
            s::AssemblyClass::Immediate
            | s::AssemblyClass::FunctionSymbol
            | s::AssemblyClass::StaticSymbol(_) => {
                self.nonregister_class(operand, ty(operand_type), work)
            }
            s::AssemblyClass::General => match ty(operand_type) {
                ty if self.declaration_policies && gpr_payload(types, ty) => Ok(()),
                Some(s::Type::RawPointer { pointee, .. })
                    if !matches!(ty(*pointee), Some(s::Type::Slice(_) | s::Type::Str) | None) =>
                {
                    if operand.output.place().is_some() {
                        Err(profile::OUTPUT)
                    } else {
                        Ok(())
                    }
                }
                _ => Err(profile::GENERAL),
            },
            s::AssemblyClass::Vector => {
                let payload = ty(operand_type);
                if self.declaration_policies && vector_payload(types, payload)
                    || !operand.output.writes() && matches!(payload, Some(s::Type::Nominal { .. }))
                {
                    Ok(())
                } else {
                    Err(profile::XMM)
                }
            }
            s::AssemblyClass::Ymm | s::AssemblyClass::Zmm => {
                let form = if operand.class == s::AssemblyClass::Ymm {
                    profile::YMM
                } else {
                    profile::ZMM
                };
                if self.declaration_policies && vector_payload(types, ty(operand_type)) {
                    Ok(())
                } else {
                    Err(form)
                }
            }
            s::AssemblyClass::Kreg | s::AssemblyClass::ExplicitMask(_) => {
                if !self.declaration_policies {
                    return Err(profile::KREG);
                }
                if let s::AssemblyClass::ExplicitMask(number) = operand.class {
                    profile::fixed_mask(number, true)?;
                }
                match ty(operand_type) {
                    Some(s::Type::Scalar(
                        Scalar::I8
                        | Scalar::U8
                        | Scalar::I16
                        | Scalar::U16
                        | Scalar::I32
                        | Scalar::U32
                        | Scalar::I64
                        | Scalar::U64
                        | Scalar::Isize
                        | Scalar::Usize,
                    )) => Ok(()),
                    _ => Err(profile::KREG),
                }
            }
            s::AssemblyClass::Abcd => {
                if self.declaration_policies && gpr_payload(types, ty(operand_type)) {
                    Ok(())
                } else {
                    Err(profile::ABCD)
                }
            }
            s::AssemblyClass::Byte => {
                if self.declaration_policies
                    && matches!(
                        ty(operand_type),
                        Some(s::Type::Scalar(Scalar::I8 | Scalar::U8))
                    )
                {
                    Ok(())
                } else {
                    Err(profile::BYTE)
                }
            }
            s::AssemblyClass::Explicit { base, bytes, xmm } => {
                if !self.declaration_policies {
                    return Err(profile::EXPLICIT);
                }
                fixed_type(types, base, bytes, xmm, ty(operand_type))
            }
            s::AssemblyClass::X87(_) | s::AssemblyClass::Mmx(_) | s::AssemblyClass::Tile(_) => {
                Err("source clobber-only register requires a discarded output")
            }
            s::AssemblyClass::Label => Err("source assembly label operand carries a value"),
        }
    }
    fn nonregister_class(
        &self,
        operand: &s::AssemblyOperand,
        ty: Option<&s::Type>,
        work: &mut Work,
    ) -> Result<(), &'static str> {
        let has_output = operand.output.writes();
        match operand.class {
            s::AssemblyClass::Immediate
                if !has_output
                    && matches!(ty, Some(s::Type::Scalar(scalar)) if scalar.is_integer()) =>
            {
                Ok(())
            }
            s::AssemblyClass::Immediate => {
                Err("source assembly const operand requires an actual integer constant")
            }
            s::AssemblyClass::FunctionSymbol
                if !has_output
                    && operand.input.is_some()
                    && matches!(ty, Some(s::Type::FunctionItem(_))) =>
            {
                Ok(())
            }
            s::AssemblyClass::StaticSymbol(declaration)
                if !has_output
                    && operand.input.is_none()
                    && Some(self.headers.static_header(declaration, work)?.ty) == operand.ty =>
            {
                Ok(())
            }
            _ => Err("source assembly sym operand changed its actual symbol identity or type"),
        }
    }
}
fn pointer_word(types: &[s::Type], ty: Option<&s::Type>) -> bool {
    match ty {
        Some(s::Type::RawPointer { pointee, .. }) => !matches!(
            types.get(pointee.0 as usize),
            Some(s::Type::Slice(_) | s::Type::Str | s::Type::Dynamic(_)) | None
        ),
        Some(s::Type::Function(_)) => true,
        _ => false,
    }
}
fn word_width(types: &[s::Type], ty: Option<&s::Type>) -> Option<u32> {
    match ty {
        Some(s::Type::Scalar(scalar))
            if scalar.is_integer() || matches!(scalar, Scalar::F32 | Scalar::F64) =>
        {
            Some(scalar.bit_width() / 8)
        }
        _ if pointer_word(types, ty) => Some(8),
        _ => None,
    }
}
fn gpr_payload(types: &[s::Type], ty: Option<&s::Type>) -> bool {
    matches!(word_width(types, ty), Some(2 | 4 | 8))
}
fn vector_payload(types: &[s::Type], ty: Option<&s::Type>) -> bool {
    matches!(word_width(types, ty), Some(4 | 8)) || matches!(ty, Some(s::Type::Nominal { .. }))
}
fn fixed_type(
    types: &[s::Type],
    base: u8,
    bytes: u8,
    xmm: bool,
    ty: Option<&s::Type>,
) -> Result<(), &'static str> {
    profile::fixed_register(base, bytes, xmm)?;
    if xmm {
        return if vector_payload(types, ty) {
            Ok(())
        } else {
            Err("source assembly fixed vector operand has an incompatible payload type")
        };
    }
    if word_width(types, ty) == Some(u32::from(bytes)) {
        Ok(())
    } else {
        Err(profile::FIXED_TYPE)
    }
}
fn has_labels(operands: &[s::AssemblyOperand]) -> bool {
    operands
        .iter()
        .any(|operand| operand.class == s::AssemblyClass::Label)
}

fn instruction_effects(options: u16, operands: &[s::AssemblyOperand]) -> Result<(), &'static str> {
    if options & profile::MAY_UNWIND != 0 && has_labels(operands) {
        return Err("source unwinding assembly cannot use labels");
    }
    if options & profile::CLOBBER_ABIS != 0
        && operands
            .iter()
            .any(|operand| operand.output.writes() && !operand.class.is_fixed())
    {
        return Err("clobber_abi requires explicit register outputs");
    }
    profile::effects(
        options,
        operands
            .iter()
            .any(|operand| operand.output.place().is_some()),
    )?;
    if options & profile::NORETURN != 0 && operands.iter().any(|operand| operand.output.writes()) {
        return Err("noreturn assembly cannot have outputs");
    }
    Ok(())
}

/// Each control effect owns one evaluation and the actual successor dispatch.
fn control_positions(
    original: &s::Original,
    rows: &s::Assembly,
    mut remaining: usize,
    work: &mut Work,
) -> Result<(), &'static str> {
    work.charge(rows.instructions.len())?;
    let mut reached = vec![false; rows.instructions.len()];
    for block in &original.blocks {
        let statements = block.statements.slice(&original.statements)?;
        work.charge(statements.len().saturating_add(1))?;
        if matches!(block.terminator, g::Terminator::Unwind { .. }) {
            unwind_evaluation(
                original,
                rows,
                block,
                statements.last().map(|row| row.action),
            )?;
        }
        for (offset, statement) in statements.iter().enumerate() {
            let s::Action::Evaluate(id) = statement.action else {
                continue;
            };
            let Some(s::ValueKind::Assembly { instruction, .. }) =
                original.values.get(id as usize).map(|value| value.kind)
            else {
                continue;
            };
            let index = instruction as usize;
            let row = &rows.instructions[index];
            let operands = row.operands.slice(&rows.operands)?;
            let diverges = row.options & profile::NORETURN != 0;
            if row.options & profile::MAY_UNWIND != 0 {
                if reached[index]
                    || offset + 1 != statements.len()
                    || !matches!(block.terminator, g::Terminator::Unwind { .. })
                {
                    return Err("source unwinding assembly does not own its cleanup edge");
                }
            } else if has_labels(operands) {
                if reached[index] {
                    return Err("source assembly label dispatch repeats its evaluation");
                }
                label_dispatch(original, operands, block, id, diverges, work)?;
            } else if !diverges {
                continue;
            } else if reached[index]
                || offset + 1 != statements.len()
                || block.terminator != g::Terminator::Unreachable
            {
                return Err("source noreturn assembly does not end its block");
            }
            reached[index] = true;
            remaining -= 1;
        }
    }
    if remaining != 0 {
        return Err("source assembly control effect has no evaluation");
    }
    Ok(())
}

fn unwind_evaluation(
    original: &s::Original,
    rows: &s::Assembly,
    block: &g::Block,
    action: Option<s::Action>,
) -> Result<(), &'static str> {
    const EDGE: &str = "source cleanup edge has no matching unwinding assembly";
    let Some(s::Action::Evaluate(id)) = action else {
        return Err(EDGE);
    };
    let Some(s::ValueKind::Assembly { instruction, .. }) =
        original.values.get(id as usize).map(|value| value.kind)
    else {
        return Err(EDGE);
    };
    let g::Terminator::Unwind { normal, .. } = block.terminator else {
        return Err(EDGE);
    };
    let options = rows.instructions[instruction as usize].options;
    if options & profile::MAY_UNWIND == 0 {
        return Err(EDGE);
    }
    if options & profile::NORETURN != 0 {
        let fallthrough = &original.blocks[normal as usize];
        if fallthrough.terminator != g::Terminator::Unreachable
            || fallthrough.statements.start != fallthrough.statements.end
        {
            return Err("source unwinding noreturn assembly has reachable fallthrough");
        }
    }
    Ok(())
}

fn label_dispatch<'a>(
    original: &'a s::Original,
    operands: &[s::AssemblyOperand],
    mut block: &'a g::Block,
    selector: u32,
    diverges: bool,
    work: &mut Work,
) -> Result<(), &'static str> {
    const EDGE: &str = "source assembly label has no matching control edge";
    work.charge(operands.len())?;
    let value = |index: u32| original.values.get(index as usize).map(|value| value.kind);
    for (ordinal, operand) in operands.iter().enumerate() {
        if operand.class != s::AssemblyClass::Label {
            continue;
        }
        let g::Terminator::Branch { condition, yes, no } = block.terminator else {
            return Err(EDGE);
        };
        let tag = u32::try_from(ordinal + 1).map_err(|_| EDGE)?;
        let bits = u128::from(tag).to_le_bytes();
        if yes == no
            || !matches!(
                value(condition),
                Some(s::ValueKind::Binary {
                    operator: s::BinaryOperator::Equal, operands: s::OperandForm::Neither,
                    left, right
                }) if left == selector && value(right) == Some(s::ValueKind::Scalar(bits))
            )
        {
            return Err(EDGE);
        }
        block = original.blocks.get(no as usize).ok_or(EDGE)?;
    }
    if diverges && block.terminator == g::Terminator::Unreachable
        || !diverges && matches!(block.terminator, g::Terminator::Jump(_))
    {
        Ok(())
    } else {
        Err("source assembly label dispatch changed its fallthrough")
    }
}
/// Assembly ordinals follow value order densely; returns their count.
fn ordinals(original: &s::Original, work: &mut Work) -> Result<usize, &'static str> {
    let mut next = 0_u32;
    for value in &original.values {
        work.charge(1)?;
        if let s::ValueKind::Assembly { instruction, .. } = value.kind {
            if instruction != next {
                return Err("source assembly ordinal leaves its value order");
            }
            next = next.saturating_add(1);
        }
    }
    Ok(next as usize)
}
/// Whether the ranges are contiguous, in order, from zero to the column's end.
fn partition(
    ranges: impl Iterator<Item = g::Range>,
    length: usize,
    work: &mut Work,
) -> Result<bool, &'static str> {
    let mut next = 0_u32;
    for range in ranges {
        work.charge(1)?;
        if range.start != next || range.end < range.start {
            return Ok(false);
        }
        next = range.end;
    }
    Ok(next as usize == length)
}
/// The instruction's own options and safety, in the profile's order.
fn instruction_profile(
    row: &s::AssemblyInstruction,
    unsafe_: bool,
    flags: bool,
) -> Result<(), &'static str> {
    profile::source_options(row.options, flags)?;
    match row.safety {
        s::CallSafety::Safe => Err("source inline assembly has no unsafe context"),
        s::CallSafety::ExplicitUnsafeBlock => Ok(()),
        s::CallSafety::UnsafeFunction if unsafe_ => Ok(()),
        s::CallSafety::UnsafeFunction => {
            Err("source inline assembly has no matching unsafe context")
        }
    }
}
/// Pieces are sorted, disjoint `{...}` spans on character boundaries of their
/// template, each naming an operand with its exact admitted register view.
fn placeholders(
    rows: &s::Assembly,
    instruction: &s::AssemblyInstruction,
    extended: bool,
    work: &mut Work,
) -> Result<(), &'static str> {
    const MALFORMED: &str = "source assembly placeholder is malformed";
    let operands = instruction.operands.slice(&rows.operands)?;
    for template in instruction.templates.slice(&rows.templates)? {
        let mut next = 0_usize;
        let pieces = template.pieces.slice(&rows.pieces)?;
        if instruction.options & profile::RAW != 0 && !pieces.is_empty() {
            return Err("source raw assembly template has parsed placeholders");
        }
        for piece in pieces {
            work.charge(1)?;
            let (start, end) = (piece.start as usize, piece.end as usize);
            let text = template.text.get(start..end).ok_or(MALFORMED)?;
            if start < next || !text.starts_with('{') || !text.ends_with('}') || text.len() < 2 {
                return Err(MALFORMED);
            }
            let operand = operands.get(piece.operand as usize).ok_or(MALFORMED)?;
            if operand.class.is_fixed() {
                return Err("source assembly explicit register is named by a placeholder");
            }
            if piece.modifier != 0 && !(extended && assembly_view(operand.class, piece.modifier)) {
                return Err(profile::MODIFIER);
            }
            let written = text[1..text.len() - 1]
                .rsplit_once(':')
                .map(|(_, suffix)| suffix.trim().as_bytes());
            let expected = (piece.modifier != 0).then_some(std::slice::from_ref(&piece.modifier));
            if written != expected {
                return Err(MALFORMED);
            }
            next = end;
        }
    }
    Ok(())
}
fn assembly_view(class: s::AssemblyClass, modifier: u8) -> bool {
    match class {
        s::AssemblyClass::General => profile::GPR_VIEWS.contains(&modifier),
        s::AssemblyClass::Abcd => profile::ABCD_VIEWS.contains(&modifier),
        s::AssemblyClass::Vector | s::AssemblyClass::Ymm | s::AssemblyClass::Zmm => {
            profile::VECTOR_VIEWS.contains(&modifier)
        }
        _ => false,
    }
}
/// Comments other than `#`, over the instruction's checked templates in
/// order, one step per template byte.
fn comments(
    rows: &s::Assembly,
    instruction: &s::AssemblyInstruction,
    work: &mut Work,
) -> Result<(), &'static str> {
    let mut comments = profile::Comments::default();
    for template in instruction.templates.slice(&rows.templates)? {
        work.charge(template.text.len())?;
        let spans = template
            .pieces
            .slice(&rows.pieces)?
            .iter()
            .map(|piece| (piece.start, piece.end));
        comments.template(&template.text, spans)?;
    }
    Ok(())
}

#[derive(Default)]
struct RegisterAliases {
    general: [u8; 16],
    vectors: [u8; 32],
    masks: [u8; 8],
    x87: [u8; 8],
    mmx: [u8; 8],
    tile: [u8; 8],
}

/// Check physical aliases once, including a late output's allowed input overlap.
fn fixed_alias(
    operand: &s::AssemblyOperand,
    aliases: &mut RegisterAliases,
) -> Result<(), &'static str> {
    // The class check admitted the base in its own bank.
    let previous = match operand.class {
        s::AssemblyClass::Explicit {
            base, xmm: false, ..
        } => &mut aliases.general[base as usize],
        s::AssemblyClass::Explicit {
            base, xmm: true, ..
        } => &mut aliases.vectors[base as usize],
        s::AssemblyClass::ExplicitMask(number) => &mut aliases.masks[number as usize],
        s::AssemblyClass::X87(number) => &mut aliases.x87[number as usize],
        s::AssemblyClass::Mmx(number) => &mut aliases.mmx[number as usize],
        s::AssemblyClass::Tile(number) => &mut aliases.tile[number as usize],
        _ => return Ok(()),
    };
    let reads = operand.input.is_some();
    let writes = operand.output.writes();
    if reads && *previous & (1 | 4) != 0
        || writes && (*previous & 2 != 0 || !operand.late && *previous & 1 != 0)
    {
        return Err("source assembly operands overlap the same explicit register");
    }
    *previous |=
        u8::from(reads) | (u8::from(writes) << 1) | (u8::from(writes && !operand.late) << 2);
    Ok(())
}
