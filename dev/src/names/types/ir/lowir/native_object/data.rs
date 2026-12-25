use crate::fasthash::HashSet;
use std::collections::BTreeMap;
use std::io;

use super::super::model::{
    ConstantData, ConstantObject, DataKind, DataWalk, GeneratedSymbol, Relocation, Symbol, Ty,
};
use super::{Declaration, Unit, abi, codes, object_type, scalar};

impl Unit<'_> {
    pub(super) fn write_data(
        &mut self,
        declarations: &mut BTreeMap<u32, Declaration>,
        definitions: &mut HashSet<u32>,
    ) -> io::Result<()> {
        let mut data = Vec::new();
        let mut walk = DataWalk::default();
        let program = self.program;
        for (index, object) in program.constants.iter().enumerate() {
            let index = crate::source::output_index(index)?;
            let symbol = self.symbol(GeneratedSymbol::Data(index))?;
            let ty = object_type(object.size, object.align);
            let storage = u32::from(!object.needs_fixup && !object.mutable);
            let mut binding = codes::BINDING_DEFAULT;
            if let Some(&(def, imported)) = program.named_globals.get(&index) {
                if imported {
                    if program
                        .weak_globals
                        .as_ref()
                        .is_some_and(|globals| globals.contains(&index))
                    {
                        binding = codes::BINDING_WEAK;
                    }
                    declarations.entry(symbol).or_insert(Declaration::Global {
                        ty,
                        binding,
                        storage,
                    });
                    continue;
                }
                if program.is_weak_definition(def) {
                    binding = codes::BINDING_WEAK;
                }
            } else if program.internal_global(index, storage == 1) {
                binding = codes::BINDING_INTERNAL;
            }
            data.clear();
            self.constant(object, &mut walk, &mut data)?;
            self.context
                .global(symbol, ty, binding, storage, &data, false)?;
            if binding == codes::BINDING_WEAK {
                self.context.fact(symbol, codes::FACT_WEAK, 1)?;
            }
            definitions.insert(symbol);
        }
        for (index, _) in program.vtables.iter().enumerate() {
            data.clear();
            self.vtable(crate::source::output_index(index)?, &mut data)?;
        }
        Ok(())
    }

    fn constant(
        &mut self,
        object: &ConstantObject,
        walk: &mut DataWalk,
        data: &mut Vec<abi::Data>,
    ) -> io::Result<()> {
        let size = match &object.data {
            ConstantData::Bytes(bytes) => {
                bytes_data(data, bytes, object.align)?;
                bytes.len() as u64
            }
            ConstantData::RepeatedByte(0) => 0,
            ConstantData::RepeatedByte(byte) => {
                let bits = u64::from_le_bytes([*byte; 8]);
                data.extend((0..object.size / 8).map(|_| scalar_data(Ty::I64, bits)));
                data.extend((0..object.size % 8).map(|_| scalar_data(Ty::U8, (*byte).into())));
                object.size
            }
            ConstantData::Parts(parts) => {
                walk.start(parts.clone());
                self.parts(walk, data)?
            }
        };
        zero_data(data, object.size - size)?;
        Ok(())
    }

    fn parts(&mut self, walk: &mut DataWalk, data: &mut Vec<abi::Data>) -> io::Result<u64> {
        let mut cursor = 0;
        while let Some((offset, kind)) = walk.next(&self.program.data_parts) {
            if matches!(kind, DataKind::Address(_, true)) {
                // LowIR entry initialization performs this unaligned fixup.
                continue;
            }
            zero_data(data, offset.saturating_sub(cursor))?;
            cursor = offset
                + match *kind {
                    DataKind::Scalar(ty, bits) => {
                        data.push(abi::Data {
                            ty: scalar(ty),
                            bits: abi::literal(bits),
                            ..abi::Data::default()
                        });
                        u64::from(ty.width() / 8)
                    }
                    DataKind::Bytes(ref bytes, align) => {
                        bytes_data(data, bytes, align)?;
                        bytes.len() as u64
                    }
                    DataKind::Address(relocation, false) => {
                        let (target, addend) = match relocation {
                            Relocation::Global(index, offset) => {
                                (GeneratedSymbol::Data(index), offset)
                            }
                            Relocation::Rust(def) => {
                                (GeneratedSymbol::Procedure(Symbol::Rust(def)), 0)
                            }
                            Relocation::Vtable(index) => (GeneratedSymbol::Vtable(index), 0),
                        };
                        data.push(address(self.symbol(target)?, addend));
                        8
                    }
                    _ => unreachable!(),
                };
        }
        Ok(cursor)
    }

    fn vtable(&mut self, index: u32, data: &mut Vec<abi::Data>) -> io::Result<()> {
        let table = &self.program.vtables[index as usize];
        if let Some(recipe) = table.recipe {
            data.push(address(
                self.symbol(GeneratedSymbol::Procedure(Symbol::Drop(recipe)))?,
                0,
            ));
        } else {
            zero_data(data, 8)?;
        }
        data.push(scalar_data(Ty::I64, table.size));
        data.push(scalar_data(Ty::I64, table.align.into()));
        for &method in &table.methods {
            if let Some(method) = method {
                data.push(address(
                    self.symbol(GeneratedSymbol::Procedure(Symbol::Rust(method)))?,
                    0,
                ));
            } else {
                zero_data(data, 8)?;
            }
        }
        for &target in &table.upcasts {
            data.push(address(self.symbol(GeneratedSymbol::Vtable(target))?, 0));
        }
        let size = 24 + 8 * (table.methods.len() + table.upcasts.len()) as u64;
        let symbol = self.symbol(GeneratedSymbol::Vtable(index))?;
        self.context
            .global(symbol, object_type(size, 8), 0, 1, data, false)
    }
}

fn address(symbol: u32, addend: u64) -> abi::Data {
    abi::Data {
        ty: scalar(Ty::Ptr),
        kind: codes::DATA_ADDRESS,
        symbol,
        // Relocation addends are signed offsets carried as pointer bits.
        amount: i64::from_ne_bytes(addend.to_ne_bytes()),
        ..abi::Data::default()
    }
}

fn scalar_data(ty: Ty, bits: u64) -> abi::Data {
    abi::Data {
        ty: scalar(ty),
        bits: abi::Bits { low: bits, high: 0 },
        ..abi::Data::default()
    }
}

fn zero_data(data: &mut Vec<abi::Data>, bytes: u64) -> io::Result<()> {
    let bytes = i64::try_from(bytes).map_err(io::Error::other)?;
    if bytes == 0 {
        return Ok(());
    }
    if let Some(last) = data.last_mut().filter(|last| last.kind == 2) {
        last.amount = last
            .amount
            .checked_add(bytes)
            .ok_or_else(|| io::Error::other("native zero-fill length overflow"))?;
    } else {
        data.push(abi::Data {
            kind: 2,
            amount: bytes,
            ..abi::Data::default()
        });
    }
    Ok(())
}

fn bytes_data(data: &mut Vec<abi::Data>, bytes: &[u8], align: u32) -> io::Result<()> {
    let words_end = if align >= 8 { bytes.len() / 8 * 8 } else { 0 };
    for &word in bytes[..words_end].as_chunks::<8>().0 {
        let value = u64::from_le_bytes(word);
        if value != 0 {
            data.push(scalar_data(Ty::I64, value));
        } else {
            zero_data(data, 8)?;
        }
    }
    for &byte in &bytes[words_end..] {
        if byte != 0 {
            data.push(scalar_data(Ty::U8, byte.into()));
        } else {
            zero_data(data, 1)?;
        }
    }
    Ok(())
}
