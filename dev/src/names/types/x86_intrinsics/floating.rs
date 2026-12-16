use super::{
    DOUBLE2, DOUBLE4, DOUBLE8, DWORD4, DWORD8, DWORD16, Encoding, FLOAT4, FLOAT8, FLOAT16,
    FloatType, Immediate, Instruction, IntType, MachineEncoding, OperandType, QWORD2, QWORD4,
    QWORD8, vector,
};

const MASK8: OperandType = OperandType::Mask(IntType::U8);
const MASK16: OperandType = OperandType::Mask(IntType::U16);
const MASK32: OperandType = OperandType::Mask(IntType::U32);
const IMASK8: OperandType = OperandType::Mask(IntType::I8);
const IMASK16: OperandType = OperandType::Mask(IntType::I16);
const HALF8: OperandType = vector(8, 16, true);
const HALF16: OperandType = vector(16, 16, true);
const HALF32: OperandType = vector(32, 16, true);
const HALF: OperandType = OperandType::Float(FloatType::F16);
const FLOAT: OperandType = OperandType::Float(FloatType::F32);
const DOUBLE: OperandType = OperandType::Float(FloatType::F64);
const BYTE: OperandType = OperandType::Immediate(Immediate::Byte);
const ROUND: OperandType = OperandType::Immediate(Immediate::Rounding);
const SAE: OperandType = OperandType::Immediate(Immediate::Sae);
const MANTISSA_SAE: OperandType = OperandType::Immediate(Immediate::MantissaSae);
const PREDICATE: OperandType = OperandType::Immediate(Immediate::Predicate);
const FLAG: OperandType = OperandType::Flag;

const fn fma(map: u8, prefix: u8, opcode: u8, length: u8) -> MachineEncoding {
    MachineEncoding::new(map, prefix, opcode, length, 2)
        .binary(1)
        .tied(0)
        .floating()
}

const fn complex(opcode: u8, conjugate: bool, length: u8, zero: bool) -> MachineEncoding {
    let prefix = if conjugate { 3 } else { 2 };
    MachineEncoding::new(6, prefix, opcode, length, 1)
        .binary(0)
        .tied(2)
        .masked(3, zero)
        .floating()
}

const fn arithmetic(map: u8, prefix: u8, opcode: u8, masked: bool) -> MachineEncoding {
    let operation = MachineEncoding::new(map, prefix, opcode, if masked { 0 } else { 2 }, 1)
        .binary(0)
        .floating();
    if masked {
        operation.tied(2).masked(3, false)
    } else {
        operation
    }
}

const fn fixup(prefix: u8, opcode: u8, length: u8, zero: bool) -> MachineEncoding {
    MachineEncoding::new(3, prefix, opcode, length, 2)
        .binary(1)
        .tied(0)
        .masked(4, zero)
        .floating()
}

