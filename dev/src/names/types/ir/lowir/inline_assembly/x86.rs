use super::{
    ASM_NOMEM, ASM_NOSTACK, ASM_PRESERVES_FLAGS, ASM_PURE, ASM_READONLY, Arc, Argument, Assembly,
    AssemblyRegister, Builder, Carrier, Constraint, Convert, End, HashMap, Inst, Layout, Lower,
    Memory, Operand, OperandClass, Primitive, Procedure, Shape, SignatureId, Slot, Symbol,
    Template, Ty, TypeId, UNIT, model,
};
use crate::assembly::{ASM_RAW, ExplicitRegister};
use crate::names::types::ir::lowir::LowerResult;
use crate::names::types::x86_intrinsics::{Encoding, OperandType, Operation};
use crate::source::Missing;
use crate::source::output_index;
use model::{Binary, Cmp};

mod encoded;
mod fixed;

#[derive(Clone, Copy, Eq, Hash, PartialEq)]
struct ImmediateInstance {
    operation: Operation,
    signature: TypeId,
    bytes: [u8; 4],
}

#[derive(Default)]
pub(in crate::names::types::ir::lowir) struct X86Immediates {
    index: HashMap<ImmediateInstance, u32>,
    instances: Vec<ImmediateInstance>,
}

impl Lower<'_> {
    // The assembly descriptors consume addresses for register-sized
    // objects too. Materialize each direct Rust argument once, including
    // operands tied to an output. Wider, indirect inputs already have one.
    fn x86_arguments(
        &self,
        build: &mut Builder,
        parameters: &[TypeId],
        hidden: u32,
    ) -> LowerResult<Vec<Operand>> {
        parameters
            .iter()
            .enumerate()
            .map(|(index, &ty)| {
                let value = Operand::parameter(hidden + output_index(index)?);
                if let Some(layout) = self.object_layout(ty)
                    && let Some(tag) = self.abi_tag(ty)
                {
                    let slot = build.object(layout.size, layout.align());
                    self.abi_store_slot(build, ty, tag, value, slot);
                    Ok(build.memory_address(Memory::Slot(slot)))
                } else if self.object_layout(ty).is_none()
                    && self.program.hosted()
                    && self.ty(ty).0 == Ty::Ptr
                {
                    // Scalar ptr->i64 copy avoids a stack-slot round-trip while
                    // keeping global symbol materialization explicit for CPPGM -O2/-O3.
                    Ok(build.copy(Ty::I64, value))
                } else {
                    Ok(value)
                }
            })
            .collect()
    }

    fn x86_output(&self, build: &mut Builder, result: TypeId) -> (u32, Option<Slot>, Operand) {
        let hidden = u32::from(self.indirect(result));
        // A multi-register intrinsic may return a compact tuple by value.
        // Give its outputs their actual field offsets before packing it.
        let direct = (hidden == 0 && result != UNIT).then(|| {
            if let Some(layout) = self.object_layout(result) {
                let slot = build.object(layout.size, layout.align());
                if self.needs_abi_zero(result) {
                    Self::zero_abi_slot(build, slot, layout, None);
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
        (hidden, direct, base)
    }

    pub(in crate::names::types::ir::lowir) fn demand_x86_immediate(
        &mut self,
        operation: Operation,
        signature: TypeId,
        bytes: [u8; 4],
    ) -> LowerResult<Symbol> {
        let cache = self.x86_immediates.get_or_insert_with(Default::default);
        let instance = ImmediateInstance {
            operation,
            signature,
            bytes,
        };
        let index = match cache.index.entry(instance) {
            std::collections::hash_map::Entry::Occupied(entry) => *entry.get(),
            std::collections::hash_map::Entry::Vacant(entry) => {
                let index = output_index(cache.instances.len())?;
                cache.instances.push(instance);
                entry.insert(index);
                self.demand(Symbol::X86Immediate(index));
                index
            }
        };
        Ok(Symbol::X86Immediate(index))
    }

    pub(in crate::names::types::ir::lowir) fn x86_immediate_procedure(
        &mut self,
        index: u32,
    ) -> LowerResult<Procedure> {
        let ImmediateInstance {
            operation,
            signature,
            bytes,
        } = self
            .x86_immediates
            .as_ref()
            .ok_or(Missing("x86 immediate table"))?
            .instances[index as usize];
        self.x86_procedure(Symbol::X86Immediate(index), signature, operation, bytes)
    }

    pub(in crate::names::types::ir::lowir) fn x86_procedure(
        &mut self,
        symbol: Symbol,
        signature: TypeId,
        operation: Operation,
        immediates: [u8; 4],
    ) -> LowerResult<Procedure> {
        let instruction = operation.instruction();
        let Shape::Function {
            parameters, result, ..
        } = self.source.types.get(signature)
        else {
            unreachable!();
        };
        let parameters = self.source.types.lists.get(parameters);
        let signature = self.signature(signature)?;
        let (template, clears_vectors) = match instruction.encoding {
            Encoding::Prefetch => {
                let [write, locality, data, prfchw] = immediates;
                let code = match (write, locality, data, prfchw) {
                    (_, _, 0, _) => None,
                    (1, _, _, 1) => Some(".byte 0x0f, 0x0d, 0x0f"),
                    (_, 0, _, _) => Some(".byte 0x0f, 0x18, 0x07"),
                    (_, 1, _, _) => Some(".byte 0x0f, 0x18, 0x1f"),
                    (_, 2, _, _) => Some(".byte 0x0f, 0x18, 0x17"),
                    (_, _, _, _) => Some(".byte 0x0f, 0x18, 0x0f"),
                };
                if let Some(code) = code {
                    return self.fixed_procedure(
                        symbol,
                        signature,
                        crate::names::types::x86_intrinsics::Fixed::prefetch(code),
                        immediates,
                        (parameters, result),
                    );
                }
                let mut build = Builder::new(1);
                build.end(End::Return(None));
                return Ok(Procedure {
                    symbol,
                    signature,
                    body: Some(build.body),
                });
            }
            Encoding::Assembly(template) => (template, false),
            Encoding::VectorClear(template) => (template, true),
            Encoding::Fixed(fixed) => {
                return self.fixed_procedure(
                    symbol,
                    signature,
                    fixed,
                    immediates,
                    (parameters, result),
                );
            }
            Encoding::PackedTest(bytes) => {
                let mut build = Builder::new(1);
                let inputs = self.x86_arguments(&mut build, parameters, 0)?;
                return Ok(packed_test(symbol, signature, bytes, build, &inputs));
            }
            Encoding::Encoded(operation) => {
                return self.encoded_procedure(
                    symbol,
                    signature,
                    operation,
                    (instruction, immediates),
                    (parameters, result),
                );
            }
        };
        let mut build = Builder::new(1);
        let (mut constraints, mut carriers) = (Vec::new(), Vec::new());
        let (hidden, direct, base) = if matches!(instruction.result, OperandType::Flag) {
            (0, None, Operand::NULL)
        } else {
            self.x86_output(&mut build, result)
        };
        let first = output_index(self.program.inline_arguments.len())?;
        let arguments = self.x86_arguments(&mut build, parameters, hidden)?;
        let mut reads_memory = false;
        let mut writes_memory = false;
        for (index, (&kind, &ty)) in instruction.inputs.iter().zip(parameters).enumerate() {
            let class = register_class(kind);
            reads_memory |= matches!(kind, OperandType::Address(_, false));
            writes_memory |= matches!(kind, OperandType::Address(_, true));
            constraints.push(Constraint {
                class,
                input: true,
                output: false,
                late: false,
                discard: false,
            });
            carriers.push(self.inline_carrier(class, Some(ty)));
            self.program
                .inline_arguments
                .push(Argument::Value(arguments[index]));
        }
        let mut status = None;
        match instruction.result {
            OperandType::Unit if clears_vectors => {
                // Both hints destroy at least the upper half of all sixteen YMM registers.
                for register in 0..16 {
                    let register = ExplicitRegister::parse(&format!("ymm{register}"))
                        .ok_or(Missing("x86 vector register"))?;
                    constraints.push(Constraint {
                        class: OperandClass::Register(AssemblyRegister::Explicit(register)),
                        input: false,
                        output: true,
                        late: true,
                        discard: true,
                    });
                    carriers.push(Carrier {
                        ty: Ty::Object,
                        storage: Some(Layout::scalar(32)),
                    });
                }
            }
            OperandType::Unit => {}
            kind => {
                let class = register_class(kind);
                constraints.push(Constraint {
                    class,
                    input: false,
                    output: true,
                    late: true,
                    discard: false,
                });
                let (carrier, output) = if matches!(kind, OperandType::Flag) {
                    let slot = build.slot(Ty::U8);
                    status = Some(slot);
                    (
                        Carrier {
                            ty: Ty::U8,
                            storage: None,
                        },
                        build.memory_address(Memory::Slot(slot)),
                    )
                } else {
                    (self.inline_carrier(class, Some(result)), base)
                };
                carriers.push(carrier);
                self.program.inline_arguments.push(Argument::Value(output));
            }
        }
        let options = ASM_NOSTACK
            | if writes_memory {
                0
            } else if reads_memory {
                ASM_READONLY
            } else {
                ASM_NOMEM
            }
            | if clears_vectors {
                ASM_RAW
            } else if matches!(instruction.result, OperandType::Unit) {
                0
            } else {
                ASM_PURE
            }
            | if status.is_some() {
                0
            } else {
                ASM_PRESERVES_FLAGS
            };
        let names = [""; 16];
        let template = Template::parse(
            template,
            &names[..constraints.len()],
            constraints.into_boxed_slice(),
            (options, crate::assembly::template::ClobberAbis::default()),
        )
        .map_err(|_| Missing("generated assembly template"))?;
        let index = output_index(self.program.inline_assembly.len())?;
        self.program.inline_assembly.push(Assembly {
            template: Arc::new(template),
            carriers: carriers.into_boxed_slice(),
            first,
        });
        build.body.insts.push(Inst::InlineAssembly(index));
        let status = status.map(|slot| {
            let byte = build.load(Ty::U8, slot);
            build.convert(Convert::ZExt, Ty::I32, Ty::U8, byte)
        });
        let value = status.or_else(|| {
            direct.map(|slot| self.abi_load_slot(&mut build, result, self.abi_type(result), slot))
        });
        build.end(End::Return(value));
        Ok(Procedure {
            symbol,
            signature,
            body: Some(build.body),
        })
    }
}

fn packed_test(
    symbol: Symbol,
    signature: SignatureId,
    bytes: u8,
    mut build: Builder,
    inputs: &[Operand],
) -> Procedure {
    // The pinned backend lacks VPTEST. Accumulate its two independent
    // flag predicates across the entire 256-bit integer operand.
    let zero = build.int(0);
    let ones = build.int(u128::from(u64::MAX));
    let mut shared = zero;
    let mut missing = zero;
    for offset in (0..bytes).step_by(8) {
        let offset = build.int(u128::from(offset));
        let a = build.byte_index(inputs[0], offset);
        let b = build.byte_index(inputs[1], offset);
        let a = build.load_memory(Ty::I64, Memory::Pointer(a));
        let b = build.load_memory(Ty::I64, Memory::Pointer(b));
        let common = build.binary(Binary::And, Ty::I64, a, b);
        let complement = build.binary(Binary::Xor, Ty::I64, a, ones);
        let absent = build.binary(Binary::And, Ty::I64, complement, b);
        shared = build.binary(Binary::Or, Ty::I64, shared, common);
        missing = build.binary(Binary::Or, Ty::I64, missing, absent);
    }
    let shared = build.cmp(Cmp::Ne, Ty::I64, shared, zero);
    let missing = build.cmp(Cmp::Ne, Ty::I64, missing, zero);
    let result = build.binary(Binary::And, Ty::I64, shared, missing);
    let result = build.convert(Convert::Trunc, Ty::I32, Ty::I64, result);
    build.end(End::Return(Some(result)));
    Procedure {
        symbol,
        signature,
        body: Some(build.body),
    }
}

fn register_class(kind: OperandType) -> OperandClass {
    use AssemblyRegister::{Byte, General, Xmm, Ymm, Zmm};
    OperandClass::Register(match kind {
        OperandType::Vector { lanes, bits, .. } => match u16::from(lanes) * u16::from(bits) {
            128 => Xmm,
            256 => Ymm,
            512 => Zmm,
            _ => unreachable!("checked x86 vector width"),
        },
        OperandType::Address(..) | OperandType::Integer(_) => General,
        OperandType::Flag | OperandType::Mask(_) => Byte,
        OperandType::Float(_) => Xmm,
        OperandType::Immediate(_) => unreachable!("immediate has no register class"),
        OperandType::MaskPair(_) | OperandType::IntegerPair(..) => {
            unreachable!("pair uses two registers")
        }
        OperandType::Unit => unreachable!("unit has no register class"),
    })
}

struct FixedOperands {
    constraints: Vec<Constraint>,
    carriers: Vec<Carrier>,
}

impl FixedOperands {
    fn push(
        &mut self,
        lower: &Lower<'_>,
        class: OperandClass,
        ty: Option<TypeId>,
        input: bool,
        output: bool,
    ) {
        self.constraints.push(Constraint {
            class,
            input,
            output,
            late: output,
            discard: output && ty.is_none(),
        });
        self.carriers.push(lower.inline_carrier(class, ty));
    }
}

fn fixed_register(register: &str) -> LowerResult<OperandClass> {
    Ok(OperandClass::Register(AssemblyRegister::Explicit(
        ExplicitRegister::parse(register).ok_or(Missing("fixed assembly register"))?,
    )))
}
