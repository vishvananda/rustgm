//! Native reads and replacements of one checked SIMD lane.
use super::{
    Address, Convert, Lower, Scalar, Selected, SimdOperation, SimdSelection, Type, TypeId, View, ir,
};
use crate::sema::{compiler_items::checked_lane_index, values::Constant};

impl Lower<'_, '_, '_> {
    pub(super) fn indexed_lane(
        &mut self,
        selected: &SimdSelection,
        [input, index, replacement]: [ir::ValueId; 3],
        lane: TypeId,
        count: u64,
    ) -> Result<Selected, &'static str> {
        let immediate = selected
            .operation
            .lane_index_constant()
            .map(|message| self.immediate_lane(index, count, message))
            .transpose()?;
        let vector = self.input_type(input)?;
        let element = self.context.layout(lane)?;
        let storage = self.context.layout(vector)?;
        let ty = self.context.representation(lane)?.result();
        if element.size == 0
            || element
                .size
                .checked_mul(count)
                .is_none_or(|bytes| bytes > storage.size)
        {
            return Err("source SIMD lane storage does not fit its vector");
        }
        let source = self.vector_address(input)?;
        if matches!(selected.operation, SimdOperation::Extract { .. }) {
            let address =
                self.lane_address(source, index, immediate, element.size, element.align)?;
            return self.read_lane(address, lane, ty);
        }
        let destination = self
            .allocate(vector)?
            .ok_or("source SIMD insertion has no vector object")?;
        self.write(Some(destination), Selected::Object(source), vector)?;
        let address =
            self.lane_address(destination, index, immediate, element.size, element.align)?;
        let value = self.value(replacement)?;
        self.write(Some(address), value, lane)?;
        Ok(Selected::Object(destination))
    }

    fn read_lane(
        &mut self,
        source: Address,
        lane: TypeId,
        ty: Type,
    ) -> Result<Selected, &'static str> {
        if ty != Type::Void {
            return self.builder.load(ty, source.operand).map(Selected::Runtime);
        }
        // Object-backed scalar lanes (such as f16) retain their exact bits.
        let destination = self
            .allocate(lane)?
            .ok_or("SIMD lane has no object storage")?;
        self.write(Some(destination), Selected::Object(source), lane)?;
        Ok(Selected::Object(destination))
    }

    fn lane_address(
        &mut self,
        base: Address,
        index: ir::ValueId,
        immediate: Option<u64>,
        bytes: u64,
        align: u32,
    ) -> Result<Address, &'static str> {
        if let Some(lane) = immediate {
            return self.offset(base, lane * bytes);
        }
        // The dynamic forms require an in-bounds index from their unsafe caller.
        let index = self.value(index)?.runtime()?;
        let index = self.builder.convert(Convert::Zext, Type::I64, index)?;
        self.indexed(base, index, bytes, align)
    }

    fn immediate_lane(
        &self,
        index: ir::ValueId,
        count: u64,
        message: &'static str,
    ) -> Result<u64, &'static str> {
        let scalar = if let Some(ir::Value {
            kind: ir::Rvalue::Scalar(id),
            ..
        }) = self.body.values.get(index.0 as usize)
        {
            self.body.scalars.get(id.0 as usize).copied()
        } else {
            let constant = self.index_constant(index, message)?;
            match self.context.constants.view(constant)? {
                View::Scalar(scalar) => Some(scalar),
                _ => None,
            }
        };
        let Some(Scalar::Integer(bits)) = scalar else {
            return Err("source SIMD lane index is not an integer");
        };
        checked_lane_index(bits, count)
    }

    pub(super) fn index_constant(
        &self,
        index: ir::ValueId,
        message: &'static str,
    ) -> Result<Constant, &'static str> {
        let value = self
            .body
            .values
            .get(index.0 as usize)
            .ok_or("source SIMD index disappeared")?;
        let constants = self.context.constants;
        match value.kind {
            ir::Rvalue::InlineConstant(source) => constants.inline(source),
            ir::Rvalue::InlineInstance(instance) => constants.inline_instance(instance, value.ty),
            ir::Rvalue::Constant(definition) => constants.definition(definition),
            ir::Rvalue::AssociatedConstant(instance) => constants.associated(instance),
            _ => return Err(message),
        }
        .ok_or("source SIMD index constant was not evaluated")
    }
}
