//! Construction initializes the checked generator's dormant physical frame.
use super::{Literal, Lower, Selected, Type, TypeId};
use crate::types::{Kind, Primitive};

impl Lower<'_, '_, '_> {
    pub(super) fn construct_generator(
        &mut self,
        owner: crate::resolve::model::DefId,
        ty: TypeId,
        inputs: crate::body::ir::ValueList,
    ) -> Result<Selected, &'static str> {
        let ledger = self.context.ledger;
        let block = ledger
            .generated_resumable(ty)
            .filter(|generator| generator.owner == owner)
            .ok_or("generator construction changed its actual owner or type")?;
        let captures = block.captures(self.context.types)?;
        let values = self
            .body
            .arguments
            .get(inputs.start as usize..inputs.end as usize)
            .ok_or("generator construction lost its evaluated captures")?;
        if values.len() != captures.len() {
            return Err("generator construction changed its capture count");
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
        if fields.len() <= values.len() {
            return Err("generator construction lost its state or capture frame");
        }
        for (index, &field) in fields.iter().enumerate() {
            let value = if let Some((input, value)) = index
                .checked_sub(1)
                .and_then(|i| values.get(i).map(|&v| (i, v)))
            {
                if (block.result == ty && captures.get(input) != Some(&field))
                    || self.body.values[value.0 as usize].ty != field
                {
                    return Err("generator construction changed its checked capture type");
                }
                self.value(value)?
            } else {
                let super::super::context::Representation::Scalar(native) =
                    self.context.representation(field)?
                else {
                    continue;
                };
                // Initialize the state and the existing scalar slots. The
                // authored body initializes aggregate slots before any read.
                let scalar = match native {
                    Type::F32 => self.builder.float(native, Literal::F32(0))?,
                    Type::F64 => self.builder.float(native, Literal::F64(0))?,
                    _ if native.is_integer() => self.builder.integer(native, 0)?,
                    _ => continue,
                };
                Selected::Runtime(scalar)
            };
            let offset = self.field_offset(&layout, 0, index)?;
            let target = self.offset(address, offset)?;
            self.write(Some(target), value, field)?;
        }
        Ok(Selected::Object(address))
    }
}
