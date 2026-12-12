//! Typed scalar operations and reified shims use the existing volatile vocabulary.
mod atomic;
mod counted;
mod fill;
mod memory;
mod offsets;
mod overlapping;
mod swap_memory;
mod trap;
mod unqualified;
mod volatile;
use super::context::{Context, Representation};
use crate::{
    lowir::{
        builder::Builder,
        program::{Operand, SymbolId, Terminator, Value},
        vocabulary::Type,
    },
    resolve::model::DefId,
    support::intrinsics::{Intrinsic, Safety},
    types::{Kind, Primitive, TypeId, callable::Convention, instance::Instance},
};
pub(super) use volatile::copy_volatile_image;

/// A coarse runaway guard: one program's shims are its distinct intrinsic
/// instances, and a whole-graph build demands many thousands of them.
const SHIM_LIMIT: usize = 1 << 20;

impl Context<'_> {
    /// Room for one more intrinsic shim.
    pub(super) fn reserve_shim(&self) -> Result<(), &'static str> {
        if self.intrinsic_symbols.len() >= SHIM_LIMIT {
            return Err("intrinsic shims exceed their whole-graph runaway limit");
        }
        Ok(())
    }
    pub(super) fn intrinsic_type(
        &mut self,
        intrinsic: Intrinsic,
        instance: Instance,
    ) -> Result<Representation, &'static str> {
        let Some(Kind::FunctionItem {
            item, signature, ..
        }) = self.types.kind(instance.ty())
        else {
            return Err("intrinsic requires a canonical function item");
        };
        if self.intrinsics.identify(DefId(item.0)) != Some(intrinsic) {
            return Err("intrinsic identity differs from its selected callable");
        }
        let Some(Kind::Function {
            parameters,
            result,
            unsafe_,
            convention,
            ..
        }) = self.types.kind(signature)
        else {
            return Err("intrinsic has no selected callable signature");
        };
        if unsafe_ != (intrinsic.descriptor().safety == Safety::Unsafe)
            || convention != Convention::RUST
        {
            return Err("intrinsic callable permissions differ from its descriptor");
        }
        if intrinsic.is_atomic() {
            return self
                .atomic_type(intrinsic, parameters, result)
                .map(Representation::Scalar);
        }
        let parameters = self
            .types
            .list(parameters)
            .ok_or("missing intrinsic parameters")?;
        let Some(Kind::Pointer { mutable, pointee }) =
            parameters.first().and_then(|&ty| self.types.kind(ty))
        else {
            return Err("volatile intrinsic requires a raw pointer");
        };
        if intrinsic.is_pointer_offset() {
            if parameters.len() != 2
                || result != parameters[0]
                || parameters[1] != TypeId::primitive(Primitive::Usize)
                || mutable != (intrinsic == Intrinsic::MutPointerAdd)
            {
                return Err("pointer add signature mismatch");
            }
            return Ok(Representation::Scalar(Type::Ptr));
        }
        if intrinsic.is_fill() {
            if !mutable
                || parameters.len() != 3
                || result != TypeId::UNIT
                || parameters[1] != TypeId::primitive(Primitive::U8)
                || parameters[2] != TypeId::primitive(Primitive::Usize)
            {
                return Err("pointer byte fill signature mismatch");
            }
            return self.memory_type(pointee);
        }
        if intrinsic.is_counted_memory() {
            if mutable
                || parameters.len() != 3
                || result != TypeId::UNIT
                || parameters[2] != TypeId::primitive(crate::types::Primitive::Usize)
                || !matches!(self.types.kind(parameters[1]), Some(Kind::Pointer { mutable: true, pointee: target }) if target == pointee)
            {
                return Err("counted pointer memory operation signature mismatch");
            }
            return self.memory_type(pointee);
        }
        let writing = intrinsic.writes_pointer();
        if mutable != writing
            || parameters.len() != if writing { 2 } else { 1 }
            || writing && (parameters[1] != pointee || result != TypeId::UNIT)
            || !writing && result != pointee
        {
            return Err("volatile intrinsic parameter or result type mismatch");
        }
        self.memory_type(pointee)
    }
    pub(super) fn demand_intrinsic(
        &mut self,
        intrinsic: Intrinsic,
        instance: Instance,
    ) -> Result<SymbolId, &'static str> {
        if let Some(symbol) = self.intrinsic_symbols.get(&instance) {
            return Ok(*symbol);
        }
        self.reserve_shim()?;
        let representation = self.intrinsic_type(intrinsic, instance)?;
        let Some(Kind::FunctionItem { signature, .. }) = self.types.kind(instance.ty()) else {
            return Err("intrinsic shim requires a function item");
        };
        let signature = self.signature(signature)?;
        let body = if intrinsic.is_pointer_offset() {
            self.pointer_offset_body(instance)?
        } else if intrinsic.is_fill() {
            Self::fill_memory_body(representation)?
        } else if intrinsic.is_counted_memory() {
            Self::counted_memory_body(intrinsic, representation)?
        } else if intrinsic.is_memory() {
            Self::memory_body(intrinsic, representation)?
        } else if intrinsic.is_volatile() {
            Self::volatile_body(intrinsic, representation)?
        } else {
            self.atomic_body(intrinsic, instance)?
        };
        // The instance key is private to the type store. Number emitted
        // helpers by first demand, independent of unrelated interned types.
        let symbol = self.output.internal_function(
            self.internal_name(format!(
                "rg.intrinsic.{}.t{}",
                intrinsic.name(),
                self.intrinsic_symbols.len()
            ))?,
            signature,
        )?;
        self.output.define(symbol, body)?;
        self.intrinsic_symbols.insert(instance, symbol);
        Ok(symbol)
    }
}
