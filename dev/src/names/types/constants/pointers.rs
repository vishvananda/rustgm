use super::{Evaluation, Operation, Shape, Site, Syntax, TypeId, UnaryOp, Value};
use crate::names::types::FactResult;
use crate::names::types::constants::pop_value;
use crate::source::Missing;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::names::types) enum PointerAddress {
    Absolute(u64),
    Referent(u32),
    Subslice { referent: u32, first: u64 },
    TypeIdentity { reflected: TypeId, bits: u64 },
    Vtable { concrete: TypeId, object: TypeId },
}

impl PointerAddress {
    pub(in crate::names::types) fn referent(self) -> Option<u32> {
        match self {
            Self::Absolute(_) | Self::TypeIdentity { .. } | Self::Vtable { .. } => None,
            Self::Referent(id) | Self::Subslice { referent: id, .. } => Some(id),
        }
    }
}

#[derive(Clone, Copy)]
pub(in crate::names::types) struct ConstantPointer {
    pub(in crate::names::types) address: PointerAddress,
    // The typed pointee determines whether this is a sequence length or the
    // concrete tail type used to derive an object-table relocation.
    pub(in crate::names::types) metadata: u64,
}

#[cfg(test)]
const _: () = assert!(std::mem::size_of::<ConstantPointer>() == 24);

impl Evaluation<'_, '_> {
    pub(super) fn readdressed_pointer(&self, site: Site, mut operand: Site) -> Option<Site> {
        if !matches!(
            self.operations.get(&site),
            Some(Operation::RawAddress {
                readdress: true,
                ..
            })
        ) {
            return None;
        }
        loop {
            operand = match self.checker.syntax(operand) {
                Syntax::Group(inner)
                | Syntax::Attributed(_, _, inner)
                | Syntax::Expansion(_, Some(inner)) => operand.child(inner),
                Syntax::Unary(UnaryOp::Deref, pointer) => return Some(operand.child(pointer)),
                _ => unreachable!(),
            };
        }
    }

    pub(super) fn absolute_pointer(&mut self, address: u64) {
        self.push_pointer(ConstantPointer {
            address: PointerAddress::Absolute(address),
            metadata: 0,
        });
    }

    pub(super) fn constant_pointer(&mut self, address: ConstantPointer) -> Value {
        self.products
            .storage(self.active.is_empty() && !self.retaining_promotion)
            .pointer(address)
    }

    fn push_pointer(&mut self, address: ConstantPointer) {
        let value = self.constant_pointer(address);
        self.values.push(value);
    }

    pub(super) fn convert_pointer(&mut self, source: TypeId, target: TypeId) -> FactResult<()> {
        let value = pop_value(&mut self.values)?;
        let pointer = self.convert_pointer_value(source, target, value)?;
        self.values.push(pointer);
        Ok(())
    }

    pub(super) fn reborrow_pointer_metadata(&mut self, original: Value, borrowed: Value) -> Value {
        if let (Value::Pointer(pointer), Value::Reference(reference)) = (original, borrowed) {
            let pointer_value = self.products.pointer(pointer);
            if matches!(pointer_value.address, PointerAddress::Referent(previous) if previous == reference)
            {
                original
            } else {
                // Preserve wide-pointer metadata for a shortened or shared
                // view of storage whose referent has just been reborrowed.
                self.constant_pointer(ConstantPointer {
                    address: PointerAddress::Referent(reference),
                    ..pointer_value
                })
            }
        } else {
            borrowed
        }
    }

    pub(super) fn convert_pointer_value(
        &mut self,
        source: TypeId,
        target: TypeId,
        value: Value,
    ) -> FactResult<Value> {
        let typed = &self.checker.typed;
        let (Shape::Pointer(_, from) | Shape::Reference(_, _, from)) = typed.types.get(source)
        else {
            unreachable!();
        };
        let (Shape::Pointer(_, to) | Shape::Reference(_, _, to)) = typed.types.get(target) else {
            unreachable!()
        };
        let target_wide = !typed.types.sized(to);
        let source_wide = !typed.types.sized(from);
        if source_wide == target_wide {
            // A cast from a slice to a struct with a slice tail preserves
            // the element count. The prefix can extend the resulting view
            // beyond its allocation even if no field is read.
            if target_wide
                && from != to
                && matches!(typed.types.get(to), Shape::Aggregate(..))
                && let Value::Pointer(id) = value
                && matches!(
                    self.products.pointer(id).address,
                    PointerAddress::Subslice { .. }
                )
            {
                self.lifetimes.has_transient_borrows = true;
            }
            return Ok(value);
        }
        let metadata = if target_wide {
            if matches!(
                typed.aggregates.storage_tail(&typed.types, to),
                Some(Shape::Object(..))
            ) {
                typed
                    .aggregates
                    .object_storage_source(&typed.types, from, to)
                    .ok_or(Missing("object storage source"))?
                    .index() as u64
            } else {
                typed
                    .aggregates
                    .tail_array_length(&typed.types, from)
                    .ok_or(Missing("unsized tail length"))?
            }
        } else {
            0
        };
        let address = match value {
            Value::Reference(id) => PointerAddress::Referent(id),
            // A thin pointer to the start of a shortened view addresses
            // its referent's first element.
            Value::Pointer(id) => match self.products.pointer(id).address {
                PointerAddress::Subslice { referent, first: 0 } if !target_wide => {
                    PointerAddress::Referent(referent)
                }
                address => address,
            },
            _ => unreachable!("expected a constant pointer"),
        };
        Ok(self.constant_pointer(ConstantPointer { address, metadata }))
    }
}
