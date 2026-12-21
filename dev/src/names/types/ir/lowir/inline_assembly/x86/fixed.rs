use super::{
    ASM_NOSTACK, ASM_RAW, Arc, Argument, Assembly, Builder, Carrier, End, FixedOperands, Inst,
    Layout, Lower, Memory, Operand, Procedure, Shape, SignatureId, Symbol, Template, Ty, TypeId,
    UNIT, fixed_register,
};
use crate::names::types::ir::lowir::LowerResult;
use crate::names::types::x86_intrinsics::Fixed;
use crate::source::Missing;
use crate::source::output_index;

impl Lower<'_> {
    pub(super) fn fixed_procedure(
        &mut self,
        symbol: Symbol,
        signature: SignatureId,
        fixed: Fixed,
        immediates: [u8; 4],
        (inputs, result): (&[TypeId], TypeId),
    ) -> LowerResult<Procedure> {
        let mut build = Builder::new(1);
        let first = output_index(self.program.inline_arguments.len())?;
        let hidden = u32::from(self.indirect(result));
        // A multi-register intrinsic may return a compact tuple by value.
        // Give its outputs their actual field offsets before packing it.
        let direct = (hidden == 0 && result != UNIT).then(|| {
            if let Some(layout) = self.object_layout(result) {
                let slot = build.object(layout.size, layout.align());
                if self.needs_abi_zero(result) {
                    Self::zero_abi_slot(&mut build, slot, layout, None);
                }
                slot
            } else {
                build.slot(self.ty(result).0)
            }
        });
        let base = direct.map_or_else(
            || Operand::parameter(0),
            |slot| build.memory_address(Memory::Slot(slot)),
        );
        let mut operands = FixedOperands {
            constraints: Vec::new(),
            carriers: Vec::new(),
        };
        for (index, (&ty, &register)) in inputs.iter().zip(fixed.inputs).enumerate() {
            if register.is_empty()
                || fixed
                    .outputs
                    .iter()
                    .any(|&(_, tied)| tied.map(usize::from) == Some(index))
            {
                continue;
            }
            operands.push(self, fixed_register(register)?, Some(ty), true, false);
            self.program
                .inline_arguments
                .push(Argument::Value(Operand::parameter(
                    hidden + output_index(index)?,
                )));
        }
        let fields = if let Shape::Tuple(fields) = self.source.types.get(result) {
            self.source.types.lists.get(fields)
        } else {
            std::slice::from_ref(&result)
        };
        for (index, (&(register, tied), &ty)) in fixed.outputs.iter().zip(fields).enumerate() {
            operands.push(
                self,
                fixed_register(register)?,
                Some(ty),
                tied.is_some(),
                true,
            );
            if let Some(tied) = tied {
                self.program
                    .inline_arguments
                    .push(Argument::Value(Operand::parameter(
                        hidden + u32::from(tied),
                    )));
            }
            let target = if fixed.outputs.len() > 1 {
                let offset = build.int(
                    self.layouts
                        .tuple_offset(result, output_index(index)?)
                        .into(),
                );
                build.byte_index(base, offset)
            } else {
                base
            };
            self.program.inline_arguments.push(Argument::Value(target));
        }
        for register in fixed.clobbers {
            operands.push(self, fixed_register(register)?, None, false, true);
        }
        if fixed.restore != 0 {
            self.restore_clobbers(fixed.restore, &mut operands)?;
        }
        let assembly = fixed
            .suffix
            .map(|suffix| format!("{}, 0x{:02x}{suffix}", fixed.code, immediates[0]));
        let template = Template::parse(
            assembly.as_deref().unwrap_or(fixed.code),
            &[],
            operands.constraints.into_boxed_slice(),
            (
                fixed.options | ASM_RAW | ASM_NOSTACK,
                crate::assembly::template::ClobberAbis::default(),
            ),
        )
        .map_err(|_| Missing("generated assembly template"))?;
        let index = output_index(self.program.inline_assembly.len())?;
        self.program.inline_assembly.push(Assembly {
            template: Arc::new(template),
            carriers: operands.carriers.into_boxed_slice(),
            first,
        });
        build.body.insts.push(Inst::InlineAssembly(index));
        let value =
            direct.map(|slot| self.abi_load_slot(&mut build, result, self.abi_type(result), slot));
        build.end(End::Return(value));
        Ok(Procedure {
            symbol,
            signature,
            body: Some(build.body),
        })
    }

    fn restore_clobbers(&self, vectors: u8, operands: &mut FixedOperands) -> LowerResult<()> {
        let (register, width) = if vectors == 16 {
            ("xmm", 16)
        } else {
            ("zmm", 64)
        };
        for index in 0..vectors {
            let class = fixed_register(&format!("{register}{index}"))?;
            operands.push(self, class, None, false, true);
            let carrier = operands
                .carriers
                .last_mut()
                .ok_or(Missing("assembly register carrier"))?;
            if width != 16 {
                *carrier = Carrier {
                    ty: Ty::Object,
                    storage: Some(Layout::scalar(width)),
                };
            }
        }
        for index in 0..8 {
            operands.push(
                self,
                fixed_register(&format!("st({index})"))?,
                None,
                false,
                true,
            );
            if vectors == 32 {
                operands.push(
                    self,
                    fixed_register(&format!("k{index}"))?,
                    None,
                    false,
                    true,
                );
            }
        }
        Ok(())
    }
}
