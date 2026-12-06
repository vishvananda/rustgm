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
        let extent = lanes
            .count
            .checked_mul(8)
            .ok_or("SIMD address vector extent overflows")?;
        self.require_lane_storage(input_type, extent)?;
        self.require_lane_storage(output, extent)?;
        let input = self.vector_address(input)?;
        let offsets = if let Some(element) = lanes.element {
            let displacements_type = self.input_type(displacements)?;
            self.require_lane_storage(displacements_type, extent)?;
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
        self.for_each_lane(lanes.count, |lower, lane| {
            let from = lane.address(lower, input, source)?;
            let to = lane.address(lower, output, result)?;
            let value = lower.builder.load(source, from)?;
            let value = match operation {
                AddressOperation::Cast => value,
                AddressOperation::Expose | AddressOperation::Recover => {
                    lower.builder.copy(result, value)?
                }
                AddressOperation::Offset => {
                    let (indices, size) =
                        offsets.ok_or("SIMD offset lost its displacement lanes")?;
                    let index = lane.address(lower, indices, Type::I64)?;
                    let index = lower.builder.load(Type::I64, index)?;
                    super::super::Context::wrapping_offset_value(
                        &mut lower.builder,
                        value,
                        index,
                        size,
                    )?
                }
            };
            lower.builder.store(value, to)
        })?;
        Ok(Selected::Object(output))
    }
}
