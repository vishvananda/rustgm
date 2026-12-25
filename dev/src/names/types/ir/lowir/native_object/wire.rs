//! Compact, safe binary wire codec for transporting one partitioned CGU
//! (`RecordedModule`) between the parent driver and a worker process.
//!
//! Architectural exception: direct in-process submission (`ObjectWriter::new`)
//! remains the default path with zero serialization. Binary record transport
//! exists solely to compile explicit multi-CGU (`-C codegen-units=N`, `N > 1`,
//! `opt-level > 0`) partitions across isolated worker subprocesses while the
//! pinned `liburc_c_api.so` serializes compilation behind a process-global
//! mutex (`BACKEND_MUTEX`). Packets are streamed one per active worker under
//! an explicit outstanding-byte budget rather than materialized up front.
use std::io;

use crate::backend as abi;

use super::sink::{
    AlternativeSpec, AssemblySpec, BodySpec, BoundaryRecord, BoundarySpec, FunctionRecord,
    GlobalRecord, OperandSpec, ParamKind, ParamSpec, PieceSpec, RecordedModule,
};

const MAGIC: &[u8; 8] = b"RGCGU01\0";

struct Writer {
    buf: Vec<u8>,
}

impl Writer {
    fn new(capacity: usize) -> Self {
        let mut buf = Vec::with_capacity(capacity);
        buf.extend_from_slice(MAGIC);
        Self { buf }
    }

    fn u8(&mut self, v: u8) {
        self.buf.push(v);
    }

    fn u16(&mut self, v: u16) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    fn u32(&mut self, v: u32) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    fn u64(&mut self, v: u64) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    fn i64(&mut self, v: i64) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    fn len(&mut self, n: usize) -> io::Result<()> {
        self.u32(abi::count(n)?);
        Ok(())
    }

    fn str(&mut self, s: &str) -> io::Result<()> {
        self.len(s.len())?;
        self.buf.extend_from_slice(s.as_bytes());
        Ok(())
    }

    fn value(&mut self, v: abi::Value) {
        self.u8(v.kind);
        self.u8(v.float_kind);
        self.u32(v.index);
    }

    fn register(&mut self, reg: &abi::Register) {
        self.u8(reg.bank);
        self.u8(reg.number);
        self.u16(reg.bits);
        self.u8(reg.offset);
    }
}

struct Reader<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn new(bytes: &'a [u8]) -> io::Result<Self> {
        if bytes.get(..MAGIC.len()) != Some(MAGIC.as_slice()) {
            return Err(io::Error::other("invalid CGU packet header"));
        }
        Ok(Self {
            bytes,
            pos: MAGIC.len(),
        })
    }

    fn take(&mut self, n: usize) -> io::Result<&'a [u8]> {
        let end = self
            .pos
            .checked_add(n)
            .ok_or_else(|| io::Error::other("CGU packet offset overflow"))?;
        let slice = self
            .bytes
            .get(self.pos..end)
            .ok_or_else(|| io::Error::other("truncated CGU packet"))?;
        self.pos = end;
        Ok(slice)
    }

    fn u8(&mut self) -> io::Result<u8> {
        Ok(self.take(1)?[0])
    }

    fn u16(&mut self) -> io::Result<u16> {
        let arr: [u8; 2] = self
            .take(2)?
            .try_into()
            .map_err(|_| io::Error::other("truncated u16"))?;
        Ok(u16::from_le_bytes(arr))
    }

    fn u32(&mut self) -> io::Result<u32> {
        let arr: [u8; 4] = self
            .take(4)?
            .try_into()
            .map_err(|_| io::Error::other("truncated u32"))?;
        Ok(u32::from_le_bytes(arr))
    }

    fn u64(&mut self) -> io::Result<u64> {
        let arr: [u8; 8] = self
            .take(8)?
            .try_into()
            .map_err(|_| io::Error::other("truncated u64"))?;
        Ok(u64::from_le_bytes(arr))
    }

    fn i64(&mut self) -> io::Result<i64> {
        let arr: [u8; 8] = self
            .take(8)?
            .try_into()
            .map_err(|_| io::Error::other("truncated i64"))?;
        Ok(i64::from_le_bytes(arr))
    }

    fn count(&mut self) -> io::Result<usize> {
        usize::try_from(self.u32()?).map_err(|_| io::Error::other("count exceeds address space"))
    }

    fn string(&mut self) -> io::Result<String> {
        let len = self.count()?;
        let bytes = self.take(len)?;
        std::str::from_utf8(bytes)
            .map(str::to_owned)
            .map_err(|_| io::Error::other("invalid UTF-8 in CGU packet"))
    }

    fn value(&mut self) -> io::Result<abi::Value> {
        let kind = self.u8()?;
        let float_kind = self.u8()?;
        let index = self.u32()?;
        let mut out = abi::value(kind, index);
        if float_kind != 0 {
            abi::set_float_kind(&mut out, float_kind);
        }
        Ok(out)
    }

    fn register(&mut self) -> io::Result<abi::Register> {
        let bank = self.u8()?;
        let number = self.u8()?;
        let bits = self.u16()?;
        let offset = self.u8()?;
        Ok(abi::register(bank, number, bits, offset))
    }
}

