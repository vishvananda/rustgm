//! Integer operations that map to one baseline SSE2 register.
use super::super::model::OperandKind;
use super::{
    Binary, BinaryOp, Builder, Convert, Missing, Operand, Result, Sequence, Slot, Ty, VectorOp,
    constant_lane, shuffle_index,
};

fn packed(lane: Ty, lanes: u16) -> bool {
    matches!(
        lane,
        Ty::I8 | Ty::U8 | Ty::I16 | Ty::U16 | Ty::I32 | Ty::U32 | Ty::I64
    ) && lane.width() * u32::from(lanes) == 128
}

pub(super) fn arithmetic(op: BinaryOp, lane: Ty, lanes: u16) -> Option<VectorOp> {
    if !packed(lane, lanes) {
        return None;
    }
    Some(match (op, lane.width()) {
        (BinaryOp::BitAnd, _) => VectorOp::And,
        (BinaryOp::BitOr, _) => VectorOp::Or,
        (BinaryOp::BitXor, _) => VectorOp::Xor,
        (BinaryOp::Add, 8) => VectorOp::AddBytes,
        (BinaryOp::Add, 16) => VectorOp::AddWords,
        (BinaryOp::Add, 32) => VectorOp::AddDwords,
        (BinaryOp::Add, 64) => VectorOp::AddQwords,
        (BinaryOp::Sub, 8) => VectorOp::SubBytes,
        (BinaryOp::Sub, 16) => VectorOp::SubWords,
        (BinaryOp::Sub, 32) => VectorOp::SubDwords,
        (BinaryOp::Sub, 64) => VectorOp::SubQwords,
        _ => return None,
    })
}

// SSE2 has signed greater-than and bitwise equality through 32 bits.
// Exchange the arguments or complement the full mask for the other relations.
pub(super) fn comparison(
    op: BinaryOp,
    (from, signed): (Ty, bool),
    to: Ty,
    lanes: u16,
) -> Option<(VectorOp, bool, bool)> {
    if !packed(from, lanes) || from.width() != to.width() {
        return None;
    }
    let equality = matches!(op, BinaryOp::Eq | BinaryOp::Ne);
    if !equality && !signed {
        return None;
    }
    let operation = match (equality, from.width()) {
        (true, 8) => VectorOp::CompareEqualBytes,
        (true, 16) => VectorOp::CompareEqualWords,
        (true, 32) => VectorOp::CompareEqualDwords,
        (false, 8) => VectorOp::CompareGreaterBytes,
        (false, 16) => VectorOp::CompareGreaterWords,
        (false, 32) => VectorOp::CompareGreaterDwords,
        _ => return None,
    };
    let swap = matches!(op, BinaryOp::Lt | BinaryOp::Ge);
    let negate = matches!(op, BinaryOp::Ne | BinaryOp::Le | BinaryOp::Ge);
    Some((operation, swap, negate))
}

pub(super) fn splat(build: &mut Builder, lane: Ty, lanes: u16, value: Operand) -> Option<Operand> {
    if !packed(lane, lanes) {
        return None;
    }
    // Keep only the lane bits even when the operand is a signed constant.
    let mask = (1u128 << lane.width()) - 1;
    let repeat = u128::from(u64::MAX) / mask;
    let word = match value.kind() {
        OperandKind::Small(bits) => build.int((u128::from(bits) & mask) * repeat),
        OperandKind::Literal(index) => {
            let bits = u128::from_le_bytes(build.body.literals[index as usize].bits);
            build.int((bits & mask) * repeat)
        }
        _ if lane == Ty::I64 => value,
        _ => {
            let lane = build.convert(Convert::ZExt, Ty::I64, lane, value);
            let repeat = build.int(repeat);
            build.binary(Binary::Mul, Ty::I64, lane, repeat)
        }
    };
    let half = build.vector(VectorOp::FromI64, word, None);
    Some(build.vector(VectorOp::UnpackLowI64, half, Some(half)))
}

// Group consecutive lanes only within one input. Even a shuffle spanning
// the end of the left vector and start of the right needs separate reads.
pub(super) fn shuffle(
    build: &mut Builder,
    (inputs, slot): ([Slot; 2], Slot),
    (input, output, width): (u32, u32, u32),
    lane: Ty,
    indices: &Sequence<'_>,
) -> Result<()> {
    let pick = |at: u32| {
        let value = match indices {
            Sequence::Fields(fields) => *fields
                .get(at as usize)
                .ok_or(Missing("SIMD shuffle input"))?,
            Sequence::Repeat(value, _) => *value,
            Sequence::Union(..) => return Err(Missing("SIMD shuffle sequence")),
        };
        shuffle_index(value).ok_or(Missing("SIMD shuffle index"))
    };
    let mut dest = 0;
    while dest < output {
        let index = pick(dest)?;
        let source = *inputs
            .get((index / input) as usize)
            .ok_or(Missing("SIMD shuffle source"))?;
        let start = index % input;
        let mut count = 1;
        while dest + count < output && start + count < input && pick(dest + count)? == index + count
        {
            count += 1;
        }
        let from = constant_lane(build, source, start * width);
        let to = constant_lane(build, slot, dest * width);
        if count == 1 {
            let value = build.load_memory(lane, from);
            build.store_memory(lane, value, to);
        } else {
            build.copy_object(u64::from(count * width), width, from, to);
        }
        dest += count;
    }
    Ok(())
}
