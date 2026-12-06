//! Function and pointer object entries are mechanical forwarding after source proof.
use super::{Context, Representation, parameters};
use crate::support::hash::HashMap;
use crate::{
    lowir::{
        builder::Builder,
        program::{Operand, SymbolId, Terminator},
        vocabulary::Type,
    },
    sema::vtable_plans::{Callable, Operator, ShapeId},
    support::call_traits::CallTrait,
    types::{Kind, TypeId, instance::Instance},
};

#[derive(Default)]
pub(in crate::lower) struct Callables {
    entries: HashMap<(Callable, Option<CallTrait>), SymbolId>,
    once_entries: HashMap<(TypeId, SymbolId), SymbolId>,
    pub(super) members: HashMap<crate::sema::vtable_plans::Member, SymbolId>,
    calls: HashMap<(ShapeId, u32, u32), SymbolId>,
}
impl Context<'_> {
    pub(in crate::lower) fn object_operator(
        &mut self,
        operator: Operator,
    ) -> Result<SymbolId, &'static str> {
        let abi = self.signature(operator.execution)?;
        let key = (
            operator.call.shape,
            operator.call.slot,
            operator.dereferences,
        );
        if let Some(symbol) = self
            .object_callables
            .as_ref()
            .and_then(|s| s.calls.get(&key))
        {
            let selected = self
                .output
                .symbols
                .get(symbol.0 as usize)
                .ok_or("missing shared object callable entry")?
                .signature;
            if !self.output.compatible(abi, selected)? {
                return Err("object callable slot has incompatible physical signatures");
            }
            return Ok(*symbol);
        }
        let index = self.object_callables.as_ref().map_or(0, |s| s.calls.len());
        let symbol = self.emit_virtual(
            operator.execution,
            operator.call,
            operator.dereferences,
            format!("rg.callable.virtual.{index}"),
            false,
        )?;
        self.object_callables
            .get_or_insert_with(Default::default)
            .calls
            .insert(key, symbol);
        Ok(symbol)
    }

    pub(in crate::lower) fn callable_target(
        &mut self,
        target: Callable,
        kind: CallTrait,
    ) -> Result<SymbolId, &'static str> {
        let tracked = match self.types.kind(target.concrete) {
            Some(Kind::FunctionItem { item, .. }) => self
                .constants
                .caller_tracking(crate::resolve::model::DefId(item.0))?,
            _ => false,
        };
        let key = (target, tracked.then_some(kind));
        if let Some(symbol) = self
            .object_callables
            .as_ref()
            .and_then(|s| s.entries.get(&key))
        {
            return Ok(*symbol);
        }
        let Some(Kind::Function { result, .. }) = self.types.kind(target.signature) else {
            return Err("object callable target lacks its signature");
        };
        let receiver_index = usize::from(matches!(
            self.representation(result)?,
            Representation::Object(_)
        ));
        let entry = self.signature(target.execution)?;
        let signature = self.caller_signature(target.signature, tracked)?;
        let index = self
            .object_callables
            .as_ref()
            .map_or(0, |s| s.entries.len());
        let symbol = self.output.declare(
            self.internal_name(format!("rg.callable.target.{index}"))?,
            entry,
            false,
        )?;
        let mut builder = Builder::default();
        let block = builder.block()?;
        builder.enter(block)?;
        let mut arguments = parameters(&self.output, entry)?;
        if receiver_index >= arguments.len() {
            return Err("object callable target lacks its ABI receiver");
        }
        let receiver = arguments.remove(receiver_index);
        let callee = match self.types.kind(target.concrete) {
            Some(Kind::FunctionItem { .. }) => {
                Operand::Symbol(self.demand(Instance::new(self.types, target.concrete)?)?)
            }
            Some(Kind::Closure {
                environment: TypeId::UNIT,
                ..
            }) => Operand::Symbol(self.demand_closure(target.concrete)?),
            Some(Kind::Function { .. }) => builder.load(Type::Ptr, receiver.operand)?.operand,
            _ => return Err("object callable target requires a checked captured adapter"),
        };
        if tracked {
            let location = self.constants.invocation_location(kind)?;
            let global = self.caller_location_global(location)?;
            arguments.push(builder.address(Operand::Global(global))?);
        }
        let native = self.output.scalar_signature(signature)?;
        let result = builder.call(signature, native.result, callee, &arguments)?;
        builder.terminate(if native.noreturn {
            Terminator::Unreachable
        } else {
            Terminator::Return(result)
        })?;
        self.output.define(symbol, builder.finish()?)?;
        self.object_callables
            .get_or_insert_with(Default::default)
            .entries
            .insert(key, symbol);
        Ok(symbol)
    }

    /// Adapt a by-value captured `FnOnce` entry to the pointer-receiving vtable slot ABI.
    pub(in crate::lower) fn demand_captured_once(
        &mut self,
        concrete: TypeId,
        entry: crate::sema::vtable_plans::Captured,
    ) -> Result<SymbolId, &'static str> {
        let target = self.demand_captured(entry)?;
        let load_ty = match self.representation(concrete)? {
            Representation::Object(_) => return Ok(target),
            Representation::Scalar(Type::Void) => None,
            Representation::Scalar(ty) => Some(ty),
            Representation::ScalarObject(storage) => Some(storage.ty),
        };
        let key = (concrete, target);
        if let Some(&symbol) = self
            .object_callables
            .as_ref()
            .and_then(|s| s.once_entries.get(&key))
        {
            return Ok(symbol);
        }
        let Some(Kind::Function { result, .. }) = self.types.kind(entry.execution) else {
            return Err("captured FnOnce entry lacks its execution signature");
        };
        let receiver_index = usize::from(matches!(
            self.representation(result)?,
            Representation::Object(_)
        ));
        let target_sig = self
            .output
            .symbols
            .get(target.0 as usize)
            .ok_or("missing captured FnOnce target symbol")?
            .signature;
        let (target_result, target_noreturn) = {
            let native = self.output.scalar_signature(target_sig)?;
            (native.result, native.noreturn)
        };
        let mut slot_params = self.output.parameters(target_sig)?.to_vec();
        if load_ty.is_some() {
            let slot = slot_params
                .get_mut(receiver_index)
                .ok_or("captured FnOnce target lacks its scalar receiver")?;
            *slot = Type::Ptr;
        } else {
            if receiver_index > slot_params.len() {
                return Err("captured FnOnce target lacks its sret slot");
            }
            slot_params.insert(receiver_index, Type::Ptr);
        }
        let slot_sig = self
            .output
            .signature(&slot_params, target_result, target_noreturn)?;
        let index = self
            .object_callables
            .as_ref()
            .map_or(0, |s| s.once_entries.len());
        let symbol = self.output.declare(
            self.internal_name(format!("rg.callable.once.{index}"))?,
            slot_sig,
            false,
        )?;
        let mut builder = Builder::default();
        let block = builder.block()?;
        builder.enter(block)?;
        let mut arguments = parameters(&self.output, slot_sig)?;
        if let Some(ty) = load_ty {
            let pointer = *arguments
                .get(receiver_index)
                .ok_or("captured FnOnce slot lacks its receiver pointer")?;
            arguments[receiver_index] = builder.load(ty, pointer.operand)?;
        } else {
            arguments.remove(receiver_index);
        }
        let value = builder.call(
            target_sig,
            target_result,
            Operand::Symbol(target),
            &arguments,
        )?;
        builder.terminate(if target_noreturn {
            Terminator::Unreachable
        } else {
            Terminator::Return(value)
        })?;
        self.output.define(symbol, builder.finish()?)?;
        self.object_callables
            .get_or_insert_with(Default::default)
            .once_entries
            .insert(key, symbol);
        Ok(symbol)
    }
}
