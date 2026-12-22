//! Eliminate a redundant direct call in an imported generic wrapper.
//! Keep the wrapper itself for reified uses. The check runs after dispatch,
//! ABI selection, and drop elaboration, so forwarding cannot skip an
//! observable operation introduced by specialization.

use super::{
    Callee, DefId, End, Function, HashMap, Inst, Memory, Operand, OperandKind, Program,
    ResultStorage, SignatureId, Symbol, Ty,
};
use crate::names::types::store::CodegenHints;

#[derive(Default)]
struct Transfers {
    slots: [Option<(Ty, Operand)>; 16],
    temps: [Option<Operand>; 32],
}

impl Transfers {
    fn origin(&self, value: Operand) -> Option<Operand> {
        match value.kind() {
            OperandKind::Temporary(i) => *self.temps.get(i as usize)?,
            OperandKind::Parameter(_) => Some(value),
            _ => None,
        }
    }

    fn step(&mut self, instruction: &Inst, body: &Function) -> Option<()> {
        match *instruction {
            Inst::Store(ty, value, Memory::Slot(slot)) => {
                let source = self.origin(value)?;
                *self.slots.get_mut(slot.index() as usize)? = Some((ty, source));
            }
            Inst::Load(out, ty, Memory::Slot(slot)) => {
                let (stored, source) = (*self.slots.get(slot.index() as usize)?)?;
                if stored != ty {
                    return None;
                }
                self.define(out, source)?;
            }
            Inst::CopyObj(i) => {
                let copy = &body.copies[i as usize];
                let (OperandKind::Slot(src), OperandKind::Slot(dst)) =
                    (copy.source.kind(), copy.target.kind())
                else {
                    return None;
                };
                let (ty, value) = (*self.slots.get(src as usize)?)?;
                if u64::from(ty.width()) != copy.size.checked_mul(8)? {
                    return None;
                }
                *self.slots.get_mut(dst as usize)? = Some((ty, value));
            }
            _ => return None,
        }
        Some(())
    }

    fn define(&mut self, out: Operand, value: Operand) -> Option<()> {
        let OperandKind::Temporary(i) = out.kind() else {
            return None;
        };
        *self.temps.get_mut(i as usize)? = Some(value);
        Some(())
    }
}

impl Function {
    fn relay(&self) -> Option<Symbol> {
        if self.hints.0 != CodegenHints::INLINE
            || self.insts.len() > 32
            || self.calls.len() != 1
            || self.blocks.len() != 1
        {
            return None;
        }
        let call = &self.calls[0];
        let Callee::Direct(target @ Symbol::Rust(_)) = call.callee else {
            return None;
        };
        let End::Return(Some(result)) = self.blocks[0].terminator else {
            return None;
        };
        let mut values = Transfers::default();
        let mut returned = None;
        for inst in &self.insts {
            if let Inst::Call(Some(out), 0) = *inst {
                for (i, &arg) in self.args.iter().enumerate() {
                    if !matches!(values.origin(arg)?.kind(), OperandKind::Parameter(n) if n as usize == i)
                    {
                        return None;
                    }
                }
                values.define(out, out)?;
                returned = Some(out);
            } else {
                values.step(inst, self)?;
            }
        }
        (values.origin(result)? == returned?).then_some(target)
    }
}

impl Program {
    // Signatures are cached by Rust type. Separate substitutions (including
    // erased lifetimes) can have distinct IDs and the same concrete ABI.
    fn relay_abi(&self, source: SignatureId, target: SignatureId) -> bool {
        let a = &self.signatures[source.index()];
        let b = &self.signatures[target.index()];
        !a.variadic
            && !b.variadic
            && !a.never
            && !b.never
            && !a.foreign_wide_float
            && !b.foreign_wide_float
            && !matches!(a.result_storage, ResultStorage::Indirect(_))
            && a.result_storage == b.result_storage
            && a.result != Ty::Object
            && a.result == b.result
            && !self.params(a).contains(&Ty::Object)
            && self.params(a) == self.params(b)
            && a.params.clone().zip(b.params.clone()).all(|(i, j)| {
                self.param_object_bytes.get(&i) == self.param_object_bytes.get(&j)
                    && self.param_noalias.contains(&i) == self.param_noalias.contains(&j)
            })
    }

    pub(in super::super) fn forward_imported_calls(&mut self, imported: impl Fn(DefId) -> bool) {
        let mut links = HashMap::default();
        for proc in &self.procedures {
            let Symbol::Rust(def) = proc.symbol else {
                continue;
            };
            if let Some(body) = &proc.body
                && let Some(target) = body.relay()
                && let Some(&(template, _)) = self.instance_names.get(&def)
                && imported(template)
                && target != proc.symbol
            {
                let sig = &self.signatures[proc.signature.index()];
                let outgoing = body.calls[0].signature;
                if self.params(sig).len() == body.args.len()
                    && self.relay_abi(proc.signature, outgoing)
                {
                    links.insert(proc.symbol, (target, proc.signature, outgoing));
                }
            }
        }
        if links.is_empty() {
            return;
        }
        let mut redirects = Vec::new();
        for (i, proc) in self.procedures.iter().enumerate() {
            let Some(body) = &proc.body else { continue };
            for (j, call) in body.calls.iter().enumerate() {
                let Callee::Direct(start) = call.callee else {
                    continue;
                };
                let mut next = start;
                let mut abi = call.signature;
                // Stop without rewriting on cycles or unexpectedly long chains.
                for _ in 0..8 {
                    let Some(&(target, signature, outgoing)) = links.get(&next) else {
                        if next != start && next != proc.symbol {
                            redirects.push((i, j, next, abi));
                        }
                        break;
                    };
                    if signature != abi && !self.relay_abi(abi, signature) {
                        break;
                    }
                    next = target;
                    abi = outgoing;
                }
            }
        }
        for (i, j, target, abi) in redirects {
            if let Some(body) = &mut self.procedures[i].body {
                body.calls[j].callee = Callee::Direct(target);
                body.calls[j].signature = abi;
            }
        }
    }
}
