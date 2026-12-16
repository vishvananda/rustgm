use crate::names::types::ir::lowir::LowerResult;
use crate::source::Missing;
use crate::source::output_index;
use std::hash::BuildHasher;

use super::model::{Binary, Cmp, ConstantData, ConstantObject, Convert};
use super::{
    Body, Builder, End, Lower, Memory, Operand, Place, Ty, TypeId, ValueId, model, references,
};

pub(super) const WORD_DATA_MIN: u64 = 32;

fn bytes(constants: &[ConstantObject], id: u32) -> &[u8] {
    let ConstantData::Bytes(bytes) = &constants[id as usize].data else {
        unreachable!()
    };
    bytes
}

impl Lower<'_> {
    fn text_object(&mut self, text: u32) -> LowerResult<(u32, usize)> {
        let bytes = self.source.text.get(text);
        Ok((self.text_storage(bytes)?, bytes.len()))
    }

    pub(super) fn text_storage(&mut self, text: &[u8]) -> LowerResult<u32> {
        let constants = &mut self.program.constants;
        let hash = self.text_hash.hash_one(text);
        if let Some(&id) = self
            .text_indices
            .find(hash, |&id| bytes(constants, id) == text)
        {
            return Ok(id);
        }
        let id = output_index(constants.len())?;
        let size = text.len().max(1) as u64;
        constants.push(ConstantObject {
            size,
            align: if size >= WORD_DATA_MIN { 8 } else { 1 },
            data: ConstantData::Bytes(text.into()),
            needs_fixup: false,
            mutable: false,
        });
        self.text_indices.insert_unique(hash, id, |&id| {
            self.text_hash.hash_one(bytes(constants, id))
        });
        Ok(id)
    }

    pub(super) fn text_literal(
        &mut self,
        id: ValueId,
        ty: TypeId,
        text: u32,
        build: &mut Builder,
    ) -> LowerResult<Option<Operand>> {
        let (index, length) = self.text_object(text)?;
        let pointer = build.global_address(index);
        if !self.wide_reference(ty) {
            return Ok(Some(pointer));
        }
        let slot = build.object(16, 8);
        self.objects.insert(id, slot);
        let length = build.int(length as u128);
        references::store_wide(slot, pointer, length, build);
        Ok(None)
    }

    pub(super) fn test_text(
        &mut self,
        body: &Body,
        place: Place,
        text: u32,
        build: &mut Builder,
    ) -> LowerResult<Operand> {
        let source = self
            .address(body, place, build)?
            .ok_or(Missing("addressable place"))?;
        let (data, length) = self.text_object(text)?;
        let size = build.int(length as u128);
        let same_length = build.cmp(
            model::Cmp::Eq,
            Ty::I64,
            source.metadata.ok_or(Missing("wide pointer metadata"))?,
            size,
        );
        if length == 0 {
            return Ok(build.convert(Convert::Trunc, Ty::I1, Ty::I64, same_length));
        }
        let actual = build.memory_address(source.memory);
        let expected = build.global_address(data);
        let index_slot = build.slot(Ty::I64);
        let result = build.slot(Ty::I1);
        let zero = build.int(0);
        let one = build.int(1);
        build.store(Ty::I64, zero, index_slot);
        build.store(Ty::I1, zero, result);
        let compare = build.allocate_block();
        let advance = build.allocate_block();
        let matched = build.allocate_block();
        let done = build.allocate_block();
        build.end(End::Branch(same_length, compare, done));
        build.current = compare;
        let index = build.load(Ty::I64, index_slot);
        let a = build.byte_index(actual, index);
        let b = build.byte_index(expected, index);
        let a = build.load_memory(Ty::U8, Memory::Pointer(a));
        let b = build.load_memory(Ty::U8, Memory::Pointer(b));
        let equal = build.cmp(Cmp::Eq, Ty::U8, a, b);
        build.end(End::Branch(equal, advance, done));
        build.current = advance;
        let next = build.binary(Binary::Add, Ty::I64, index, one);
        build.store(Ty::I64, next, index_slot);
        let complete = build.cmp(Cmp::Eq, Ty::I64, next, size);
        build.end(End::Branch(complete, matched, compare));
        build.current = matched;
        build.store(Ty::I1, one, result);
        build.end(End::Jump(done));
        build.current = done;
        Ok(build.load(Ty::I1, result))
    }
}
