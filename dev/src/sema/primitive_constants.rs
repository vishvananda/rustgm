//! Primitive constants are typed language values, not source initializers or methods.
use super::model::Declarations;
use crate::support::hash::HashMap;
use crate::{
    literal::value::FloatBits,
    resolve::unit::NodeKey,
    types::{
        Kind, Primitive, Store, TypeId,
        arguments::{ConstId, Constant},
    },
};
#[cfg(test)]
#[path = "../../tests/invariants/integer_limits.rs"]
mod tests;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::sema) enum Member {
    Max,
    Min,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Descriptor {
    primitive: Primitive,
    member: Member,
}
#[derive(Clone, Copy, PartialEq, Eq)]
struct Selected {
    prefix: NodeKey,
    recorded: Recorded,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Recorded {
    Argument(Descriptor, ConstId),
    Float(Descriptor),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Value {
    Argument(TypeId, ConstId),
    Float(TypeId, FloatBits),
}
impl Value {
    pub(crate) fn ty(self) -> TypeId {
        match self {
            Self::Argument(ty, _) | Self::Float(ty, _) => ty,
        }
    }
}
#[derive(Default)]
pub(crate) struct Uses {
    selected: HashMap<NodeKey, Selected>,
}
impl Descriptor {
    fn float_bits(self) -> Option<FloatBits> {
        let negative = self.member == Member::Min;
        // The largest finite magnitude has all significand bits set and an
        // exponent one below the reserved all-ones exponent.
        Some(match self.primitive {
            Primitive::F16 => FloatBits::F16(0x7bff | (u16::from(negative) << 15)),
            Primitive::F32 => FloatBits::F32(0x7f7f_ffff | (u32::from(negative) << 31)),
            Primitive::F64 => FloatBits::F64(0x7fef_ffff_ffff_ffff | (u64::from(negative) << 63)),
            Primitive::F128 => FloatBits::F128 {
                low: u64::MAX,
                high: 0x7ffe_ffff_ffff_ffff | (u64::from(negative) << 63),
            },
            _ => return None,
        })
    }
    fn value(self) -> Result<Constant, &'static str> {
        let bits = if self.primitive == Primitive::Char {
            match self.member {
                Member::Min => 0,
                Member::Max => 0x10_FFFF,
            }
        } else {
            let (signed, width) = self
                .primitive
                .integer()
                .filter(|_| self.member == Member::Max)
                .ok_or("primitive constant requires supported integer MAX or char MIN/MAX")?;
            let bits = u128::MAX >> (128 - width);
            if signed { bits >> 1 } else { bits }
        };
        Ok(Constant {
            ty: TypeId::primitive(self.primitive),
            bits,
        })
    }
}
impl Recorded {
    fn descriptor(self) -> Descriptor {
        match self {
            Self::Argument(descriptor, _) | Self::Float(descriptor) => descriptor,
        }
    }
    fn value(self, types: &Store) -> Result<Value, &'static str> {
        match self {
            Self::Argument(descriptor, id) => {
                let constant = descriptor.value()?;
                if types.constant(id) != Some(constant) {
                    return Err("primitive constant differs from its selected value");
                }
                Ok(Value::Argument(constant.ty, id))
            }
            Self::Float(descriptor) => Ok(Value::Float(
                TypeId::primitive(descriptor.primitive),
                descriptor
                    .float_bits()
                    .ok_or("invalid selected float constant")?,
            )),
        }
    }
}
impl Uses {
    pub(in crate::sema) fn publish(
        &mut self,
        types: &mut Store,
        key: NodeKey,
        prefix: NodeKey,
        ty: TypeId,
        member: Member,
    ) -> Result<(), &'static str> {
        let Some(Kind::Primitive(primitive)) = types.kind(ty) else {
            return Err("primitive constant has a nonprimitive prefix");
        };
        let descriptor = Descriptor { primitive, member };
        if let Some(previous) = self.selected.get(&key) {
            if previous.prefix != prefix || previous.recorded.descriptor() != descriptor {
                return Err("primitive constant selection changed");
            }
            previous.recorded.value(types)?;
            return Ok(());
        }
        if self.selected.len() >= 1_000_000 {
            return Err("primitive constant use budget exceeded");
        }
        // Float values are not const-generic arguments. Keep a typed scalar
        // recipe in this sparse selection, not an entry in the ConstId table.
        let recorded = if primitive.is_float() {
            Recorded::Float(descriptor)
        } else {
            Recorded::Argument(descriptor, types.intern_constant(descriptor.value()?)?)
        };
        self.selected.insert(key, Selected { prefix, recorded });
        Ok(())
    }
}
pub(crate) fn selected(facts: &Declarations, key: NodeKey) -> Result<Option<Value>, &'static str> {
    let Some(use_) = facts
        .primitive_constants
        .as_deref()
        .and_then(|uses| uses.selected.get(&key))
    else {
        return Ok(None);
    };
    let ty = facts
        .node(use_.prefix)
        .and_then(|fact| fact.ty)
        .ok_or("primitive constant lacks its typed prefix")?;
    if ty != TypeId::primitive(use_.recorded.descriptor().primitive) {
        return Err("primitive constant differs from its selected prefix");
    }
    use_.recorded.value(&facts.types).map(Some)
}
