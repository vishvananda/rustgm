//! Owned assembly data follows its actual Body through templates and instances.
use super::ir::{BodyOrigin, BodySite, Place, ValueId};
use crate::{
    resolve::model::DefId,
    syntax::{assembly::Register, ast::List},
    types::TypeId,
};
pub(crate) mod profile;
#[derive(Clone)]
pub struct Template {
    pub text: String,
    pub pieces: List,
}
#[derive(Clone, Copy)]
pub struct Piece {
    pub start: u32,
    pub end: u32,
    pub operand: u32,
    pub modifier: u8,
}
#[derive(Clone, Copy)]
pub struct Operand {
    pub(crate) class: OperandClass,
    pub input: Option<ValueId>,
    pub output: Option<Place>,
    /// A write whose result is discarded, distinct from a read-only input.
    pub discarded_output: bool,
    pub ty: Option<TypeId>,
    pub late: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OperandClass {
    Register(Register),
    Immediate,
    FunctionSymbol,
    StaticSymbol(DefId),
    Label,
}
impl Operand {
    pub(crate) fn register_types(&self, body: &super::ir::Body) -> impl Iterator<Item = TypeId> {
        let register = matches!(self.class, OperandClass::Register(_));
        let input = register.then_some(self.ty).flatten();
        let output = self
            .output
            .and_then(|place| body.place_type(place))
            .filter(|&ty| register && Some(ty) != input);
        [input, output].into_iter().flatten()
    }

    pub(crate) fn register(self) -> Result<Register, &'static str> {
        match self.class {
            OperandClass::Register(register) => Ok(register),
            OperandClass::Immediate => Err("assembly const operand is outside this source profile"),
            OperandClass::FunctionSymbol | OperandClass::StaticSymbol(_) => {
                Err("assembly sym operand is outside this source profile")
            }
            OperandClass::Label => Err("assembly label operand is outside this source profile"),
        }
    }
}
/// One invocation. Its site is interpreted only together with the payload's
/// body origin, so local and imported bodies share one representation.
#[derive(Clone)]
pub struct Instruction {
    pub site: BodySite,
    pub templates: List,
    pub operands: List,
    pub options: u16,
}
#[derive(Clone, Default)]
pub struct Payload {
    pub(crate) source: Option<BodyOrigin>,
    pub instructions: Vec<Instruction>,
    pub templates: Vec<Template>,
    pub pieces: Vec<Piece>,
    pub operands: Vec<Operand>,
}
impl Payload {
    pub(crate) fn allocation_bytes(&self) -> usize {
        use crate::support::retained::{sum, vector};
        sum([
            vector(&self.instructions),
            vector(&self.templates),
            vector(&self.pieces),
            vector(&self.operands),
            self.templates
                .iter()
                .map(|t| t.text.capacity())
                .fold(0usize, usize::saturating_add),
        ])
    }
    pub(crate) fn growth_bound(
        &self,
        instructions: usize,
        templates: usize,
        pieces: usize,
        operands: usize,
        bytes: usize,
    ) -> usize {
        fn vector<T>(old: &Vec<T>, more: usize) -> usize {
            if old.len().saturating_add(more) <= old.capacity() {
                0
            } else {
                old.capacity()
                    .saturating_add(old.len().saturating_add(more).saturating_mul(2).max(8))
                    .saturating_mul(size_of::<T>())
            }
        }
        vector(&self.instructions, instructions)
            .saturating_add(vector(&self.templates, templates))
            .saturating_add(vector(&self.pieces, pieces))
            .saturating_add(vector(&self.operands, operands))
            .saturating_add(bytes)
    }
}
/// Check a body-local effect against the SAME retained data before proof or emission.
pub(crate) fn instruction(body: &super::ir::Body, id: u32) -> Result<&Instruction, &'static str> {
    let data = body
        .assembly
        .as_deref()
        .ok_or("assembly effect has no retained body data")?;
    if data.source != Some(body.source) {
        return Err("assembly payload belongs to another actual source body");
    }
    let instruction = data
        .instructions
        .get(id as usize)
        .ok_or("assembly instruction identity is stale")?;
    if body.source.proof_site(instruction.site).is_err() {
        return Err("assembly instruction belongs to another source body");
    }
    let operands = data
        .operands
        .get(instruction.operands.start as usize..instruction.operands.end as usize)
        .ok_or("assembly operand range is invalid")?;
    if data
        .templates
        .get(instruction.templates.start as usize..instruction.templates.end as usize)
        .is_none()
    {
        return Err("assembly template range is invalid");
    }
    let _ = operands;
    Ok(instruction)
}
pub(crate) fn output(
    body: &super::ir::Body,
    effect: ValueId,
    ordinal: u32,
    ty: TypeId,
) -> Result<(), &'static str> {
    let super::ir::Rvalue::Assembly {
        instruction: id,
        arguments,
    } = body
        .values
        .get(effect.0 as usize)
        .ok_or("assembly output lost its effect")?
        .kind
    else {
        return Err("assembly output names another value kind");
    };
    let _ = arguments;
    let row = instruction(body, id)?;
    let operand = body
        .assembly
        .as_deref()
        .and_then(|data| {
            data.operands
                .get(row.operands.start as usize..row.operands.end as usize)
        })
        .and_then(|operands| operands.get(ordinal as usize))
        .ok_or("assembly output operand is stale")?;
    if operand.output.and_then(|place| body.place_type(place)) != Some(ty) {
        return Err("assembly output differs from its retained typed place");
    }
    Ok(())
}

