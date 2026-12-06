//! Construction initializes the checked generator's dormant physical frame.
use super::{Literal, Lower, Selected, Type, TypeId};
use crate::types::{Kind, Primitive};

impl Lower<'_, '_, '_> {
    pub(super) fn construct_generator(
        &mut self,
        source: crate::body::ir::NodeKey,
        ty: TypeId,
    ) -> Result<Selected, &'static str> {
        if self
            .context
            .ledger
            .generator_block(source)
            .is_none_or(|generator| generator.result != ty)
        {
            return Err("generator construction changed its actual authored source or type");
        }
        let types = self.context.types;
        let shape = types.storage_head(ty)?;
        let Some(Kind::Tuple(fields)) = types.kind(shape) else {
            return Err("generator construction requires its checked physical frame");
        };
        let fields = types
            .list(fields)
            .ok_or("generator construction lost its physical fields")?;
        if fields.first().is_none_or(|&state| {
            !matches!(
                types.kind(state),
                Some(Kind::Primitive(
                    Primitive::U8 | Primitive::U16 | Primitive::U32
                ))
            )
        }) {
            return Err("generator construction requires its actual state discriminant");
        }
        let address = self
            .allocate(ty)?
            .ok_or("generator construction lost its frame address")?;
        let layout = self.context.layout(ty)?;
        // Checked spill fields contain only scalar types with a valid all-zero
        // value. The initial state authorizes no reads from saved storage.
        for (index, &field) in fields.iter().enumerate() {
            let native = super::super::context::representation(types, field)?;
            let value = match native {
                Type::F32 => self.builder.float(native, Literal::F32(0))?,
                Type::F64 => self.builder.float(native, Literal::F64(0))?,
                _ if native.is_integer() => self.builder.integer(native, 0)?,
                _ => return Err("generator construction requires zeroable scalar frame fields"),
            };
            let offset = self.field_offset(&layout, 0, index)?;
            let field = self.offset(address, offset)?;
            self.builder.store(value, field.operand)?;
        }
        Ok(Selected::Object(address))
    }
}
