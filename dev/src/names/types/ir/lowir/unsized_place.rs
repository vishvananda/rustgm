use super::super::LocalId;
use super::{Address, Body, Builder, HashMap, Lower, Memory, Operand, Place, Ty, TypeId, ValueId};
use crate::names::types::ir::lowir::LowerResult;
use crate::source::Missing;

#[derive(Default)]
pub(super) struct Operands {
    parameters: HashMap<LocalId, u32>,
    moves: HashMap<ValueId, Address>,
}

impl Operands {
    pub(super) fn clear(&mut self) {
        self.parameters.clear();
        self.moves.clear();
    }
}

impl Lower<'_> {
    pub(super) fn unsized_metadata_type(&self, ty: TypeId) -> Ty {
        if self.object_storage_tail(ty).is_some() {
            Ty::Ptr
        } else {
            Ty::I64
        }
    }

    pub(super) fn bind_unsized_parameter(&mut self, local: LocalId, parameter: u32) {
        let operands = self.unsized_operands.get_or_insert_with(Box::default);
        operands.parameters.insert(local, parameter);
    }

    pub(super) fn unsized_parameter_address(&self, local: LocalId, ty: TypeId) -> Option<Address> {
        let &parameter = self.unsized_operands.as_ref()?.parameters.get(&local)?;
        Some(Address {
            memory: Memory::Pointer(Operand::parameter(parameter)),
            align: self.pointee_alignment(ty),
            metadata: Some(Operand::parameter(parameter + 1)),
        })
    }

    pub(super) fn move_unsized(
        &mut self,
        body: &Body,
        value: ValueId,
        place: Place,
        build: &mut Builder,
    ) -> LowerResult<()> {
        // Keep the address evaluated at the move site so later arguments
        // cannot change the base or the metadata used by the call.
        let source = self.require_address(body, place, build)?;
        let operands = self.unsized_operands.get_or_insert_with(Box::default);
        operands.moves.insert(value, source);
        Ok(())
    }

    pub(super) fn moved_unsized_address(&self, value: ValueId) -> Option<Address> {
        self.unsized_operands.as_ref()?.moves.get(&value).copied()
    }

    pub(super) fn unsized_call_operands(
        &self,
        value: ValueId,
        build: &mut Builder,
    ) -> LowerResult<[Operand; 2]> {
        let address = self
            .moved_unsized_address(value)
            .ok_or(Missing("moved unsized argument address"))?;
        Ok([
            build.memory_address(address.memory),
            address.metadata.ok_or(Missing("wide pointer metadata"))?,
        ])
    }
}