operation_table! { Encoding::Encoded;
    ScalarCompareSs: "avx512.vcomi.ss", [FLOAT4, FLOAT4, PREDICATE, SAE], FLAG, MachineEncoding::new(1, 2, 0xc2, 0, 1).binary(0).floating();
    ScalarCompareSd: "avx512.vcomi.sd", [DOUBLE2, DOUBLE2, PREDICATE, SAE], FLAG, MachineEncoding::new(1, 0x83, 0xc2, 0, 1).binary(0).floating();
    ScalarCompareSh: "avx512fp16.vcomi.sh", [HALF8, HALF8, PREDICATE, SAE], FLAG, MachineEncoding::new(3, 2, 0xc2, 0, 1).binary(0).floating();
    FmaSh: "avx512fp16.vfmadd.f16", [HALF, HALF, HALF, ROUND], HALF, fma(6, 1, 0xa9, 0);
    FmaPh: "avx512fp16.vfmadd.ph.512", [HALF32, HALF32, HALF32, ROUND], HALF32, fma(6, 1, 0xa8, 2);
    FmaSubPh: "avx512fp16.vfmaddsub.ph.512", [HALF32, HALF32, HALF32, ROUND], HALF32, fma(6, 1, 0xa6, 2);
    FmaSs: "avx512.vfmadd.f32", [FLOAT, FLOAT, FLOAT, ROUND], FLOAT, fma(2, 1, 0xa9, 0);
    FmaSd: "avx512.vfmadd.f64", [DOUBLE, DOUBLE, DOUBLE, ROUND], DOUBLE, fma(2, 0x81, 0xa9, 0);
    FmaPs: "avx512.vfmadd.ps.512", [FLOAT16, FLOAT16, FLOAT16, ROUND], FLOAT16, fma(2, 1, 0xa8, 2);
    FmaPd: "avx512.vfmadd.pd.512", [DOUBLE8, DOUBLE8, DOUBLE8, ROUND], DOUBLE8, fma(2, 0x81, 0xa8, 2);
    FmaSubPs: "avx512.vfmaddsub.ps.512", [FLOAT16, FLOAT16, FLOAT16, ROUND], FLOAT16, fma(2, 1, 0xa6, 2);
    FmaSubPd: "avx512.vfmaddsub.pd.512", [DOUBLE8, DOUBLE8, DOUBLE8, ROUND], DOUBLE8, fma(2, 0x81, 0xa6, 2);

    ComplexMul128: "avx512fp16.mask.vfmul.cph.128", [FLOAT4, FLOAT4, FLOAT4, MASK8], FLOAT4, complex(0xd6, false, 0, false);
    ComplexMul256: "avx512fp16.mask.vfmul.cph.256", [FLOAT8, FLOAT8, FLOAT8, MASK8], FLOAT8, complex(0xd6, false, 1, false);
    ComplexMul512: "avx512fp16.mask.vfmul.cph.512", [FLOAT16, FLOAT16, FLOAT16, MASK16, ROUND], FLOAT16, complex(0xd6, false, 2, false);
    ComplexMulScalar: "avx512fp16.mask.vfmul.csh", [FLOAT4, FLOAT4, FLOAT4, MASK8, ROUND], FLOAT4, complex(0xd7, false, 0, false);
    ComplexConjMul128: "avx512fp16.mask.vfcmul.cph.128", [FLOAT4, FLOAT4, FLOAT4, MASK8], FLOAT4, complex(0xd6, true, 0, false);
    ComplexConjMul256: "avx512fp16.mask.vfcmul.cph.256", [FLOAT8, FLOAT8, FLOAT8, MASK8], FLOAT8, complex(0xd6, true, 1, false);
    ComplexConjMul512: "avx512fp16.mask.vfcmul.cph.512", [FLOAT16, FLOAT16, FLOAT16, MASK16, ROUND], FLOAT16, complex(0xd6, true, 2, false);
    ComplexConjMulScalar: "avx512fp16.mask.vfcmul.csh", [FLOAT4, FLOAT4, FLOAT4, MASK8, ROUND], FLOAT4, complex(0xd7, true, 0, false);
    ComplexAdd128: "avx512fp16.mask.vfmadd.cph.128", [FLOAT4, FLOAT4, FLOAT4, MASK8], FLOAT4, complex(0x56, false, 0, false);
    ComplexAdd256: "avx512fp16.mask.vfmadd.cph.256", [FLOAT8, FLOAT8, FLOAT8, MASK8], FLOAT8, complex(0x56, false, 1, false);
    ComplexAdd512: "avx512fp16.mask.vfmadd.cph.512", [FLOAT16, FLOAT16, FLOAT16, MASK16, ROUND], FLOAT16, complex(0x56, false, 2, false);
    ComplexAddScalar: "avx512fp16.mask.vfmadd.csh", [FLOAT4, FLOAT4, FLOAT4, MASK8, ROUND], FLOAT4, complex(0x57, false, 0, false);
    ComplexAddZero128: "avx512fp16.maskz.vfmadd.cph.128", [FLOAT4, FLOAT4, FLOAT4, MASK8], FLOAT4, complex(0x56, false, 0, true);
    ComplexAddZero256: "avx512fp16.maskz.vfmadd.cph.256", [FLOAT8, FLOAT8, FLOAT8, MASK8], FLOAT8, complex(0x56, false, 1, true);
    ComplexAddZero512: "avx512fp16.maskz.vfmadd.cph.512", [FLOAT16, FLOAT16, FLOAT16, MASK16, ROUND], FLOAT16, complex(0x56, false, 2, true);
    ComplexAddZeroScalar: "avx512fp16.maskz.vfmadd.csh", [FLOAT4, FLOAT4, FLOAT4, MASK8, ROUND], FLOAT4, complex(0x57, false, 0, true);
    ComplexConjAdd128: "avx512fp16.mask.vfcmadd.cph.128", [FLOAT4, FLOAT4, FLOAT4, MASK8], FLOAT4, complex(0x56, true, 0, false);
    ComplexConjAdd256: "avx512fp16.mask.vfcmadd.cph.256", [FLOAT8, FLOAT8, FLOAT8, MASK8], FLOAT8, complex(0x56, true, 1, false);
    ComplexConjAdd512: "avx512fp16.mask.vfcmadd.cph.512", [FLOAT16, FLOAT16, FLOAT16, MASK16, ROUND], FLOAT16, complex(0x56, true, 2, false);
    ComplexConjAddScalar: "avx512fp16.mask.vfcmadd.csh", [FLOAT4, FLOAT4, FLOAT4, MASK8, ROUND], FLOAT4, complex(0x57, true, 0, false);
    ComplexConjAddZero128: "avx512fp16.maskz.vfcmadd.cph.128", [FLOAT4, FLOAT4, FLOAT4, MASK8], FLOAT4, complex(0x56, true, 0, true);
    ComplexConjAddZero256: "avx512fp16.maskz.vfcmadd.cph.256", [FLOAT8, FLOAT8, FLOAT8, MASK8], FLOAT8, complex(0x56, true, 1, true);
    ComplexConjAddZero512: "avx512fp16.maskz.vfcmadd.cph.512", [FLOAT16, FLOAT16, FLOAT16, MASK16, ROUND], FLOAT16, complex(0x56, true, 2, true);
    ComplexConjAddZeroScalar: "avx512fp16.maskz.vfcmadd.csh", [FLOAT4, FLOAT4, FLOAT4, MASK8, ROUND], FLOAT4, complex(0x57, true, 0, true);
    AddPs: "avx512.add.ps.512", [FLOAT16, FLOAT16, ROUND], FLOAT16, arithmetic(1, 0x0, 0x58, false);
    AddSs: "avx512.mask.add.ss.round", [FLOAT4, FLOAT4, FLOAT4, MASK8, ROUND], FLOAT4, arithmetic(1, 0x2, 0x58, true);
    SubPs: "avx512.sub.ps.512", [FLOAT16, FLOAT16, ROUND], FLOAT16, arithmetic(1, 0x0, 0x5c, false);
    SubSs: "avx512.mask.sub.ss.round", [FLOAT4, FLOAT4, FLOAT4, MASK8, ROUND], FLOAT4, arithmetic(1, 0x2, 0x5c, true);
    MulPs: "avx512.mul.ps.512", [FLOAT16, FLOAT16, ROUND], FLOAT16, arithmetic(1, 0x0, 0x59, false);
    MulSs: "avx512.mask.mul.ss.round", [FLOAT4, FLOAT4, FLOAT4, MASK8, ROUND], FLOAT4, arithmetic(1, 0x2, 0x59, true);
    DivPs: "avx512.div.ps.512", [FLOAT16, FLOAT16, ROUND], FLOAT16, arithmetic(1, 0x0, 0x5e, false);
    DivSs: "avx512.mask.div.ss.round", [FLOAT4, FLOAT4, FLOAT4, MASK8, ROUND], FLOAT4, arithmetic(1, 0x2, 0x5e, true);
    MaxPs: "avx512.max.ps.512", [FLOAT16, FLOAT16, SAE], FLOAT16, arithmetic(1, 0x0, 0x5f, false);
    MaxSs: "avx512.mask.max.ss.round", [FLOAT4, FLOAT4, FLOAT4, MASK8, SAE], FLOAT4, arithmetic(1, 0x2, 0x5f, true);
    MinPs: "avx512.min.ps.512", [FLOAT16, FLOAT16, SAE], FLOAT16, arithmetic(1, 0x0, 0x5d, false);
    MinSs: "avx512.mask.min.ss.round", [FLOAT4, FLOAT4, FLOAT4, MASK8, SAE], FLOAT4, arithmetic(1, 0x2, 0x5d, true);
    SqrtPs: "avx512.sqrt.ps.512", [FLOAT16, ROUND], FLOAT16, MachineEncoding::new(1, 0x0, 0x51, 2, 0).floating();
    SqrtSs: "avx512.mask.sqrt.ss", [FLOAT4, FLOAT4, FLOAT4, MASK8, ROUND], FLOAT4, arithmetic(1, 0x2, 0x51, true);
    AddPd: "avx512.add.pd.512", [DOUBLE8, DOUBLE8, ROUND], DOUBLE8, arithmetic(1, 0x81, 0x58, false);
    AddSd: "avx512.mask.add.sd.round", [DOUBLE2, DOUBLE2, DOUBLE2, MASK8, ROUND], DOUBLE2, arithmetic(1, 0x83, 0x58, true);
    SubPd: "avx512.sub.pd.512", [DOUBLE8, DOUBLE8, ROUND], DOUBLE8, arithmetic(1, 0x81, 0x5c, false);
    SubSd: "avx512.mask.sub.sd.round", [DOUBLE2, DOUBLE2, DOUBLE2, MASK8, ROUND], DOUBLE2, arithmetic(1, 0x83, 0x5c, true);
    MulPd: "avx512.mul.pd.512", [DOUBLE8, DOUBLE8, ROUND], DOUBLE8, arithmetic(1, 0x81, 0x59, false);
    MulSd: "avx512.mask.mul.sd.round", [DOUBLE2, DOUBLE2, DOUBLE2, MASK8, ROUND], DOUBLE2, arithmetic(1, 0x83, 0x59, true);
    DivPd: "avx512.div.pd.512", [DOUBLE8, DOUBLE8, ROUND], DOUBLE8, arithmetic(1, 0x81, 0x5e, false);
    DivSd: "avx512.mask.div.sd.round", [DOUBLE2, DOUBLE2, DOUBLE2, MASK8, ROUND], DOUBLE2, arithmetic(1, 0x83, 0x5e, true);
    MaxPd: "avx512.max.pd.512", [DOUBLE8, DOUBLE8, SAE], DOUBLE8, arithmetic(1, 0x81, 0x5f, false);
    MaxSd: "avx512.mask.max.sd.round", [DOUBLE2, DOUBLE2, DOUBLE2, MASK8, SAE], DOUBLE2, arithmetic(1, 0x83, 0x5f, true);
    MinPd: "avx512.min.pd.512", [DOUBLE8, DOUBLE8, SAE], DOUBLE8, arithmetic(1, 0x81, 0x5d, false);
    MinSd: "avx512.mask.min.sd.round", [DOUBLE2, DOUBLE2, DOUBLE2, MASK8, SAE], DOUBLE2, arithmetic(1, 0x83, 0x5d, true);
    SqrtPd: "avx512.sqrt.pd.512", [DOUBLE8, ROUND], DOUBLE8, MachineEncoding::new(1, 0x81, 0x51, 2, 0).floating();
    SqrtSd: "avx512.mask.sqrt.sd", [DOUBLE2, DOUBLE2, DOUBLE2, MASK8, ROUND], DOUBLE2, arithmetic(1, 0x83, 0x51, true);
    AddPh: "avx512fp16.add.ph.512", [HALF32, HALF32, ROUND], HALF32, arithmetic(5, 0x0, 0x58, false);
    AddSh: "avx512fp16.mask.add.sh.round", [HALF8, HALF8, HALF8, MASK8, ROUND], HALF8, arithmetic(5, 0x2, 0x58, true);
    SubPh: "avx512fp16.sub.ph.512", [HALF32, HALF32, ROUND], HALF32, arithmetic(5, 0x0, 0x5c, false);
    SubSh: "avx512fp16.mask.sub.sh.round", [HALF8, HALF8, HALF8, MASK8, ROUND], HALF8, arithmetic(5, 0x2, 0x5c, true);
    MulPh: "avx512fp16.mul.ph.512", [HALF32, HALF32, ROUND], HALF32, arithmetic(5, 0x0, 0x59, false);
    MulSh: "avx512fp16.mask.mul.sh.round", [HALF8, HALF8, HALF8, MASK8, ROUND], HALF8, arithmetic(5, 0x2, 0x59, true);
    DivPh: "avx512fp16.div.ph.512", [HALF32, HALF32, ROUND], HALF32, arithmetic(5, 0x0, 0x5e, false);
    DivSh: "avx512fp16.mask.div.sh.round", [HALF8, HALF8, HALF8, MASK8, ROUND], HALF8, arithmetic(5, 0x2, 0x5e, true);
    MaxPh: "avx512fp16.max.ph.512", [HALF32, HALF32, SAE], HALF32, arithmetic(5, 0x0, 0x5f, false);
    MaxSh: "avx512fp16.mask.max.sh.round", [HALF8, HALF8, HALF8, MASK8, SAE], HALF8, arithmetic(5, 0x2, 0x5f, true);
    MinPh: "avx512fp16.min.ph.512", [HALF32, HALF32, SAE], HALF32, arithmetic(5, 0x0, 0x5d, false);
    MinSh: "avx512fp16.mask.min.sh.round", [HALF8, HALF8, HALF8, MASK8, SAE], HALF8, arithmetic(5, 0x2, 0x5d, true);
    SqrtPh: "avx512fp16.sqrt.ph.512", [HALF32, ROUND], HALF32, MachineEncoding::new(5, 0x0, 0x51, 2, 0).floating();
    SqrtSh: "avx512fp16.mask.sqrt.sh", [HALF8, HALF8, HALF8, MASK8, ROUND], HALF8, arithmetic(5, 0x2, 0x51, true);
    FixupPs128: "avx512.mask.fixupimm.ps.128", [FLOAT4, FLOAT4, DWORD4, BYTE, MASK8], FLOAT4, fixup(0x1, 0x54, 0, false);
    FixupPs256: "avx512.mask.fixupimm.ps.256", [FLOAT8, FLOAT8, DWORD8, BYTE, MASK8], FLOAT8, fixup(0x1, 0x54, 1, false);
    FixupPs512: "avx512.mask.fixupimm.ps.512", [FLOAT16, FLOAT16, DWORD16, BYTE, MASK16, SAE], FLOAT16, fixup(0x1, 0x54, 2, false);
    FixupSs128: "avx512.mask.fixupimm.ss", [FLOAT4, FLOAT4, DWORD4, BYTE, MASK8, SAE], FLOAT4, fixup(0x1, 0x55, 0, false);
    FixupPsZero128: "avx512.maskz.fixupimm.ps.128", [FLOAT4, FLOAT4, DWORD4, BYTE, MASK8], FLOAT4, fixup(0x1, 0x54, 0, true);
    FixupPsZero256: "avx512.maskz.fixupimm.ps.256", [FLOAT8, FLOAT8, DWORD8, BYTE, MASK8], FLOAT8, fixup(0x1, 0x54, 1, true);
    FixupPsZero512: "avx512.maskz.fixupimm.ps.512", [FLOAT16, FLOAT16, DWORD16, BYTE, MASK16, SAE], FLOAT16, fixup(0x1, 0x54, 2, true);
    FixupSsZero128: "avx512.maskz.fixupimm.ss", [FLOAT4, FLOAT4, DWORD4, BYTE, MASK8, SAE], FLOAT4, fixup(0x1, 0x55, 0, true);
    FixupPd128: "avx512.mask.fixupimm.pd.128", [DOUBLE2, DOUBLE2, QWORD2, BYTE, MASK8], DOUBLE2, fixup(0x81, 0x54, 0, false);
    FixupPd256: "avx512.mask.fixupimm.pd.256", [DOUBLE4, DOUBLE4, QWORD4, BYTE, MASK8], DOUBLE4, fixup(0x81, 0x54, 1, false);
    FixupPd512: "avx512.mask.fixupimm.pd.512", [DOUBLE8, DOUBLE8, QWORD8, BYTE, MASK8, SAE], DOUBLE8, fixup(0x81, 0x54, 2, false);
    FixupSd128: "avx512.mask.fixupimm.sd", [DOUBLE2, DOUBLE2, QWORD2, BYTE, MASK8, SAE], DOUBLE2, fixup(0x81, 0x55, 0, false);
    FixupPdZero128: "avx512.maskz.fixupimm.pd.128", [DOUBLE2, DOUBLE2, QWORD2, BYTE, MASK8], DOUBLE2, fixup(0x81, 0x54, 0, true);
    FixupPdZero256: "avx512.maskz.fixupimm.pd.256", [DOUBLE4, DOUBLE4, QWORD4, BYTE, MASK8], DOUBLE4, fixup(0x81, 0x54, 1, true);
    FixupPdZero512: "avx512.maskz.fixupimm.pd.512", [DOUBLE8, DOUBLE8, QWORD8, BYTE, MASK8, SAE], DOUBLE8, fixup(0x81, 0x54, 2, true);
    FixupSdZero128: "avx512.maskz.fixupimm.sd", [DOUBLE2, DOUBLE2, QWORD2, BYTE, MASK8, SAE], DOUBLE2, fixup(0x81, 0x55, 0, true);

    GetExpPs128: "avx512.mask.getexp.ps.128", [FLOAT4, FLOAT4, MASK8], FLOAT4, MachineEncoding::new(2, 0x1, 0x42, 0, 0).tied(1).masked(2, false).floating();
    GetMantPs128: "avx512.mask.getmant.ps.128", [FLOAT4, BYTE, FLOAT4, MASK8], FLOAT4, MachineEncoding::new(3, 0x1, 0x26, 0, 0).tied(2).masked(3, false).floating();
    RoundScalePs128: "avx512.mask.rndscale.ps.128", [FLOAT4, BYTE, FLOAT4, MASK8], FLOAT4, MachineEncoding::new(3, 0x1, 0x8, 0, 0).tied(2).masked(3, false).floating();
    ReducePs128: "avx512.mask.reduce.ps.128", [FLOAT4, BYTE, FLOAT4, MASK8], FLOAT4, MachineEncoding::new(3, 0x1, 0x56, 0, 0).tied(2).masked(3, false).floating();
    ScalePs128: "avx512.mask.scalef.ps.128", [FLOAT4, FLOAT4, FLOAT4, MASK8], FLOAT4, MachineEncoding::new(2, 0x1, 0x2c, 0, 1).binary(0).tied(2).masked(3, false).floating();
    RangePs128: "avx512.mask.range.ps.128", [FLOAT4, FLOAT4, BYTE, FLOAT4, MASK8], FLOAT4, MachineEncoding::new(3, 0x1, 0x50, 0, 1).binary(0).tied(3).masked(4, false).floating();
    ReciprocalPs128: "avx512.rcp14.ps.128", [FLOAT4, FLOAT4, MASK8], FLOAT4, MachineEncoding::new(2, 0x1, 0x4c, 0, 0).tied(1).masked(2, false).floating();
    ReciprocalSqrtPs128: "avx512.rsqrt14.ps.128", [FLOAT4, FLOAT4, MASK8], FLOAT4, MachineEncoding::new(2, 0x1, 0x4e, 0, 0).tied(1).masked(2, false).floating();
    ClassPs128: "avx512.fpclass.ps.128", [FLOAT4, BYTE], MASK8, MachineEncoding::new(3, 0x1, 0x66, 0, 0);
    ComparePs128: "avx512.mask.cmp.ps.128", [FLOAT4, FLOAT4, PREDICATE, IMASK8], IMASK8, MachineEncoding::new(1, 0x0, 0xc2, 0, 1).binary(0).masked(3, false).floating();

    GetExpPs256: "avx512.mask.getexp.ps.256", [FLOAT8, FLOAT8, MASK8], FLOAT8, MachineEncoding::new(2, 0x1, 0x42, 1, 0).tied(1).masked(2, false).floating();
    GetMantPs256: "avx512.mask.getmant.ps.256", [FLOAT8, BYTE, FLOAT8, MASK8], FLOAT8, MachineEncoding::new(3, 0x1, 0x26, 1, 0).tied(2).masked(3, false).floating();
    RoundScalePs256: "avx512.mask.rndscale.ps.256", [FLOAT8, BYTE, FLOAT8, MASK8], FLOAT8, MachineEncoding::new(3, 0x1, 0x8, 1, 0).tied(2).masked(3, false).floating();
    ReducePs256: "avx512.mask.reduce.ps.256", [FLOAT8, BYTE, FLOAT8, MASK8], FLOAT8, MachineEncoding::new(3, 0x1, 0x56, 1, 0).tied(2).masked(3, false).floating();
    ScalePs256: "avx512.mask.scalef.ps.256", [FLOAT8, FLOAT8, FLOAT8, MASK8], FLOAT8, MachineEncoding::new(2, 0x1, 0x2c, 1, 1).binary(0).tied(2).masked(3, false).floating();
    RangePs256: "avx512.mask.range.ps.256", [FLOAT8, FLOAT8, BYTE, FLOAT8, MASK8], FLOAT8, MachineEncoding::new(3, 0x1, 0x50, 1, 1).binary(0).tied(3).masked(4, false).floating();
    ReciprocalPs256: "avx512.rcp14.ps.256", [FLOAT8, FLOAT8, MASK8], FLOAT8, MachineEncoding::new(2, 0x1, 0x4c, 1, 0).tied(1).masked(2, false).floating();
    ReciprocalSqrtPs256: "avx512.rsqrt14.ps.256", [FLOAT8, FLOAT8, MASK8], FLOAT8, MachineEncoding::new(2, 0x1, 0x4e, 1, 0).tied(1).masked(2, false).floating();
    ClassPs256: "avx512.fpclass.ps.256", [FLOAT8, BYTE], MASK8, MachineEncoding::new(3, 0x1, 0x66, 1, 0);
    ComparePs256: "avx512.mask.cmp.ps.256", [FLOAT8, FLOAT8, PREDICATE, IMASK8], IMASK8, MachineEncoding::new(1, 0x0, 0xc2, 1, 1).binary(0).masked(3, false).floating();

    GetExpPs512: "avx512.mask.getexp.ps.512", [FLOAT16, FLOAT16, MASK16, SAE], FLOAT16, MachineEncoding::new(2, 0x1, 0x42, 2, 0).tied(1).masked(2, false).floating();
    GetMantPs512: "avx512.mask.getmant.ps.512", [FLOAT16, BYTE, FLOAT16, MASK16, MANTISSA_SAE], FLOAT16, MachineEncoding::new(3, 0x1, 0x26, 2, 0).tied(2).masked(3, false).floating();
    RoundScalePs512: "avx512.mask.rndscale.ps.512", [FLOAT16, BYTE, FLOAT16, MASK16, SAE], FLOAT16, MachineEncoding::new(3, 0x1, 0x8, 2, 0).tied(2).masked(3, false).floating();
    ReducePs512: "avx512.mask.reduce.ps.512", [FLOAT16, BYTE, FLOAT16, MASK16, SAE], FLOAT16, MachineEncoding::new(3, 0x1, 0x56, 2, 0).tied(2).masked(3, false).floating();
    ScalePs512: "avx512.mask.scalef.ps.512", [FLOAT16, FLOAT16, FLOAT16, MASK16, ROUND], FLOAT16, MachineEncoding::new(2, 0x1, 0x2c, 2, 1).binary(0).tied(2).masked(3, false).floating();
    RangePs512: "avx512.mask.range.ps.512", [FLOAT16, FLOAT16, BYTE, FLOAT16, MASK16, SAE], FLOAT16, MachineEncoding::new(3, 0x1, 0x50, 2, 1).binary(0).tied(3).masked(4, false).floating();
    ReciprocalPs512: "avx512.rcp14.ps.512", [FLOAT16, FLOAT16, MASK16], FLOAT16, MachineEncoding::new(2, 0x1, 0x4c, 2, 0).tied(1).masked(2, false).floating();
    ReciprocalSqrtPs512: "avx512.rsqrt14.ps.512", [FLOAT16, FLOAT16, MASK16], FLOAT16, MachineEncoding::new(2, 0x1, 0x4e, 2, 0).tied(1).masked(2, false).floating();
    ClassPs512: "avx512.fpclass.ps.512", [FLOAT16, BYTE], MASK16, MachineEncoding::new(3, 0x1, 0x66, 2, 0);
    ComparePs512: "avx512.mask.cmp.ps.512", [FLOAT16, FLOAT16, PREDICATE, IMASK16, SAE], IMASK16, MachineEncoding::new(1, 0x0, 0xc2, 2, 1).binary(0).masked(3, false).floating();

    GetExpSs: "avx512.mask.getexp.ss", [FLOAT4, FLOAT4, FLOAT4, MASK8, SAE], FLOAT4, MachineEncoding::new(2, 0x1, 0x43, 0, 1).binary(0).tied(2).masked(3, false).floating();
    GetMantSs: "avx512.mask.getmant.ss", [FLOAT4, FLOAT4, BYTE, FLOAT4, MASK8, MANTISSA_SAE], FLOAT4, MachineEncoding::new(3, 0x1, 0x27, 0, 1).binary(0).tied(3).masked(4, false).floating();
    RoundScaleSs: "avx512.mask.rndscale.ss", [FLOAT4, FLOAT4, FLOAT4, MASK8, BYTE, SAE], FLOAT4, MachineEncoding::new(3, 0x1, 0xa, 0, 1).binary(0).tied(2).masked(3, false).floating();
    ReduceSs: "avx512.mask.reduce.ss", [FLOAT4, FLOAT4, FLOAT4, MASK8, BYTE, SAE], FLOAT4, MachineEncoding::new(3, 0x1, 0x57, 0, 1).binary(0).tied(2).masked(3, false).floating();
    ScaleSs: "avx512.mask.scalef.ss", [FLOAT4, FLOAT4, FLOAT4, MASK8, ROUND], FLOAT4, MachineEncoding::new(2, 0x1, 0x2d, 0, 1).binary(0).tied(2).masked(3, false).floating();
    RangeSs: "avx512.mask.range.ss", [FLOAT4, FLOAT4, FLOAT4, MASK8, BYTE, SAE], FLOAT4, MachineEncoding::new(3, 0x1, 0x51, 0, 1).binary(0).tied(2).masked(3, false).floating();
    ReciprocalSs: "avx512.rcp14.ss", [FLOAT4, FLOAT4, FLOAT4, MASK8], FLOAT4, MachineEncoding::new(2, 0x1, 0x4d, 0, 1).binary(0).tied(2).masked(3, false).floating();
    ReciprocalSqrtSs: "avx512.rsqrt14.ss", [FLOAT4, FLOAT4, FLOAT4, MASK8], FLOAT4, MachineEncoding::new(2, 0x1, 0x4f, 0, 1).binary(0).tied(2).masked(3, false).floating();
    ClassSs: "avx512.mask.fpclass.ss", [FLOAT4, BYTE, MASK8], MASK8, MachineEncoding::new(3, 0x1, 0x67, 0, 0).masked(2, false);
    CompareSs: "avx512.mask.cmp.ss", [FLOAT4, FLOAT4, PREDICATE, IMASK8, SAE], IMASK8, MachineEncoding::new(1, 0x2, 0xc2, 0, 1).binary(0).masked(3, false).floating();

    GetExpPd128: "avx512.mask.getexp.pd.128", [DOUBLE2, DOUBLE2, MASK8], DOUBLE2, MachineEncoding::new(2, 0x81, 0x42, 0, 0).tied(1).masked(2, false).floating();
    GetMantPd128: "avx512.mask.getmant.pd.128", [DOUBLE2, BYTE, DOUBLE2, MASK8], DOUBLE2, MachineEncoding::new(3, 0x81, 0x26, 0, 0).tied(2).masked(3, false).floating();
    RoundScalePd128: "avx512.mask.rndscale.pd.128", [DOUBLE2, BYTE, DOUBLE2, MASK8], DOUBLE2, MachineEncoding::new(3, 0x81, 0x9, 0, 0).tied(2).masked(3, false).floating();
    ReducePd128: "avx512.mask.reduce.pd.128", [DOUBLE2, BYTE, DOUBLE2, MASK8], DOUBLE2, MachineEncoding::new(3, 0x81, 0x56, 0, 0).tied(2).masked(3, false).floating();
    ScalePd128: "avx512.mask.scalef.pd.128", [DOUBLE2, DOUBLE2, DOUBLE2, MASK8], DOUBLE2, MachineEncoding::new(2, 0x81, 0x2c, 0, 1).binary(0).tied(2).masked(3, false).floating();
    RangePd128: "avx512.mask.range.pd.128", [DOUBLE2, DOUBLE2, BYTE, DOUBLE2, MASK8], DOUBLE2, MachineEncoding::new(3, 0x81, 0x50, 0, 1).binary(0).tied(3).masked(4, false).floating();
    ReciprocalPd128: "avx512.rcp14.pd.128", [DOUBLE2, DOUBLE2, MASK8], DOUBLE2, MachineEncoding::new(2, 0x81, 0x4c, 0, 0).tied(1).masked(2, false).floating();
    ReciprocalSqrtPd128: "avx512.rsqrt14.pd.128", [DOUBLE2, DOUBLE2, MASK8], DOUBLE2, MachineEncoding::new(2, 0x81, 0x4e, 0, 0).tied(1).masked(2, false).floating();
    ClassPd128: "avx512.fpclass.pd.128", [DOUBLE2, BYTE], MASK8, MachineEncoding::new(3, 0x81, 0x66, 0, 0);
    ComparePd128: "avx512.mask.cmp.pd.128", [DOUBLE2, DOUBLE2, PREDICATE, IMASK8], IMASK8, MachineEncoding::new(1, 0x81, 0xc2, 0, 1).binary(0).masked(3, false).floating();

    GetExpPd256: "avx512.mask.getexp.pd.256", [DOUBLE4, DOUBLE4, MASK8], DOUBLE4, MachineEncoding::new(2, 0x81, 0x42, 1, 0).tied(1).masked(2, false).floating();
    GetMantPd256: "avx512.mask.getmant.pd.256", [DOUBLE4, BYTE, DOUBLE4, MASK8], DOUBLE4, MachineEncoding::new(3, 0x81, 0x26, 1, 0).tied(2).masked(3, false).floating();
    RoundScalePd256: "avx512.mask.rndscale.pd.256", [DOUBLE4, BYTE, DOUBLE4, MASK8], DOUBLE4, MachineEncoding::new(3, 0x81, 0x9, 1, 0).tied(2).masked(3, false).floating();
    ReducePd256: "avx512.mask.reduce.pd.256", [DOUBLE4, BYTE, DOUBLE4, MASK8], DOUBLE4, MachineEncoding::new(3, 0x81, 0x56, 1, 0).tied(2).masked(3, false).floating();
    ScalePd256: "avx512.mask.scalef.pd.256", [DOUBLE4, DOUBLE4, DOUBLE4, MASK8], DOUBLE4, MachineEncoding::new(2, 0x81, 0x2c, 1, 1).binary(0).tied(2).masked(3, false).floating();
    RangePd256: "avx512.mask.range.pd.256", [DOUBLE4, DOUBLE4, BYTE, DOUBLE4, MASK8], DOUBLE4, MachineEncoding::new(3, 0x81, 0x50, 1, 1).binary(0).tied(3).masked(4, false).floating();
    ReciprocalPd256: "avx512.rcp14.pd.256", [DOUBLE4, DOUBLE4, MASK8], DOUBLE4, MachineEncoding::new(2, 0x81, 0x4c, 1, 0).tied(1).masked(2, false).floating();
    ReciprocalSqrtPd256: "avx512.rsqrt14.pd.256", [DOUBLE4, DOUBLE4, MASK8], DOUBLE4, MachineEncoding::new(2, 0x81, 0x4e, 1, 0).tied(1).masked(2, false).floating();
    ClassPd256: "avx512.fpclass.pd.256", [DOUBLE4, BYTE], MASK8, MachineEncoding::new(3, 0x81, 0x66, 1, 0);
    ComparePd256: "avx512.mask.cmp.pd.256", [DOUBLE4, DOUBLE4, PREDICATE, IMASK8], IMASK8, MachineEncoding::new(1, 0x81, 0xc2, 1, 1).binary(0).masked(3, false).floating();

    GetExpPd512: "avx512.mask.getexp.pd.512", [DOUBLE8, DOUBLE8, MASK8, SAE], DOUBLE8, MachineEncoding::new(2, 0x81, 0x42, 2, 0).tied(1).masked(2, false).floating();
    GetMantPd512: "avx512.mask.getmant.pd.512", [DOUBLE8, BYTE, DOUBLE8, MASK8, MANTISSA_SAE], DOUBLE8, MachineEncoding::new(3, 0x81, 0x26, 2, 0).tied(2).masked(3, false).floating();
    RoundScalePd512: "avx512.mask.rndscale.pd.512", [DOUBLE8, BYTE, DOUBLE8, MASK8, SAE], DOUBLE8, MachineEncoding::new(3, 0x81, 0x9, 2, 0).tied(2).masked(3, false).floating();
    ReducePd512: "avx512.mask.reduce.pd.512", [DOUBLE8, BYTE, DOUBLE8, MASK8, SAE], DOUBLE8, MachineEncoding::new(3, 0x81, 0x56, 2, 0).tied(2).masked(3, false).floating();
    ScalePd512: "avx512.mask.scalef.pd.512", [DOUBLE8, DOUBLE8, DOUBLE8, MASK8, ROUND], DOUBLE8, MachineEncoding::new(2, 0x81, 0x2c, 2, 1).binary(0).tied(2).masked(3, false).floating();
    RangePd512: "avx512.mask.range.pd.512", [DOUBLE8, DOUBLE8, BYTE, DOUBLE8, MASK8, SAE], DOUBLE8, MachineEncoding::new(3, 0x81, 0x50, 2, 1).binary(0).tied(3).masked(4, false).floating();
    ReciprocalPd512: "avx512.rcp14.pd.512", [DOUBLE8, DOUBLE8, MASK8], DOUBLE8, MachineEncoding::new(2, 0x81, 0x4c, 2, 0).tied(1).masked(2, false).floating();
    ReciprocalSqrtPd512: "avx512.rsqrt14.pd.512", [DOUBLE8, DOUBLE8, MASK8], DOUBLE8, MachineEncoding::new(2, 0x81, 0x4e, 2, 0).tied(1).masked(2, false).floating();
    ClassPd512: "avx512.fpclass.pd.512", [DOUBLE8, BYTE], MASK8, MachineEncoding::new(3, 0x81, 0x66, 2, 0);
    ComparePd512: "avx512.mask.cmp.pd.512", [DOUBLE8, DOUBLE8, PREDICATE, IMASK8, SAE], IMASK8, MachineEncoding::new(1, 0x81, 0xc2, 2, 1).binary(0).masked(3, false).floating();

    GetExpSd: "avx512.mask.getexp.sd", [DOUBLE2, DOUBLE2, DOUBLE2, MASK8, SAE], DOUBLE2, MachineEncoding::new(2, 0x81, 0x43, 0, 1).binary(0).tied(2).masked(3, false).floating();
    GetMantSd: "avx512.mask.getmant.sd", [DOUBLE2, DOUBLE2, BYTE, DOUBLE2, MASK8, MANTISSA_SAE], DOUBLE2, MachineEncoding::new(3, 0x81, 0x27, 0, 1).binary(0).tied(3).masked(4, false).floating();
    RoundScaleSd: "avx512.mask.rndscale.sd", [DOUBLE2, DOUBLE2, DOUBLE2, MASK8, BYTE, SAE], DOUBLE2, MachineEncoding::new(3, 0x81, 0xb, 0, 1).binary(0).tied(2).masked(3, false).floating();
    ReduceSd: "avx512.mask.reduce.sd", [DOUBLE2, DOUBLE2, DOUBLE2, MASK8, BYTE, SAE], DOUBLE2, MachineEncoding::new(3, 0x81, 0x57, 0, 1).binary(0).tied(2).masked(3, false).floating();
    ScaleSd: "avx512.mask.scalef.sd", [DOUBLE2, DOUBLE2, DOUBLE2, MASK8, ROUND], DOUBLE2, MachineEncoding::new(2, 0x81, 0x2d, 0, 1).binary(0).tied(2).masked(3, false).floating();
    RangeSd: "avx512.mask.range.sd", [DOUBLE2, DOUBLE2, DOUBLE2, MASK8, BYTE, SAE], DOUBLE2, MachineEncoding::new(3, 0x81, 0x51, 0, 1).binary(0).tied(2).masked(3, false).floating();
    ReciprocalSd: "avx512.rcp14.sd", [DOUBLE2, DOUBLE2, DOUBLE2, MASK8], DOUBLE2, MachineEncoding::new(2, 0x81, 0x4d, 0, 1).binary(0).tied(2).masked(3, false).floating();
    ReciprocalSqrtSd: "avx512.rsqrt14.sd", [DOUBLE2, DOUBLE2, DOUBLE2, MASK8], DOUBLE2, MachineEncoding::new(2, 0x81, 0x4f, 0, 1).binary(0).tied(2).masked(3, false).floating();
    ClassSd: "avx512.mask.fpclass.sd", [DOUBLE2, BYTE, MASK8], MASK8, MachineEncoding::new(3, 0x81, 0x67, 0, 0).masked(2, false);
    CompareSd: "avx512.mask.cmp.sd", [DOUBLE2, DOUBLE2, PREDICATE, IMASK8, SAE], IMASK8, MachineEncoding::new(1, 0x83, 0xc2, 0, 1).binary(0).masked(3, false).floating();

    GetExpPh128: "avx512fp16.mask.getexp.ph.128", [HALF8, HALF8, MASK8], HALF8, MachineEncoding::new(6, 0x1, 0x42, 0, 0).tied(1).masked(2, false).floating();
    GetMantPh128: "avx512fp16.mask.getmant.ph.128", [HALF8, BYTE, HALF8, MASK8], HALF8, MachineEncoding::new(3, 0x0, 0x26, 0, 0).tied(2).masked(3, false).floating();
    RoundScalePh128: "avx512fp16.mask.rndscale.ph.128", [HALF8, BYTE, HALF8, MASK8], HALF8, MachineEncoding::new(3, 0x0, 0x8, 0, 0).tied(2).masked(3, false).floating();
    ReducePh128: "avx512fp16.mask.reduce.ph.128", [HALF8, BYTE, HALF8, MASK8], HALF8, MachineEncoding::new(3, 0x0, 0x56, 0, 0).tied(2).masked(3, false).floating();
    ScalePh128: "avx512fp16.mask.scalef.ph.128", [HALF8, HALF8, HALF8, MASK8], HALF8, MachineEncoding::new(6, 0x1, 0x2c, 0, 1).binary(0).tied(2).masked(3, false).floating();
    ReciprocalPh128: "avx512fp16.mask.rcp.ph.128", [HALF8, HALF8, MASK8], HALF8, MachineEncoding::new(6, 0x1, 0x4c, 0, 0).tied(1).masked(2, false).floating();
    ReciprocalSqrtPh128: "avx512fp16.mask.rsqrt.ph.128", [HALF8, HALF8, MASK8], HALF8, MachineEncoding::new(6, 0x1, 0x4e, 0, 0).tied(1).masked(2, false).floating();
    ClassPh128: "avx512fp16.fpclass.ph.128", [HALF8, BYTE], MASK8, MachineEncoding::new(3, 0x0, 0x66, 0, 0);
    ComparePh128: "avx512fp16.mask.cmp.ph.128", [HALF8, HALF8, PREDICATE, MASK8], MASK8, MachineEncoding::new(3, 0x0, 0xc2, 0, 1).binary(0).masked(3, false).floating();

    GetExpPh256: "avx512fp16.mask.getexp.ph.256", [HALF16, HALF16, MASK16], HALF16, MachineEncoding::new(6, 0x1, 0x42, 1, 0).tied(1).masked(2, false).floating();
    GetMantPh256: "avx512fp16.mask.getmant.ph.256", [HALF16, BYTE, HALF16, MASK16], HALF16, MachineEncoding::new(3, 0x0, 0x26, 1, 0).tied(2).masked(3, false).floating();
    RoundScalePh256: "avx512fp16.mask.rndscale.ph.256", [HALF16, BYTE, HALF16, MASK16], HALF16, MachineEncoding::new(3, 0x0, 0x8, 1, 0).tied(2).masked(3, false).floating();
    ReducePh256: "avx512fp16.mask.reduce.ph.256", [HALF16, BYTE, HALF16, MASK16], HALF16, MachineEncoding::new(3, 0x0, 0x56, 1, 0).tied(2).masked(3, false).floating();
    ScalePh256: "avx512fp16.mask.scalef.ph.256", [HALF16, HALF16, HALF16, MASK16], HALF16, MachineEncoding::new(6, 0x1, 0x2c, 1, 1).binary(0).tied(2).masked(3, false).floating();
    ReciprocalPh256: "avx512fp16.mask.rcp.ph.256", [HALF16, HALF16, MASK16], HALF16, MachineEncoding::new(6, 0x1, 0x4c, 1, 0).tied(1).masked(2, false).floating();
    ReciprocalSqrtPh256: "avx512fp16.mask.rsqrt.ph.256", [HALF16, HALF16, MASK16], HALF16, MachineEncoding::new(6, 0x1, 0x4e, 1, 0).tied(1).masked(2, false).floating();
    ClassPh256: "avx512fp16.fpclass.ph.256", [HALF16, BYTE], MASK16, MachineEncoding::new(3, 0x0, 0x66, 1, 0);
    ComparePh256: "avx512fp16.mask.cmp.ph.256", [HALF16, HALF16, PREDICATE, MASK16], MASK16, MachineEncoding::new(3, 0x0, 0xc2, 1, 1).binary(0).masked(3, false).floating();

    GetExpPh512: "avx512fp16.mask.getexp.ph.512", [HALF32, HALF32, MASK32, SAE], HALF32, MachineEncoding::new(6, 0x1, 0x42, 2, 0).tied(1).masked(2, false).floating();
    GetMantPh512: "avx512fp16.mask.getmant.ph.512", [HALF32, BYTE, HALF32, MASK32, MANTISSA_SAE], HALF32, MachineEncoding::new(3, 0x0, 0x26, 2, 0).tied(2).masked(3, false).floating();
    RoundScalePh512: "avx512fp16.mask.rndscale.ph.512", [HALF32, BYTE, HALF32, MASK32, SAE], HALF32, MachineEncoding::new(3, 0x0, 0x8, 2, 0).tied(2).masked(3, false).floating();
    ReducePh512: "avx512fp16.mask.reduce.ph.512", [HALF32, BYTE, HALF32, MASK32, SAE], HALF32, MachineEncoding::new(3, 0x0, 0x56, 2, 0).tied(2).masked(3, false).floating();
    ScalePh512: "avx512fp16.mask.scalef.ph.512", [HALF32, HALF32, HALF32, MASK32, ROUND], HALF32, MachineEncoding::new(6, 0x1, 0x2c, 2, 1).binary(0).tied(2).masked(3, false).floating();
    ReciprocalPh512: "avx512fp16.mask.rcp.ph.512", [HALF32, HALF32, MASK32], HALF32, MachineEncoding::new(6, 0x1, 0x4c, 2, 0).tied(1).masked(2, false).floating();
    ReciprocalSqrtPh512: "avx512fp16.mask.rsqrt.ph.512", [HALF32, HALF32, MASK32], HALF32, MachineEncoding::new(6, 0x1, 0x4e, 2, 0).tied(1).masked(2, false).floating();
    ClassPh512: "avx512fp16.fpclass.ph.512", [HALF32, BYTE], MASK32, MachineEncoding::new(3, 0x0, 0x66, 2, 0);
    ComparePh512: "avx512fp16.mask.cmp.ph.512", [HALF32, HALF32, PREDICATE, MASK32, SAE], MASK32, MachineEncoding::new(3, 0x0, 0xc2, 2, 1).binary(0).masked(3, false).floating();

    GetExpSh: "avx512fp16.mask.getexp.sh", [HALF8, HALF8, HALF8, MASK8, SAE], HALF8, MachineEncoding::new(6, 0x1, 0x43, 0, 1).binary(0).tied(2).masked(3, false).floating();
    GetMantSh: "avx512fp16.mask.getmant.sh", [HALF8, HALF8, BYTE, HALF8, MASK8, MANTISSA_SAE], HALF8, MachineEncoding::new(3, 0x0, 0x27, 0, 1).binary(0).tied(3).masked(4, false).floating();
    RoundScaleSh: "avx512fp16.mask.rndscale.sh", [HALF8, HALF8, HALF8, MASK8, BYTE, SAE], HALF8, MachineEncoding::new(3, 0x0, 0xa, 0, 1).binary(0).tied(2).masked(3, false).floating();
    ReduceSh: "avx512fp16.mask.reduce.sh", [HALF8, HALF8, HALF8, MASK8, BYTE, SAE], HALF8, MachineEncoding::new(3, 0x0, 0x57, 0, 1).binary(0).tied(2).masked(3, false).floating();
    ScaleSh: "avx512fp16.mask.scalef.sh", [HALF8, HALF8, HALF8, MASK8, ROUND], HALF8, MachineEncoding::new(6, 0x1, 0x2d, 0, 1).binary(0).tied(2).masked(3, false).floating();
    ReciprocalSh: "avx512fp16.mask.rcp.sh", [HALF8, HALF8, HALF8, MASK8], HALF8, MachineEncoding::new(6, 0x1, 0x4d, 0, 1).binary(0).tied(2).masked(3, false).floating();
    ReciprocalSqrtSh: "avx512fp16.mask.rsqrt.sh", [HALF8, HALF8, HALF8, MASK8], HALF8, MachineEncoding::new(6, 0x1, 0x4f, 0, 1).binary(0).tied(2).masked(3, false).floating();
    ClassSh: "avx512fp16.mask.fpclass.sh", [HALF8, BYTE, MASK8], MASK8, MachineEncoding::new(3, 0x0, 0x67, 0, 0).masked(2, false);
    CompareSh: "avx512fp16.mask.cmp.sh", [HALF8, HALF8, PREDICATE, MASK8, SAE], MASK8, MachineEncoding::new(3, 0x2, 0xc2, 0, 1).binary(0).masked(3, false).floating();
    MaxPh128: "avx512fp16.max.ph.128", [HALF8, HALF8], HALF8, MachineEncoding::new(5, 0, 0x5f, 0, 1).binary(0).floating();
    MaxPh256: "avx512fp16.max.ph.256", [HALF16, HALF16], HALF16, MachineEncoding::new(5, 0, 0x5f, 1, 1).binary(0).floating();
    MinPh128: "avx512fp16.min.ph.128", [HALF8, HALF8], HALF8, MachineEncoding::new(5, 0, 0x5d, 0, 1).binary(0).floating();
    MinPh256: "avx512fp16.min.ph.256", [HALF16, HALF16], HALF16, MachineEncoding::new(5, 0, 0x5d, 1, 1).binary(0).floating();
}
