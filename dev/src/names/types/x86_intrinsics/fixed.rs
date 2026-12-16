use super::{
    BYTE_DEST, BYTE16, DWORD4, Encoding, Immediate, Instruction, IntType, OperandType, Primitive,
};
use crate::assembly::{ASM_NOMEM, ASM_PRESERVES_FLAGS, ASM_PURE, ASM_READONLY};

const I32: OperandType = OperandType::Integer(IntType::I32);
const U8: OperandType = OperandType::Integer(IntType::U8);
const U32: OperandType = OperandType::Integer(IntType::U32);
const U64: OperandType = OperandType::Integer(IntType::U64);
const CARRY32: OperandType = OperandType::IntegerPair(IntType::U8, IntType::U32);
const CARRY64: OperandType = OperandType::IntegerPair(IntType::U8, IntType::U64);
const ENTROPY16: OperandType = OperandType::IntegerPair(IntType::U16, IntType::I32);
const ENTROPY32: OperandType = OperandType::IntegerPair(IntType::U32, IntType::I32);
const ENTROPY64: OperandType = OperandType::IntegerPair(IntType::U64, IntType::I32);
const COUNTER_AUX: OperandType = OperandType::IntegerPair(IntType::U64, IntType::U32);
const UNSIGNED_ADDRESS: OperandType = OperandType::Address(Primitive::Integer(IntType::U8), false);
const UNSIGNED_DEST: OperandType = OperandType::Address(Primitive::Integer(IntType::U8), true);
const UNIT_RESULT: OperandType = OperandType::Unit;
const IMM8: OperandType = OperandType::Immediate(Immediate::I8Byte);

#[derive(Clone, Copy)]
pub(in crate::names::types) struct Fixed {
    pub(in crate::names::types) code: &'static str,
    pub(in crate::names::types) suffix: Option<&'static str>,
    pub(in crate::names::types) inputs: &'static [&'static str],
    pub(in crate::names::types) outputs: &'static [(&'static str, Option<u8>)],
    pub(in crate::names::types) clobbers: &'static [&'static str],
    pub(in crate::names::types) restore: u8,
    pub(in crate::names::types) options: u16,
}

impl Fixed {
    pub(in crate::names::types) const fn prefetch(code: &'static str) -> Self {
        state(code, &["rdi", "", "", ""], true)
    }

    const fn raw(
        code: &'static str,
        inputs: &'static [&'static str],
        outputs: &'static [(&'static str, Option<u8>)],
    ) -> Self {
        Self {
            code,
            suffix: None,
            inputs,
            outputs,
            clobbers: &[],
            restore: 0,
            options: ASM_PRESERVES_FLAGS,
        }
    }

    const fn properties(self, options: u16) -> Self {
        Self { options, ..self }
    }

    const fn with_clobbers(self, clobbers: &'static [&'static str]) -> Self {
        Self { clobbers, ..self }
    }

    const fn restore(self, vector_registers: u8) -> Self {
        Self {
            restore: vector_registers,
            ..self
        }
    }
}

const fn packed_string(
    explicit: bool,
    output: &'static [(&'static str, Option<u8>)],
    returning_mask: bool,
    suffix: &'static str,
) -> Fixed {
    let code = match (explicit, returning_mask) {
        (false, true) => ".byte 0x66, 0x0f, 0x3a, 0x62, 0xca",
        (false, false) => ".byte 0x66, 0x0f, 0x3a, 0x63, 0xca",
        (true, true) => ".byte 0x66, 0x0f, 0x3a, 0x60, 0xca",
        (true, false) => ".byte 0x66, 0x0f, 0x3a, 0x61, 0xca",
    };
    let inputs: &[_] = if explicit {
        &["xmm1", "eax", "xmm2", "edx", ""]
    } else {
        &["xmm1", "xmm2", ""]
    };
    let clobbers: &[_] = if !returning_mask && !suffix.is_empty() {
        &["ecx"]
    } else {
        &[]
    };
    Fixed {
        suffix: Some(suffix),
        ..Fixed::raw(code, inputs, output)
            .properties(ASM_NOMEM | ASM_PURE)
            .with_clobbers(clobbers)
    }
}