pub(super) fn encode(module: &RecordedModule) -> io::Result<Vec<u8>> {
    let est = module.symbols.len() * 32 + module.bodies.len() * 512 + 4096;
    let mut w = Writer::new(est);

    w.len(module.symbols.len())?;
    for sym in &module.symbols {
        w.str(sym)?;
    }

    w.len(module.object_names.len())?;
    for (sym, name) in &module.object_names {
        w.u32(*sym);
        w.str(name)?;
    }

    w.len(module.facts.len())?;
    for &(sym, key, val) in &module.facts {
        w.u32(sym);
        w.u32(key);
        w.u32(val);
    }

    w.len(module.boundaries.len())?;
    for rec in &module.boundaries {
        encode_boundary(&mut w, rec)?;
    }

    w.len(module.assemblies.len())?;
    for asm in &module.assemblies {
        encode_assembly(&mut w, asm)?;
    }

    w.len(module.globals.len())?;
    for global in &module.globals {
        w.u32(global.symbol);
        w.u64(global.ty);
        w.u32(global.binding);
        w.u32(global.storage);
        w.u8(u8::from(global.imported));
        w.len(global.data.len())?;
        for item in &global.data {
            w.u64(item.ty);
            w.u64(item.bits.low);
            w.u64(item.bits.high);
            w.i64(item.amount);
            w.u32(item.symbol);
            w.u32(item.kind);
        }
    }

    w.len(module.functions.len())?;
    for func in &module.functions {
        w.u32(func.symbol);
        w.u32(func.signature);
        w.u32(func.binding);
        w.u8(u8::from(func.defined));
    }

    w.len(module.bodies.len())?;
    for (sym, body) in &module.bodies {
        w.u32(*sym);
        encode_body(&mut w, body)?;
    }

    Ok(w.buf)
}

fn encode_boundary(w: &mut Writer, rec: &BoundaryRecord) -> io::Result<()> {
    w.u64(rec.result);
    w.u8(rec.boundary.arity);
    w.u8(rec.boundary.unwind);
    w.u8(rec.boundary.returns);
    w.u8(rec.boundary.result_classes);
    w.len(rec.parameters.len())?;
    for param in &rec.parameters {
        w.u64(param.ty);
        w.u8(param.classes);
        match param.kind {
            ParamKind::Ordinary => w.u8(0),
            ParamKind::IndirectResult(bytes) => {
                w.u8(1);
                w.u64(bytes);
            }
            ParamKind::PointerExtent { bytes, noalias } => {
                w.u8(2);
                w.u64(bytes);
                w.u8(u8::from(noalias));
            }
        }
    }
    Ok(())
}

fn encode_assembly(w: &mut Writer, asm: &AssemblySpec) -> io::Result<()> {
    w.u8(asm.dialect);
    w.u8(asm.memory);
    w.u16(asm.properties);
    w.u32(asm.state_read);
    w.u32(asm.state_write);
    w.u32(asm.arguments);
    w.str(&asm.text)?;
    w.len(asm.pieces.len())?;
    for &piece in &asm.pieces {
        match piece {
            PieceSpec::Text { first, end } => {
                w.u8(0);
                w.u32(first);
                w.u32(end);
            }
            PieceSpec::Operand {
                operand,
                format,
                bits,
                offset,
            } => {
                w.u8(1);
                w.u32(operand);
                w.u8(format);
                w.u16(bits);
                w.u8(offset);
            }
        }
    }
    w.len(asm.clobbers.len())?;
    for reg in &asm.clobbers {
        w.register(reg);
    }
    w.len(asm.operands.len())?;
    for op in &asm.operands {
        w.u64(op.ty);
        w.u32(op.input);
        w.u32(op.output);
        w.u8(op.flags);
        w.u8(u8::from(op.input_storage));
        if let Some(alt) = &op.alternative {
            w.u8(1);
            w.u8(alt.locations);
            w.u8(u8::from(alt.early_write));
            w.len(alt.registers.len())?;
            for reg in &alt.registers {
                w.register(reg);
            }
        } else {
            w.u8(0);
        }
    }
    Ok(())
}

