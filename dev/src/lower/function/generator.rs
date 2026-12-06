//! Construction initializes the checked generator's dormant physical frame.
use super::{Lower, Selected, TypeId};
use crate::types::{Kind, Primitive};

impl Lower<'_, '_, '_> {
    pub(super) fn construct_generator(
        &mut self,
        source: crate::body::ir::NodeKey,
        ty: TypeId,
        inputs: crate::body::ir::ValueList,
    ) -> Result<Selected, &'static str> {
        let ledger = self.context.ledger;
        let block = ledger
            .generator_block(source)
            .filter(|generator| generator.result == ty)
            .ok_or("generator construction changed its actual authored source or type")?;
        let values = self
            .body
            .arguments
            .get(inputs.start as usize..inputs.end as usize)
            .ok_or("generator construction lost its evaluated captures")?;
        if values.len() != block.inputs.len() {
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
        let Some((&state, fields)) = fields.split_first() else {
            return Err("generator construction lost its physical fields");
        };
        if !matches!(
            types.kind(state),
            Some(Kind::Primitive(
                Primitive::U8 | Primitive::U16 | Primitive::U32
            ))
        ) {
            return Err("generator construction requires its actual state discriminant");
        }
        let address = self
            .allocate(ty)?
            .ok_or("generator construction lost its frame address")?;
        let layout = self.context.layout(ty)?;
        if fields.len() < values.len() {
            return Err("generator construction lost its capture frame");
        }
        let state_offset = self.field_offset(&layout, 0, 0)?;
        let state_address = self.offset(address, state_offset)?;
        let native_state = super::super::context::representation(types, state)?;
        let dormant = self.builder.integer(native_state, 0)?;
        self.builder.store(dormant, state_address.operand)?;
        // Only captures are initialized at construction. The authored state
        // transitions initialize each suspended binding before a read.
        for (index, (&field, &value)) in fields.iter().zip(values).enumerate() {
            if block.inputs[index].ty != field || self.body.values[value.0 as usize].ty != field {
                return Err("generator construction changed its checked capture type");
            }
            let offset = self.field_offset(&layout, 0, index + 1)?;
            let target = self.offset(address, offset)?;
            let value = self.value(value)?;
            self.write(Some(target), value, field)?;
        }
        Ok(Selected::Object(address))
    }
}
