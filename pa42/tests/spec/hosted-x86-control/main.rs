#![allow(deprecated)]

use std::{
    arch::x86_64::{
        __m128i, _mm_clflush, _mm_getcsr, _mm_lfence, _mm_maskmoveu_si128, _mm_mfence, _mm_setcsr,
        _mm_sfence,
    },
    hint::black_box,
    mem::transmute,
    sync::atomic::{AtomicU32, Ordering::Relaxed},
};

static WORD: AtomicU32 = AtomicU32::new(0);

fn main() {
    unsafe {
        let original = _mm_getcsr();
        let changed = original ^ 0x2000;
        _mm_setcsr(changed);
        let observed = _mm_getcsr();
        _mm_setcsr(original);
        assert_eq!(observed, changed);
        assert_eq!(_mm_getcsr(), original);

        WORD.store(17, Relaxed);
        _mm_sfence();
        let first = WORD.load(Relaxed);
        _mm_lfence();
        WORD.store(first + 24, Relaxed);
        _mm_mfence();
        assert_eq!(WORD.load(Relaxed), 41);

        let data = black_box([13u8, 27, 49]);
        _mm_clflush(black_box(&data[1]));
        _mm_mfence();
        assert_eq!(black_box(data), [13, 27, 49]);
    }
    masked_store();
    println!("MXCSR restored, three x86 fences, cache line flushed, masked bytes stored");
}

#[repr(align(16))]
struct Aligned([u8; 18]);

fn masked_store() {
    let data = black_box([1u8, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16]);
    let mask = black_box([
        0x80u8, 1, 0, 0xff, 0x7f, 0x81, 0x40, 0xa0, 0, 0xfe, 0, 0, 0x80, 0, 0xff, 0x80,
    ]);
    let mut storage = Aligned([0xa5; 18]);
    unsafe {
        let address = storage.0.as_mut_ptr().add(1).cast::<i8>();
        _mm_maskmoveu_si128(
            transmute::<[u8; 16], __m128i>(data),
            transmute::<[u8; 16], __m128i>(black_box([0; 16])),
            address,
        );
        _mm_sfence();
        assert_eq!(black_box(storage.0), [0xa5; 18]);
        _mm_maskmoveu_si128(
            transmute::<[u8; 16], __m128i>(data),
            transmute::<[u8; 16], __m128i>(mask),
            address,
        );
        _mm_sfence();
    }
    assert_eq!(
        black_box(storage.0),
        [
            0xa5, 1, 0xa5, 0xa5, 4, 0xa5, 6, 0xa5, 8, 0xa5, 10, 0xa5, 0xa5, 13, 0xa5, 15, 16, 0xa5
        ]
    );
}
