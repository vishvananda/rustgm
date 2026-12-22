// The machine's vector operations for the portable SIMD intrinsics
// (src/lower/simdvector.rs): each SSE2 call's result against its lanes'
// scalar meaning over random and boundary lanes, then a hash map whose
// group probes are these calls. Prints one checksum line; exits 1 on a
// difference.
#![feature(portable_simd)]
use std::arch::x86_64::*;
use std::collections::HashMap;
use std::simd::prelude::*;

fn bytes(v: __m128i) -> [u8; 16] {
    unsafe { std::mem::transmute(v) }
}

fn vector(b: [u8; 16]) -> __m128i {
    unsafe { std::mem::transmute(b) }
}

fn next(state: &mut u64) -> u64 {
    *state ^= *state << 13;
    *state ^= *state >> 7;
    *state ^= *state << 17;
    *state
}

/// Lanes of `w` bytes of `a` and `b` joined by `f`.
fn lanes(a: [u8; 16], b: [u8; 16], w: usize, f: impl Fn(u64, u64) -> u64) -> [u8; 16] {
    let mut out = [0u8; 16];
    for k in 0..16 / w {
        let (mut x, mut y) = (0u64, 0u64);
        for i in 0..w {
            x |= (a[k * w + i] as u64) << (8 * i);
            y |= (b[k * w + i] as u64) << (8 * i);
        }
        let r = f(x, y);
        for i in 0..w {
            out[k * w + i] = (r >> (8 * i)) as u8;
        }
    }
    out
}

fn signed(x: u64, w: usize) -> i64 {
    let shift = 64 - 8 * w as u32;
    ((x << shift) as i64) >> shift
}

fn all(flag: bool) -> u64 {
    if flag { u64::MAX } else { 0 }
}

struct Tally {
    sum: u64,
    wrong: u32,
}

impl Tally {
    fn check(&mut self, what: &str, got: [u8; 16], want: [u8; 16]) {
        for (k, &byte) in got.iter().enumerate() {
            self.sum = self.sum.rotate_left(5) ^ (byte as u64 + k as u64);
        }
        if got != want {
            if self.wrong < 8 {
                println!("{what}: {got:02x?} is not {want:02x?}");
            }
            self.wrong += 1;
        }
    }
}

const EDGES: [u8; 8] = [0, 1, 0x7f, 0x80, 0x81, 0xfe, 0xff, 0x40];

fn operations(tally: &mut Tally) {
    let mut state = 0x9e37_79b9_7f4a_7c15u64;
    for round in 0..4000u32 {
        let (mut a, mut b) = ([0u8; 16], [0u8; 16]);
        for k in 0..16 {
            a[k] = next(&mut state) as u8;
            b[k] = next(&mut state) as u8;
            // Boundary bytes and equal lanes, so that every comparison
            // has both outcomes at every lane size.
            match (round + k as u32) % 7 {
                0 => a[k] = EDGES[(next(&mut state) % 8) as usize],
                1 => b[k] = EDGES[(next(&mut state) % 8) as usize],
                _ => {}
            }
        }
        let equal = next(&mut state);
        for k in 0..16 {
            if equal >> (k / (1 + round as usize % 4)) & 1 == 1 {
                b[k] = a[k];
            }
        }
        let (va, vb) = (vector(a), vector(b));
        unsafe {
            tally.check("and", bytes(_mm_and_si128(va, vb)), lanes(a, b, 8, |x, y| x & y));
            tally.check("or", bytes(_mm_or_si128(va, vb)), lanes(a, b, 8, |x, y| x | y));
            tally.check("xor", bytes(_mm_xor_si128(va, vb)), lanes(a, b, 8, |x, y| x ^ y));
            let add = |x: u64, y: u64| x.wrapping_add(y);
            let sub = |x: u64, y: u64| x.wrapping_sub(y);
            tally.check("add8", bytes(_mm_add_epi8(va, vb)), lanes(a, b, 1, add));
            tally.check("add16", bytes(_mm_add_epi16(va, vb)), lanes(a, b, 2, add));
            tally.check("add32", bytes(_mm_add_epi32(va, vb)), lanes(a, b, 4, add));
            tally.check("add64", bytes(_mm_add_epi64(va, vb)), lanes(a, b, 8, add));
            tally.check("sub8", bytes(_mm_sub_epi8(va, vb)), lanes(a, b, 1, sub));
            tally.check("sub16", bytes(_mm_sub_epi16(va, vb)), lanes(a, b, 2, sub));
            tally.check("sub32", bytes(_mm_sub_epi32(va, vb)), lanes(a, b, 4, sub));
            tally.check("sub64", bytes(_mm_sub_epi64(va, vb)), lanes(a, b, 8, sub));
            let eq = |x: u64, y: u64| all(x == y);
            tally.check("eq8", bytes(_mm_cmpeq_epi8(va, vb)), lanes(a, b, 1, eq));
            tally.check("eq16", bytes(_mm_cmpeq_epi16(va, vb)), lanes(a, b, 2, eq));
            tally.check("eq32", bytes(_mm_cmpeq_epi32(va, vb)), lanes(a, b, 4, eq));
            for (w, gt, lt) in [
                (1, bytes(_mm_cmpgt_epi8(va, vb)), bytes(_mm_cmplt_epi8(va, vb))),
                (2, bytes(_mm_cmpgt_epi16(va, vb)), bytes(_mm_cmplt_epi16(va, vb))),
                (4, bytes(_mm_cmpgt_epi32(va, vb)), bytes(_mm_cmplt_epi32(va, vb))),
            ] {
                tally.check("gt", gt, lanes(a, b, w, |x, y| all(signed(x, w) > signed(y, w))));
                tally.check("lt", lt, lanes(a, b, w, |x, y| all(signed(x, w) < signed(y, w))));
            }
            let mask = _mm_movemask_epi8(va);
            let mut want = 0i32;
            for k in 0..16 {
                want |= ((a[k] >> 7) as i32) << k;
            }
            let mut pair = [0u8; 16];
            pair[..4].copy_from_slice(&mask.to_le_bytes());
            let mut wanted = [0u8; 16];
            wanted[..4].copy_from_slice(&want.to_le_bytes());
            tally.check("movemask", pair, wanted);
        }
    }
}

