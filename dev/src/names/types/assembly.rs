use super::TypedCrate;
use super::store::{Primitive, Shape, TypeId};
use crate::assembly::{AssemblyRegister, template::OperandClass};
use crate::literal::number::FloatType;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Payload {
    Integer(u32),
    Float(u32),
    Vector(u32),
    Pointer,
}

impl Payload {
    fn ties(self, other: Self) -> bool {
        match (self, other) {
            (Self::Integer(left), Self::Integer(right)) => left == right,
            (Self::Pointer | Self::Integer(64), Self::Pointer)
            | (Self::Pointer, Self::Integer(64)) => true,
            _ => false,
        }
    }
}

// Language features are checked in the defining crate. Decoding a checked
// body in another crate only requires validating the register and value types.
pub(super) fn check_source_operand(
    graph: &super::Graph,
    typed: &TypedCrate,
    class: OperandClass,
    input: TypeId,
    output: Option<TypeId>,
) -> Result<(), &'static str> {
    if matches!(class, OperandClass::Register(_))
        && std::iter::once(input).chain(output).any(|ty| {
            matches!(typed.types.get(ty), Shape::Primitive(Primitive::Integer(kind)) if kind.width()==128)
        })
        && !graph.requests_feature("asm_experimental_reg")
    {
        return Err("128-bit integer assembly operands require asm_experimental_reg");
    }
    check_operand(typed, class, input, output)
}

pub(super) fn check_operand(
    typed: &TypedCrate,
    class: OperandClass,
    input: TypeId,
    output: Option<TypeId>,
) -> Result<(), &'static str> {
    let register = match class {
        OperandClass::Constant => {
            return matches!(
                typed.types.get(input),
                Shape::Primitive(Primitive::Integer(_))
            )
            .then_some(())
            .ok_or("assembly const operand requires an integer");
        }
        OperandClass::Symbol => return Ok(()),
        OperandClass::Label => return Err("assembly labels have no value operand"),
        OperandClass::Register(register) => register,
    };
    let incoming = payload(typed, register, input)?;
    if let Some(output) = output
        && output != input
        && !incoming.ties(payload(typed, register, output)?)
    {
        return Err("incompatible types for tied assembly operands");
    }
    Ok(())
}

fn payload(
    typed: &TypedCrate,
    register: AssemblyRegister,
    ty: TypeId,
) -> Result<Payload, &'static str> {
    use AssemblyRegister::{Abcd, Byte, General, Mask, Xmm, Ymm, Zmm};
    use Payload::{Float, Integer, Pointer, Vector};
    let invalid = "invalid value type for assembly register class";
    let value = match typed.types.get(ty) {
        Shape::Primitive(Primitive::Integer(kind)) => Integer(kind.width()),
        Shape::Primitive(Primitive::Float(FloatType::F16)) => Float(16),
        Shape::Primitive(Primitive::Float(FloatType::F32)) => Float(32),
        Shape::Primitive(Primitive::Float(FloatType::F64)) => Float(64),
        Shape::Primitive(Primitive::Float(FloatType::F128)) => Float(128),
        Shape::Function { .. } => Pointer,
        Shape::Pointer(_, pointee) | Shape::Reference(_, _, pointee)
            if typed.types.thin_pointee(pointee) =>
        {
            Pointer
        }
        Shape::Aggregate(_, nominal, ..)
            if typed.aggregates.nominals[nominal as usize].repr.simd =>
        {
            let vector = super::layout::simd::fixed_vector(&typed.types, &typed.aggregates, ty)?;
            Vector(vector.width * vector.count)
        }
        _ => return Err(invalid),
    };
    let register = register
        .explicit()
        .map_or(register, crate::assembly::ExplicitRegister::class);
    let valid = match register {
        General | Abcd => matches!(value, Integer(16 | 32 | 64) | Float(32 | 64) | Pointer),
        Byte => matches!(value, Integer(8)),
        Xmm => matches!(
            value,
            Integer(32 | 64 | 128) | Float(16 | 32 | 64 | 128) | Vector(16) | Pointer
        ),
        Ymm => matches!(
            value,
            Integer(32 | 64 | 128) | Float(16 | 32 | 64 | 128) | Vector(16 | 32) | Pointer
        ),
        Zmm => matches!(
            value,
            Integer(32 | 64 | 128) | Float(16 | 32 | 64 | 128) | Vector(16 | 32 | 64) | Pointer
        ),
        Mask => matches!(value, Integer(8 | 16 | 32 | 64)),
        _ => false,
    };
    if valid { Ok(value) } else { Err(invalid) }
}
