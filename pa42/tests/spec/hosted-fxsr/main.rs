#![allow(deprecated)]

use std::{
    arch::x86_64::{_fxrstor, _fxrstor64, _fxsave, _fxsave64, _mm_getcsr, _mm_setcsr},
    hint::black_box,
};

#[repr(C, align(16))]
struct Image {
    before: [u8; 16],
    state: [u8; 512],
    after: [u8; 16],
}

impl Image {
    fn new() -> Self {
        Self {
            before: [0xa5; 16],
            state: [0; 512],
            after: [0x5a; 16],
        }
    }

    fn mxcsr(&self) -> u32 {
        let [a, b, c, d] = [
            self.state[24],
            self.state[25],
            self.state[26],
            self.state[27],
        ];
        u32::from_le_bytes([a, b, c, d])
    }

    fn check_edges(&self) {
        assert_eq!(black_box(self.before), [0xa5; 16]);
        assert_eq!(black_box(self.after), [0x5a; 16]);
    }
}

fn main() {
    let mut narrow = Image::new();
    let mut wide = Image::new();
    let (original, altered, restored_wide, restored_narrow) = unsafe {
        let original = _mm_getcsr();
        let altered = original ^ 0x2000;
        _fxsave(black_box(narrow.state.as_mut_ptr()));
        _mm_setcsr(altered);
        _fxsave64(black_box(wide.state.as_mut_ptr()));

        _mm_setcsr(original);
        _fxrstor64(black_box(wide.state.as_ptr()));
        let restored_wide = _mm_getcsr();
        _fxrstor(black_box(narrow.state.as_ptr()));
        let restored_narrow = _mm_getcsr();
        _mm_setcsr(original);
        (original, altered, restored_wide, restored_narrow)
    };
    assert_eq!(narrow.mxcsr(), original);
    assert_eq!(wide.mxcsr(), altered);
    assert_eq!(restored_wide, altered);
    assert_eq!(restored_narrow, original);
    narrow.check_edges();
    wide.check_edges();
    println!("saved and restored both FXSR formats with intact sentinels");
}