fn tables(tally: &mut Tally) {
    let mut state = 0x2545_f491_4f6c_dd1du64;
    let mut map: HashMap<u64, u64> = HashMap::new();
    let mut keys = Vec::new();
    for round in 0..40_000u64 {
        let key = next(&mut state) % 30_000;
        match round % 5 {
            0 | 1 | 2 => {
                if map.insert(key, round).is_none() {
                    keys.push(key);
                }
            }
            3 => {
                if let Some(&value) = map.get(&key) {
                    tally.sum = tally.sum.rotate_left(7) ^ value;
                }
            }
            _ => {
                if let Some(value) = map.remove(&key) {
                    tally.sum = tally.sum.rotate_left(3) ^ value;
                }
            }
        }
    }
    let mut total = 0u64;
    for key in &keys {
        if let Some(&value) = map.get(key) {
            total = total.wrapping_add(key ^ value);
        }
    }
    let mut listed: Vec<(u64, u64)> = map.iter().map(|(&k, &v)| (k, v)).collect();
    listed.sort_unstable();
    for (key, value) in listed {
        tally.sum = tally.sum.rotate_left(11) ^ key.wrapping_mul(31).wrapping_add(value);
    }
    println!("{} keys, {total:016x}", map.len());
}

/// The lane repeated: a multiplication and two halves, with no store of a
/// lane.
#[unsafe(no_mangle)]
#[inline(never)]
fn splat8(x: i8) -> __m128i {
    unsafe { _mm_set1_epi8(x) }
}
#[unsafe(no_mangle)]
#[inline(never)]
fn splat16(x: i16) -> __m128i {
    unsafe { _mm_set1_epi16(x) }
}
#[unsafe(no_mangle)]
#[inline(never)]
fn splat32(x: i32) -> __m128i {
    unsafe { _mm_set1_epi32(x) }
}
#[unsafe(no_mangle)]
#[inline(never)]
fn splat64(x: i64) -> __m128i {
    unsafe { _mm_set1_epi64x(x) }
}
/// Shuffles whose index vector an inline constant writes (the byte
/// shift's is a block with branches): its lanes are known, so no index is
/// computed or checked when it runs.
#[unsafe(no_mangle)]
#[inline(never)]
fn interleave(a: __m128i, b: __m128i) -> __m128i {
    unsafe { _mm_unpacklo_epi8(a, b) }
}
#[unsafe(no_mangle)]
#[inline(never)]
fn shift(a: __m128i) -> __m128i {
    unsafe { _mm_slli_si128::<5>(a) }
}

