//! Module assembly invokes the pinned assembler with evaluated values and native identities.
use super::{Error, context::Context};
use crate::{
    lowir::asm::{Draft, Kind, ModuleArgument, SIDE_EFFECT},
    sema::{
        bodies::global_assembly::{Assembly, Operand},
        model::Scalar,
    },
    syntax::assembly,
    types::{Primitive, instance::Instance},
};

impl Context<'_> {
    pub(super) fn emit_module_assemblies(&mut self) -> Result<(), Error> {
        let Some(assembly) = self.ledger.assembly_facts.as_deref() else {
            return Ok(());
        };
        for global in &assembly.globals {
            self.emit_module_assembly(global).map_err(|message| Error {
                node: Some(global.site.into()),
                message,
            })?;
        }
        Ok(())
    }

    fn emit_module_assembly(&mut self, assembly: &Assembly) -> Result<(), &'static str> {
        let arguments = assembly
            .operands
            .iter()
            .map(|operand| self.module_argument(*operand))
            .collect::<Result<Vec<_>, _>>()?;
        let mut draft = self.output.assembly()?;
        for argument in &arguments {
            draft.operand(match argument {
                ModuleArgument::Integer(_) => Kind::Immediate,
                ModuleArgument::Function(_) | ModuleArgument::Static(_) => Kind::Symbol,
            })?;
        }
        for (index, template) in assembly.templates.iter().enumerate() {
            if index != 0 {
                draft.text("\n")?;
            }
            if assembly.options & assembly::RAW != 0 {
                draft.text(&template.text)?;
                continue;
            }
            let mut cursor = 0;
            for piece in &template.uses {
                literal(&mut draft, template.text.get(cursor..piece.start as usize))?;
                draft.operand_use(piece.operand)?;
                cursor = piece.end as usize;
            }
            literal(&mut draft, template.text.get(cursor..))?;
        }
        let template = draft.finish_flags(
            SIDE_EFFECT,
            0,
            0,
            assembly.options & assembly::ATT_SYNTAX != 0,
            false,
        )?;
        self.output.invoke_module_assembly(template, arguments)
    }

    fn module_argument(&mut self, operand: Operand) -> Result<ModuleArgument, &'static str> {
        match operand {
            Operand::Immediate { body, primitive } => {
                let scalar = self
                    .constants
                    .inline(body.into())
                    .ok_or("module assembly constant was not evaluated")?
                    .as_scalar()
                    .map_err(crate::sema::values::Failure::message)?;
                let Scalar::Integer(bits) = scalar else {
                    return Err("module assembly constant is not an integer");
                };
                immediate(primitive, bits).map(ModuleArgument::Integer)
            }
            Operand::Function(ty) => self
                .demand_reified(Instance::new(self.types, ty)?)
                .map(ModuleArgument::Function),
            Operand::Static(definition) => self.static_data(definition).map(ModuleArgument::Static),
        }
    }
}

pub(super) fn immediate(primitive: Primitive, mut bits: u128) -> Result<u128, &'static str> {
    let (signed, width) = primitive.integer().ok_or("noninteger assembly constant")?;
    if signed && width < 128 && bits & (1_u128 << (width - 1)) != 0 {
        bits |= u128::MAX << width;
    }
    Ok(bits)
}

pub(super) fn literal(draft: &mut Draft<'_>, text: Option<&str>) -> Result<(), &'static str> {
    let mut rest = text.ok_or("assembly placeholder lies outside its template")?;
    while let Some(at) = rest.find(['{', '}']) {
        let brace = &rest[at..=at];
        if rest.get(at + 1..at + 2) != Some(brace) {
            return Err("assembly template brace lost its checked escape");
        }
        draft.text(&rest[..=at])?;
        rest = &rest[at + 2..];
    }
    draft.text(rest)
}