fn encode_body(w: &mut Writer, body: &BodySpec) -> io::Result<()> {
    w.u32(body.temps);
    w.len(body.slot_types.len())?;
    for &ty in &body.slot_types {
        w.u64(ty);
    }
    w.len(body.layout.len())?;
    for &block in &body.layout {
        w.u32(block);
    }
    w.len(body.literals.len())?;
    for lit in &body.literals {
        w.u64(lit.low);
        w.u64(lit.high);
    }
    w.len(body.operands.len())?;
    for &val in &body.operands {
        w.value(val);
    }
    w.len(body.facts.len())?;
    for fact in &body.facts {
        w.u32(fact.instruction);
        w.u32(fact.argument);
        w.u8(fact.classes);
    }
    w.len(body.instructions.len())?;
    for inst in &body.instructions {
        w.u8(inst.op);
        w.u8(inst.sub);
        w.u8(inst.flags);
        w.u8(inst.order);
        w.u32(inst.result);
        w.u32(inst.location);
        w.u64(inst.ty);
        for &op in &inst.ops {
            w.value(op);
        }
        w.u32(inst.extra_first);
        w.u32(inst.extra_count);
        w.i64(inst.immediate);
    }
    Ok(())
}

pub(super) fn decode(bytes: &[u8]) -> io::Result<RecordedModule> {
    let mut r = Reader::new(bytes)?;
    let mut module = RecordedModule::default();

    let sym_count = r.count()?;
    module.symbols.reserve(sym_count);
    for _ in 0..sym_count {
        let name = r.string()?;
        module.push_symbol_direct(name)?;
    }

    let obj_count = r.count()?;
    module.object_names.reserve(obj_count);
    for _ in 0..obj_count {
        let sym = r.u32()?;
        let name = r.string()?;
        module.object_names.push((sym, name));
    }

    let fact_count = r.count()?;
    module.facts.reserve(fact_count);
    for _ in 0..fact_count {
        module.facts.push((r.u32()?, r.u32()?, r.u32()?));
    }

    let sig_count = r.count()?;
    module.boundaries.reserve(sig_count);
    for _ in 0..sig_count {
        module.boundaries.push(decode_boundary(&mut r)?);
    }

    let asm_count = r.count()?;
    module.assemblies.reserve(asm_count);
    for _ in 0..asm_count {
        module.assemblies.push(decode_assembly(&mut r)?);
    }

    let global_count = r.count()?;
    module.globals.reserve(global_count);
    for _ in 0..global_count {
        let symbol = r.u32()?;
        let ty = r.u64()?;
        let binding = r.u32()?;
        let storage = r.u32()?;
        let imported = r.u8()? != 0;
        let data_count = r.count()?;
        let mut data = Vec::with_capacity(data_count);
        for _ in 0..data_count {
            data.push(abi::Data {
                ty: r.u64()?,
                bits: abi::Bits {
                    low: r.u64()?,
                    high: r.u64()?,
                },
                amount: r.i64()?,
                symbol: r.u32()?,
                kind: r.u32()?,
            });
        }
        module.globals.push(GlobalRecord {
            symbol,
            ty,
            binding,
            storage,
            data,
            imported,
        });
    }

    let func_count = r.count()?;
    module.functions.reserve(func_count);
    for _ in 0..func_count {
        module.functions.push(FunctionRecord {
            symbol: r.u32()?,
            signature: r.u32()?,
            binding: r.u32()?,
            defined: r.u8()? != 0,
        });
    }

    let body_count = r.count()?;
    module.bodies.reserve(body_count);
    for _ in 0..body_count {
        let sym = r.u32()?;
        let body = decode_body(&mut r)?;
        module.bodies.push((sym, body));
    }

    if r.pos != bytes.len() {
        return Err(io::Error::other("trailing bytes in CGU packet"));
    }
    Ok(module)
}

