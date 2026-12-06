//! Lower thin SIMD addresses using the scalar pointer representation.
use super::{AddressLanes, AddressOperation, Lower, Selected, Type, TypeId, ir};

impl Lower<'_, '_, '_> {
    pub(super) fn vector_addresses(
        &mut self,
        lanes: AddressLanes,
        output: TypeId,
        [input, displacements]: [ir::ValueId; 2],
        operation: AddressOperation,
    ) -> Result<Selected, &'static str> {
        let source = self.context.representation(lanes.source)?.result();
        let result = self.context.representation(lanes.result)?.result();
        let input_type = self.input_type(input)?;
        self.require_lane_storage(input_type, lanes.count * 8)?;
        self.require_lane_storage(output, lanes.count * 8)?;
        let input = self.vector_address(input)?;
        let offsets = if let Some(element) = lanes.element {
            let displacements_type = self.input_type(displacements)?;
            self.require_lane_storage(displacements_type, lanes.count * 8)?;
            Some((
                self.vector_address(displacements)?,
                self.context.layout(element)?.size,
            ))
        } else {
            None
        };
        let output = self
            .allocate(output)?
            .ok_or("SIMD addresses lost their result storage")?;
        for lane in 0..lanes.count {
            let offset = lane * 8;
            let from = self.offset(input, offset)?;
            let to = self.offset(output, offset)?;
            let value = self.builder.load(source, from.operand)?;
            let value = match operation {
                AddressOperation::Cast => value,
                AddressOperation::Expose | AddressOperation::Recover => {
                    self.builder.copy(result, value)?
                }
                AddressOperation::Offset => {
                    let (indices, size) =
                        offsets.ok_or("SIMD offset lost its displacement lanes")?;
                    let index = self.offset(indices, offset)?;
                    let index = self.builder.load(Type::I64, index.operand)?;
                    super::super::Context::wrapping_offset_value(
                        &mut self.builder,
                        value,
                        index,
                        size,
                    )?
                }
            };
            self.builder.store(value, to.operand)?;
        }
        Ok(Selected::Object(output))
    }
}
