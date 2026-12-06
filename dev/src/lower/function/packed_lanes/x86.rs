//! Direct LLVM x86 calls retain their target-specific operand contracts.
use super::{Lower, Primitive, Selected, Type, TypeId, Value, ir};
use crate::{
    lowir::{
        program::Terminator,
        vocabulary::{Binary, Convert, Predicate},
    },
    resolve::model::DefId,
    sema::model::Cast,
    support::{
        linkage::{Linkage, Naming},
        llvm_symbols::Operation,
    },
    types::{Kind, aggregate::SimdShape, callable::Convention, instance::Instance},
};

impl Lower<'_, '_, '_> {
    pub(in crate::lower::function) fn x86_intrinsic(
        &mut self,
        instance: Instance,
        signature: TypeId,
        arguments: ir::ValueList,
        result: TypeId,
    ) -> Result<Option<Selected>, &'static str> {
        let types = self.context.types;
        let Some(Kind::Function {
            bound_regions: 0,
            parameters,
            result: declared_result,
            unsafe_: true,
            convention: Convention::UNADJUSTED,
        }) = types.kind(signature)
        else {
            return Ok(None);
        };
        let Some(Kind::FunctionItem { item, .. }) = types.kind(instance.ty()) else {
            return Ok(None);
        };
        let Some(registry) = self.context.foreign else {
            return Ok(None);
        };
        let Some(function) = registry.function(DefId(item.0)) else {
            return Ok(None);
        };
        if function.linkage != Linkage::Import
            || !matches!(function.naming, Naming::Exact(id) if registry.names().llvm(id)
                .is_some_and(|intrinsic| intrinsic.operation == Operation::Avx2GatherI32x8))
        {
            return Ok(None);
        }
        let i8_type = TypeId::primitive(Primitive::I8);
        let Some(&[source, base, offsets, mask, scale]) = types.list(parameters) else {
            return Err("LLVM AVX2 gather needs its five checked inputs");
        };
        if function.signature != signature
            || declared_result != result
            || [source, offsets, mask] != [result; 3]
            || scale != i8_type
            || types.kind(base)
                != Some(Kind::Pointer {
                    mutable: false,
                    pointee: i8_type,
                })
            || self.context.aggregates.simd_shape(types, result)?
                != (SimdShape::Ready {
                    lane: TypeId::primitive(Primitive::I32),
                    count: 8,
                })
        {
            return Err("LLVM AVX2 gather differs from its actual i32x8 signature");
        }
        let Some(&inputs) = self
            .body
            .arguments
            .get(arguments.start as usize..arguments.end as usize)
            .and_then(|arguments| <&[ir::ValueId; 5]>::try_from(arguments).ok())
        else {
            return Err("LLVM AVX2 gather omitted an evaluated input");
        };
        self.avx2_gather_i32(inputs, result).map(Some)
    }

    fn avx2_gather_i32(
        &mut self,
        [source, base, offsets, mask, scale]: [ir::ValueId; 5],
        result: TypeId,
    ) -> Result<Selected, &'static str> {
        let scale = self.avx2_gather_scale(scale)?;
        let scale = self.builder.integer(Type::I64, scale)?;
        let base = self.value(base)?.runtime()?;
        let source = self.vector_address(source)?;
        let offsets = self.vector_address(offsets)?;
        let masks = self.vector_address(mask)?;
        let output = self
            .allocate(result)?
            .ok_or("LLVM AVX2 gather lost its result storage")?;
        self.write(Some(output), Selected::Object(source), result)?;
        let zero = self.builder.integer(Type::I32, 0)?;
        self.for_each_lane(8, |lower, lane| {
            let mask = lane.address(lower, masks, Type::I32)?;
            let mask = lower.builder.load(Type::I32, mask)?;
            let enabled = lower.builder.compare(Predicate::Lt, mask, zero)?;
            let active = lower.builder.block()?;
            let next = lower.builder.block()?;
            lower.builder.terminate(Terminator::Branch {
                condition: enabled.operand,
                yes: active,
                no: next,
            })?;
            lower.builder.enter(active)?;
            let offset = lane.address(lower, offsets, Type::I32)?;
            let offset = lower.builder.load(Type::I32, offset)?;
            let gathered = lower.avx2_gather_lane(base, offset, scale)?;
            let result = lane.address(lower, output, Type::I32)?;
            lower.builder.store(gathered, result)?;
            lower.builder.terminate(Terminator::Jump(next))?;
            lower.builder.enter(next)
        })?;
        Ok(Selected::Object(output))
    }

    fn avx2_gather_lane(
        &mut self,
        base: Value,
        offset: Value,
        scale: Value,
    ) -> Result<Value, &'static str> {
        let offset = self.builder.convert(Convert::Sext, Type::I64, offset)?;
        let offset = self.builder.binary(Binary::Mul, offset, scale)?;
        let address = self.builder.index(Type::U8, base, offset)?;
        self.builder.load(Type::I32, address.operand)
    }

    fn avx2_gather_scale(&self, scale: ir::ValueId) -> Result<u128, &'static str> {
        let value = self.value(scale)?.runtime()?;
        let mut bits = self.builder.integer_bits(value);
        if bits.is_none()
            && let ir::Rvalue::Cast {
                kind: Cast::IntegerToInteger,
                operand,
                ..
            } = self.body.values[scale.0 as usize].kind
        {
            bits = self.builder.integer_bits(self.value(operand)?.runtime()?);
        }
        match bits.map(|bits| bits & 0xff) {
            Some(scale @ (1 | 2 | 4 | 8)) => Ok(scale),
            _ => Err("LLVM AVX2 gather requires an immediate scale of 1, 2, 4 or 8"),
        }
    }
}