fn repeated(tally: &mut Tally, state: &mut u64) {
    for _ in 0..64 {
        let x = next(state);
        let each = |w: usize| std::array::from_fn(|i| x.to_le_bytes()[i % w]);
        tally.check("splat8", bytes(splat8(x as i8)), each(1));
        tally.check("splat16", bytes(splat16(x as i16)), each(2));
        tally.check("splat32", bytes(splat32(x as i32)), each(4));
        tally.check("splat64", bytes(splat64(x as i64)), each(8));
        let y = next(state);
        let a: [u8; 16] = std::array::from_fn(|i| (x >> (i * 3)) as u8);
        let b: [u8; 16] = std::array::from_fn(|i| (y >> (i * 3)) as u8);
        let mixed = std::array::from_fn(|i| if i % 2 == 0 { a[i / 2] } else { b[i / 2] });
        tally.check("interleave", bytes(interleave(vector(a), vector(b))), mixed);
        let moved = std::array::from_fn(|i| if i < 5 { 0 } else { a[i - 5] });
        tally.check("shift", bytes(shift(vector(a))), moved);
    }
}

/// Portable SIMD's masks: a comparison is one operation, or two and ones,
/// and `to_bitmask` moves the mask whole through its resizing to its own
/// length (a shuffle that names every lane in order).
#[unsafe(no_mangle)]
#[inline(never)]
fn both(a: u8x16, b: u8x16, c: u8x16) -> u16 {
    (a.simd_eq(b) & a.simd_eq(c)).to_bitmask() as u16
}
#[unsafe(no_mangle)]
#[inline(never)]
fn differs(a: u8x16, b: u8x16) -> u16 {
    a.simd_ne(b).to_bitmask() as u16
}
#[unsafe(no_mangle)]
#[inline(never)]
fn at_most(a: i8x16, b: i8x16) -> u16 {
    a.simd_le(b).to_bitmask() as u16
}

fn masks(tally: &mut Tally, state: &mut u64) {
    let bits = |f: &dyn Fn(usize) -> bool| (0..16).fold(0u16, |m, k| m | (f(k) as u16) << k);
    for round in 0..256u32 {
        let [a, mut b, mut c]: [[u8; 16]; 3] = std::array::from_fn(|_| {
            let (x, y) = (next(state), next(state));
            std::array::from_fn(|i| ((if i < 8 { x } else { y }) >> (8 * (i % 8))) as u8)
        });
        let same = next(state);
        for k in 0..16 {
            match same >> (2 * k) & 3 {
                0 => (b[k], c[k]) = (a[k], a[k]),
                1 => b[k] = a[k],
                2 => c[k] = a[k].wrapping_add(round as u8 & 1),
                _ => {}
            }
        }
        let [va, vb, vc] = [a, b, c].map(u8x16::from_array);
        let signed = [a, b].map(|v| i8x16::from_array(v.map(|x| x as i8)));
        let ordered = |f: fn(&i8, &i8) -> bool| bits(&|k| f(&signed[0][k], &signed[1][k]));
        for (what, got, want) in [
            ("both", both(va, vb, vc), bits(&|k| a[k] == b[k] && a[k] == c[k])),
            ("ne", differs(va, vb), bits(&|k| a[k] != b[k])),
            ("le", at_most(signed[0], signed[1]), ordered(i8::le)),
            ("ge", signed[0].simd_ge(signed[1]).to_bitmask() as u16, ordered(i8::ge)),
            ("lt", va.simd_lt(vb).to_bitmask() as u16, bits(&|k| a[k] < b[k])),
        ] {
            tally.check(what, [got; 8].map(u16::to_le_bytes).concat().try_into().unwrap(),
                [want; 8].map(u16::to_le_bytes).concat().try_into().unwrap());
        }
        // Widened with a set lane, narrowed, reversed, rotated.
        let wide: Mask<i8, 32> = va.simd_eq(vb).resize(true);
        let kept: Mask<i8, 8> = va.simd_eq(vb).resize(true);
        let want = bits(&|k| a[k] == b[k]);
        assert_eq!(wide.to_bitmask(), want as u64 | 0xffff_0000);
        assert_eq!(kept.to_bitmask(), want as u64 & 0xff);
        assert_eq!(va.reverse().to_array(), std::array::from_fn(|k| a[15 - k]));
        assert_eq!(va.rotate_elements_left::<5>().to_array(), std::array::from_fn(|k| a[(k + 5) % 16]));
        let signs: Simd<i16, 16> = signed[0].cast();
        assert_eq!(signs.to_array(), std::array::from_fn(|k| a[k] as i8 as i16));
        let retyped: i8x16 = va.cast();
        assert_eq!(retyped.to_array(), a.map(|x| x as i8));
    }
}

fn main() {
    let mut tally = Tally { sum: 0, wrong: 0 };
    operations(&mut tally);
    tables(&mut tally);
    repeated(&mut tally, &mut 0x6a09_e667_f3bc_c908);
    masks(&mut tally, &mut 0x510e_527f_ade6_82d1);
    println!("{:016x} {}", tally.sum, tally.wrong);
    if tally.wrong != 0 {
        std::process::exit(1);
    }
}