const fn state(code: &'static str, inputs: &'static [&'static str], read: bool) -> Fixed {
    Fixed::raw(code, inputs, &[])
        .properties(ASM_PRESERVES_FLAGS | if read { ASM_READONLY } else { 0 })
}

const CX: &[(&str, Option<u8>)] = &[("ecx", None)];
const AX: &[(&str, Option<u8>)] = &[("eax", None)];
const VEC: &[(&str, Option<u8>)] = &[("xmm0", None)];
const CARRY_OUT32: &[(&str, Option<u8>)] = &[("cl", Some(0)), ("eax", Some(1))];
const CARRY_OUT64: &[(&str, Option<u8>)] = &[("cl", Some(0)), ("rax", Some(1))];
const CARRY_IN32: &[&str] = &["cl", "eax", "edx"];
const CARRY_IN64: &[&str] = &["cl", "rax", "rdx"];

operation_table! { Encoding::Fixed;
    Pcmpistri: "sse42.pcmpistri128", [BYTE16, BYTE16, IMM8], I32, packed_string(false, CX, false, "");
    Pcmpistria: "sse42.pcmpistria128", [BYTE16, BYTE16, IMM8], I32, packed_string(false, AX, false, "\nseta al\nmovzx eax, al");
    Pcmpistric: "sse42.pcmpistric128", [BYTE16, BYTE16, IMM8], I32, packed_string(false, AX, false, "\nsetc al\nmovzx eax, al");
    Pcmpistrio: "sse42.pcmpistrio128", [BYTE16, BYTE16, IMM8], I32, packed_string(false, AX, false, "\nseto al\nmovzx eax, al");
    Pcmpistris: "sse42.pcmpistris128", [BYTE16, BYTE16, IMM8], I32, packed_string(false, AX, false, "\nsets al\nmovzx eax, al");
    Pcmpistriz: "sse42.pcmpistriz128", [BYTE16, BYTE16, IMM8], I32, packed_string(false, AX, false, "\nsetz al\nmovzx eax, al");
    Pcmpistrm: "sse42.pcmpistrm128", [BYTE16, BYTE16, IMM8], BYTE16, packed_string(false, VEC, true, "");
    Pcmpestri: "sse42.pcmpestri128", [BYTE16, I32, BYTE16, I32, IMM8], I32, packed_string(true, CX, false, "");
    Pcmpestria: "sse42.pcmpestria128", [BYTE16, I32, BYTE16, I32, IMM8], I32, packed_string(true, &[("eax", Some(1))], false, "\nseta al\nmovzx eax, al");
    Pcmpestric: "sse42.pcmpestric128", [BYTE16, I32, BYTE16, I32, IMM8], I32, packed_string(true, &[("eax", Some(1))], false, "\nsetc al\nmovzx eax, al");
    Pcmpestrio: "sse42.pcmpestrio128", [BYTE16, I32, BYTE16, I32, IMM8], I32, packed_string(true, &[("eax", Some(1))], false, "\nseto al\nmovzx eax, al");
    Pcmpestris: "sse42.pcmpestris128", [BYTE16, I32, BYTE16, I32, IMM8], I32, packed_string(true, &[("eax", Some(1))], false, "\nsets al\nmovzx eax, al");
    Pcmpestriz: "sse42.pcmpestriz128", [BYTE16, I32, BYTE16, I32, IMM8], I32, packed_string(true, &[("eax", Some(1))], false, "\nsetz al\nmovzx eax, al");
    Pcmpestrm: "sse42.pcmpestrm128", [BYTE16, I32, BYTE16, I32, IMM8], BYTE16, packed_string(true, VEC, true, "");

    AddCarry32: "addcarry.32", [U8, U32, U32], CARRY32, Fixed::raw("neg cl\nadc eax, edx\nsetc cl", CARRY_IN32, CARRY_OUT32).properties(ASM_NOMEM | ASM_PURE);
    AddCarry64: "addcarry.64", [U8, U64, U64], CARRY64, Fixed::raw("neg cl\nadc rax, rdx\nsetc cl", CARRY_IN64, CARRY_OUT64).properties(ASM_NOMEM | ASM_PURE);
    SubBorrow32: "subborrow.32", [U8, U32, U32], CARRY32, Fixed::raw("neg cl\nsbb eax, edx\nsetc cl", CARRY_IN32, CARRY_OUT32).properties(ASM_NOMEM | ASM_PURE);
    SubBorrow64: "subborrow.64", [U8, U64, U64], CARRY64, Fixed::raw("neg cl\nsbb rax, rdx\nsetc cl", CARRY_IN64, CARRY_OUT64).properties(ASM_NOMEM | ASM_PURE);

    RdRand16: "rdrand.16", [], ENTROPY16, Fixed::raw(".byte 0x66, 0x0f, 0xc7, 0xf0\nsetc cl\nmovzx ecx, cl", &[], &[("ax", None), ("ecx", None)]).properties(ASM_NOMEM);
    RdRand32: "rdrand.32", [], ENTROPY32, Fixed::raw(".byte 0x0f, 0xc7, 0xf0\nsetc cl\nmovzx ecx, cl", &[], &[("eax", None), ("ecx", None)]).properties(ASM_NOMEM);
    RdRand64: "rdrand.64", [], ENTROPY64, Fixed::raw(".byte 0x48, 0x0f, 0xc7, 0xf0\nsetc cl\nmovzx ecx, cl", &[], &[("rax", None), ("ecx", None)]).properties(ASM_NOMEM);
    RdSeed16: "rdseed.16", [], ENTROPY16, Fixed::raw(".byte 0x66, 0x0f, 0xc7, 0xf8\nsetc cl\nmovzx ecx, cl", &[], &[("ax", None), ("ecx", None)]).properties(ASM_NOMEM);
    RdSeed32: "rdseed.32", [], ENTROPY32, Fixed::raw(".byte 0x0f, 0xc7, 0xf8\nsetc cl\nmovzx ecx, cl", &[], &[("eax", None), ("ecx", None)]).properties(ASM_NOMEM);
    RdSeed64: "rdseed.64", [], ENTROPY64, Fixed::raw(".byte 0x48, 0x0f, 0xc7, 0xf8\nsetc cl\nmovzx ecx, cl", &[], &[("rax", None), ("ecx", None)]).properties(ASM_NOMEM);
    RdTsc: "rdtsc", [], U64, Fixed::raw(".byte 0x0f, 0x31\nshl rdx, 32\nor rax, rdx", &[], &[("rax", None)]).properties(ASM_NOMEM).with_clobbers(&["rdx"]);
    RdTscp: "rdtscp", [], COUNTER_AUX, Fixed::raw(".byte 0x0f, 0x01, 0xf9\nshl rdx, 32\nor rax, rdx", &[], &[("rax", None), ("ecx", None)]).properties(0).with_clobbers(&["rdx"]);

    Sha256Rnds2: "sha256rnds2", [DWORD4, DWORD4, DWORD4], DWORD4, Fixed::raw(".byte 0x0f, 0x38, 0xcb, 0xd9", &["xmm3", "xmm1", "xmm0"], &[("xmm3", Some(0))]).properties(ASM_NOMEM | ASM_PRESERVES_FLAGS | ASM_PURE);
    MaskMove: "sse2.maskmov.dqu", [BYTE16, BYTE16, BYTE_DEST], UNIT_RESULT, state(".byte 0x66, 0x0f, 0xf7, 0xca", &["xmm1", "xmm2", "rdi"], false);
    Sfence: "sse.sfence", [], UNIT_RESULT, state(".byte 0x0f, 0xae, 0xf8", &[], false);
    Lfence: "sse2.lfence", [], UNIT_RESULT, state(".byte 0x0f, 0xae, 0xe8", &[], false);
    Mfence: "sse2.mfence", [], UNIT_RESULT, state(".byte 0x0f, 0xae, 0xf0", &[], false);
    Clflush: "sse2.clflush", [UNSIGNED_ADDRESS], UNIT_RESULT, state(".byte 0x0f, 0xae, 0x3f", &["rdi"], false);
    ClflushOpt: "clflushopt", [UNSIGNED_ADDRESS], UNIT_RESULT, state(".byte 0x66, 0x0f, 0xae, 0x3f", &["rdi"], false);
    Fxsave: "fxsave", [UNSIGNED_DEST], UNIT_RESULT, state(".byte 0x0f, 0xae, 0x07", &["rdi"], false);
    Fxsave64: "fxsave64", [UNSIGNED_DEST], UNIT_RESULT, state(".byte 0x48, 0x0f, 0xae, 0x07", &["rdi"], false);
    Fxrstor: "fxrstor", [UNSIGNED_ADDRESS], UNIT_RESULT, state(".byte 0x0f, 0xae, 0x0f", &["rdi"], true).restore(16);
    Fxrstor64: "fxrstor64", [UNSIGNED_ADDRESS], UNIT_RESULT, state(".byte 0x48, 0x0f, 0xae, 0x0f", &["rdi"], true).restore(16);
    Xsave: "xsave", [UNSIGNED_DEST, U32, U32], UNIT_RESULT, state(".byte 0x0f, 0xae, 0x27", &["rdi", "edx", "eax"], false);
    Xsave64: "xsave64", [UNSIGNED_DEST, U32, U32], UNIT_RESULT, state(".byte 0x48, 0x0f, 0xae, 0x27", &["rdi", "edx", "eax"], false);
    Xsavec: "xsavec", [UNSIGNED_DEST, U32, U32], UNIT_RESULT, state(".byte 0x0f, 0xc7, 0x27", &["rdi", "edx", "eax"], false);
    Xsavec64: "xsavec64", [UNSIGNED_DEST, U32, U32], UNIT_RESULT, state(".byte 0x48, 0x0f, 0xc7, 0x27", &["rdi", "edx", "eax"], false);
    Xsaveopt: "xsaveopt", [UNSIGNED_DEST, U32, U32], UNIT_RESULT, state(".byte 0x0f, 0xae, 0x37", &["rdi", "edx", "eax"], false);
    Xsaveopt64: "xsaveopt64", [UNSIGNED_DEST, U32, U32], UNIT_RESULT, state(".byte 0x48, 0x0f, 0xae, 0x37", &["rdi", "edx", "eax"], false);
    Xsaves: "xsaves", [UNSIGNED_DEST, U32, U32], UNIT_RESULT, state(".byte 0x0f, 0xc7, 0x2f", &["rdi", "edx", "eax"], false);
    Xsaves64: "xsaves64", [UNSIGNED_DEST, U32, U32], UNIT_RESULT, state(".byte 0x48, 0x0f, 0xc7, 0x2f", &["rdi", "edx", "eax"], false);
    Xrstor: "xrstor", [UNSIGNED_ADDRESS, U32, U32], UNIT_RESULT, state(".byte 0x0f, 0xae, 0x2f", &["rdi", "edx", "eax"], true).restore(32);
    Xrstor64: "xrstor64", [UNSIGNED_ADDRESS, U32, U32], UNIT_RESULT, state(".byte 0x48, 0x0f, 0xae, 0x2f", &["rdi", "edx", "eax"], true).restore(32);
    Xrstors: "xrstors", [UNSIGNED_ADDRESS, U32, U32], UNIT_RESULT, state(".byte 0x0f, 0xc7, 0x1f", &["rdi", "edx", "eax"], true).restore(32);
    Xrstors64: "xrstors64", [UNSIGNED_ADDRESS, U32, U32], UNIT_RESULT, state(".byte 0x48, 0x0f, 0xc7, 0x1f", &["rdi", "edx", "eax"], true).restore(32);
    Xsetbv: "xsetbv", [U32, U32, U32], UNIT_RESULT, state(".byte 0x0f, 0x01, 0xd1", &["ecx", "edx", "eax"], false);
}