/// Linear cold validation before the ordinary body proof; output lookups stay indexed.
pub(crate) fn validate(body: &super::ir::Body) -> Result<(), &'static str> {
    for value in &body.values {
        match value.kind {
            super::ir::Rvalue::Assembly {
                instruction: id,
                arguments,
            } => {
                let row = instruction(body, id)?;
                let data = body.assembly.as_deref().ok_or("missing assembly data")?;
                let operands =
                    &data.operands[row.operands.start as usize..row.operands.end as usize];
                let inputs = body
                    .arguments
                    .get(arguments.start as usize..arguments.end as usize)
                    .ok_or("assembly argument range is invalid")?;
                if !operands
                    .iter()
                    .filter_map(|o| o.input)
                    .eq(inputs.iter().copied())
                {
                    return Err("assembly input order differs from retained operands");
                }
                for operand in operands {
                    if operand.discarded_output && operand.output.is_some() {
                        return Err("assembly output is both stored and discarded");
                    }
                    if let OperandClass::StaticSymbol(definition) = operand.class
                        && (operand.input.is_some()
                            || operand.ty.is_none()
                            || body.place_type(Place::Static(definition)) != operand.ty)
                    {
                        return Err("assembly static symbol differs from its retained declaration");
                    }
                    if let Some(id) = operand.input
                        && body
                            .values
                            .get(id.0 as usize)
                            .is_none_or(|v| Some(v.ty) != operand.ty)
                    {
                        return Err("assembly input type differs from retained operand");
                    }
                    if let Some(place) = operand.output
                        && body
                            .place_type(place)
                            .is_none_or(|ty| operand.input.is_none() && operand.ty != Some(ty))
                    {
                        return Err("assembly output type differs from retained place");
                    }
                }
            }
            super::ir::Rvalue::AssemblyOutput { effect, operand } => {
                output(body, effect, operand, value.ty)?;
            }
            _ => {}
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "../../tests/invariants/asm_effect_contracts.rs"]
mod tests;

/// Prepay actual selected assembly coexistence before a caller clones its body.
/// Ordinary bodies retain their exact allocation path.
pub(crate) fn prepay_instance(
    report: &crate::resolve::expansion::Report,
    body: &super::ir::Body,
) -> Result<(), crate::resolve::package::Error> {
    let Some(data) = body.assembly.as_deref() else {
        return Ok(());
    };
    let first = data.instructions.first().ok_or_else(|| {
        report.body_error(
            body.source,
            "assembly payload contains no actual instruction",
        )
    })?;
    let work = data
        .instructions
        .len()
        .saturating_add(data.templates.len())
        .saturating_add(data.pieces.len())
        .saturating_add(data.operands.len())
        .saturating_add(body.values.len());
    if let BodyOrigin::Imported(_) = body.source {
        // A client has no source-core budget and no local invocation: import
        // paid this payload's rows, template bytes and retained bytes once,
        // and each instance copies it as it copies the rest of the body.
        return validate(body).map_err(|message| report.body_error(body.source, message));
    }
    let bytes = size_of::<Payload>().saturating_add(data.allocation_bytes());
    let key = |site| {
        body.syntax_site(site)
            .map_err(|message| report.body_error(body.source, message))
    };
    report.prepare_assembly(key(first.site)?, work, 0)?;
    report.prepare_assembly(key(first.site)?, 1, bytes)?;
    validate(body).map_err(|message| report.body_error(body.source, message))?;
    for instruction in data.instructions.iter().skip(1) {
        report.prepare_assembly(key(instruction.site)?, 1, 0)?;
    }
    Ok(())
}