fn decode_boundary(r: &mut Reader<'_>) -> io::Result<BoundaryRecord> {
    let result = r.u64()?;
    let boundary = BoundarySpec {
        arity: r.u8()?,
        unwind: r.u8()?,
        returns: r.u8()?,
        result_classes: r.u8()?,
    };
    let count = r.count()?;
    let mut parameters = Vec::with_capacity(count);
    for _ in 0..count {
        let ty = r.u64()?;
        let classes = r.u8()?;
        let kind = match r.u8()? {
            0 => ParamKind::Ordinary,
            1 => ParamKind::IndirectResult(r.u64()?),
            2 => ParamKind::PointerExtent {
                bytes: r.u64()?,
                noalias: r.u8()? != 0,
            },
            _ => return Err(io::Error::other("invalid parameter kind in CGU packet")),
        };
        parameters.push(ParamSpec { ty, classes, kind });
    }
    Ok(BoundaryRecord {
        result,
        parameters,
        boundary,
    })
}

fn decode_assembly(r: &mut Reader<'_>) -> io::Result<AssemblySpec> {
    let dialect = r.u8()?;
    let memory = r.u8()?;
    let properties = r.u16()?;
    let state_read = r.u32()?;
    let state_write = r.u32()?;
    let arguments = r.u32()?;
    let text = r.string()?;
    let piece_count = r.count()?;
    let mut pieces = Vec::with_capacity(piece_count);
    for _ in 0..piece_count {
        let piece = match r.u8()? {
            0 => PieceSpec::Text {
                first: r.u32()?,
                end: r.u32()?,
            },
            1 => PieceSpec::Operand {
                operand: r.u32()?,
                format: r.u8()?,
                bits: r.u16()?,
                offset: r.u8()?,
            },
            _ => return Err(io::Error::other("invalid assembly piece in CGU packet")),
        };
        pieces.push(piece);
    }
    let clobber_count = r.count()?;
    let mut clobbers = Vec::with_capacity(clobber_count);
    for _ in 0..clobber_count {
        clobbers.push(r.register()?);
    }
    let op_count = r.count()?;
    let mut operands = Vec::with_capacity(op_count);
    for _ in 0..op_count {
        let ty = r.u64()?;
        let input = r.u32()?;
        let output = r.u32()?;
        let flags = r.u8()?;
        let input_storage = r.u8()? != 0;
        let alternative = if r.u8()? != 0 {
            let locations = r.u8()?;
            let early_write = r.u8()? != 0;
            let reg_count = r.count()?;
            let mut registers = Vec::with_capacity(reg_count);
            for _ in 0..reg_count {
                registers.push(r.register()?);
            }
            Some(AlternativeSpec {
                locations,
                early_write,
                registers,
            })
        } else {
            None
        };
        operands.push(OperandSpec {
            ty,
            input,
            output,
            flags,
            input_storage,
            alternative,
        });
    }
    Ok(AssemblySpec {
        dialect,
        memory,
        properties,
        state_read,
        state_write,
        arguments,
        text,
        pieces,
        clobbers,
        operands,
    })
}

fn decode_body(r: &mut Reader<'_>) -> io::Result<BodySpec> {
    let temps = r.u32()?;
    let slot_count = r.count()?;
    let mut slot_types = Vec::with_capacity(slot_count);
    for _ in 0..slot_count {
        slot_types.push(r.u64()?);
    }
    let layout_count = r.count()?;
    let mut layout = Vec::with_capacity(layout_count);
    for _ in 0..layout_count {
        layout.push(r.u32()?);
    }
    let lit_count = r.count()?;
    let mut literals = Vec::with_capacity(lit_count);
    for _ in 0..lit_count {
        literals.push(abi::Bits {
            low: r.u64()?,
            high: r.u64()?,
        });
    }
    let op_count = r.count()?;
    let mut operands = Vec::with_capacity(op_count);
    for _ in 0..op_count {
        operands.push(r.value()?);
    }
    let fact_count = r.count()?;
    let mut facts = Vec::with_capacity(fact_count);
    for _ in 0..fact_count {
        facts.push(abi::argument_fact(r.u32()?, r.u32()?, r.u8()?));
    }
    let inst_count = r.count()?;
    let mut instructions = Vec::with_capacity(inst_count);
    for _ in 0..inst_count {
        let op = r.u8()?;
        let sub = r.u8()?;
        let flags = r.u8()?;
        let order = r.u8()?;
        let result = r.u32()?;
        let location = r.u32()?;
        let ty = r.u64()?;
        let mut inst = abi::instruction(op, ty);
        inst.sub = sub;
        inst.flags = flags;
        if order != 0 {
            abi::set_order(&mut inst, order);
        }
        inst.result = result;
        inst.location = location;
        inst.ops = [r.value()?, r.value()?, r.value()?];
        inst.extra_first = r.u32()?;
        inst.extra_count = r.u32()?;
        inst.immediate = r.i64()?;
        instructions.push(inst);
    }
    Ok(BodySpec {
        instructions,
        operands,
        literals,
        slot_types,
        layout,
        facts,
        temps,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_preserves_recorded_module() -> io::Result<()> {
        let mut module = RecordedModule::default();
        let sym_fn = module.intern_symbol("rgc$test$fn")?;
        let sym_gl = module.intern_symbol("rgc$test$gl")?;
        module.object_names.push((sym_fn, "export.name".into()));
        module.facts.push((sym_fn, 19, 1));
        module.boundaries.push(BoundaryRecord {
            result: 8,
            parameters: vec![
                ParamSpec {
                    ty: 13,
                    classes: 0,
                    kind: ParamKind::IndirectResult(16),
                },
                ParamSpec {
                    ty: 13,
                    classes: 0,
                    kind: ParamKind::PointerExtent {
                        bytes: 8,
                        noalias: true,
                    },
                },
            ],
            boundary: BoundarySpec {
                arity: 0,
                unwind: 1,
                returns: 2,
                result_classes: 129,
            },
        });
        let mut asm = AssemblySpec {
            dialect: 1,
            memory: 3,
            properties: 1,
            state_read: 24,
            state_write: 7,
            arguments: 1,
            text: "nop".into(),
            ..AssemblySpec::default()
        };
        asm.piece_text(0, 3);
        asm.operand(
            13,
            0,
            abi::NO_ID,
            1,
            false,
            Some((1, false, vec![abi::register(0, 10, 64, 0)])),
        );
        module.assemblies.push(asm);
        module.globals.push(GlobalRecord {
            symbol: sym_gl,
            ty: 8,
            binding: 0,
            storage: 1,
            data: vec![abi::Data {
                ty: 13,
                bits: abi::Bits { low: 0, high: 0 },
                amount: 4,
                symbol: sym_fn,
                kind: 1,
            }],
            imported: false,
        });
        module.functions.push(FunctionRecord {
            symbol: sym_fn,
            signature: 0,
            binding: 0,
            defined: true,
        });
        let mut inst = abi::instruction(46, 8);
        inst.ops[0] = abi::value(1, 0);
        module.bodies.push((
            sym_fn,
            BodySpec {
                instructions: vec![inst],
                operands: vec![abi::value(3, sym_gl)],
                literals: vec![abi::Bits { low: 42, high: 0 }],
                slot_types: vec![8],
                layout: vec![0],
                facts: vec![abi::argument_fact(0, 0, 129)],
                temps: 2,
            },
        ));

        let encoded = encode(&module)?;
        let decoded = decode(&encoded)?;
        assert_eq!(decoded.symbols, module.symbols);
        assert_eq!(decoded.object_names, module.object_names);
        assert_eq!(decoded.facts, module.facts);
        assert_eq!(decoded.boundaries.len(), 1);
        assert_eq!(decoded.assemblies.len(), 1);
        assert_eq!(decoded.assemblies[0].text, "nop");
        assert_eq!(decoded.globals.len(), 1);
        assert_eq!(decoded.globals[0].data[0].amount, 4);
        assert_eq!(decoded.functions.len(), 1);
        assert_eq!(decoded.bodies.len(), 1);
        assert_eq!(decoded.bodies[0].1.slot_types, vec![8]);
        assert_eq!(decoded.bodies[0].1.literals[0].low, 42);
        Ok(())
    }
}
