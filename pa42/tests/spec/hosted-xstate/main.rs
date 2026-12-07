#![allow(deprecated)]

use std::{
    arch::x86_64::{
        _mm_getcsr, _mm_setcsr, _xgetbv, _xrstor, _xrstor64, _xrstors, _xrstors64, _xsave,
        _xsave64, _xsavec, _xsavec64, _xsaveopt, _xsaveopt64, _xsaves, _xsaves64, _xsetbv,
    },
    hint::black_box,
};

#[repr(C, align(64))]
struct Image {
    before: [u8; 64],
    state: [u8; 1024],
    after: [u8; 64],
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rg_supervisor_state(operation: u32, image: *mut u8, mask: u64) {
    unsafe {
        match operation {
            0 => _xsaves(image, mask),
            1 => _xsaves64(image, mask),
            2 => _xrstors(image.cast_const(), mask),
            3 => _xrstors64(image.cast_const(), mask),
            _ => _xsetbv(0, mask),
        }
    }
}

macro_rules! round_trip {
    ($save:ident, $restore:ident) => {{
        let mut image = Image {
            before: [0xa5; 64],
            state: [0; 1024],
            after: [0x5a; 64],
        };
        let saved = unsafe { _mm_getcsr() };
        let wanted = saved ^ 0x2000;
        let restored = unsafe {
            _mm_setcsr(wanted);
            $save(black_box(image.state.as_mut_ptr()), black_box(3));
            _mm_setcsr(saved);
            $restore(black_box(image.state.as_ptr()), black_box(3));
            let restored = _mm_getcsr();
            _mm_setcsr(saved);
            restored
        };
        assert_eq!(restored, wanted);
        assert_eq!(black_box(image.before), [0xa5; 64]);
        assert_eq!(black_box(image.after), [0x5a; 64]);
    }};
}

fn main() {
    assert_eq!(unsafe { _xgetbv(0) } & 3, 3);
    round_trip!(_xsave, _xrstor);
    round_trip!(_xsave64, _xrstor64);
    if std::is_x86_feature_detected!("xsaveopt") {
        round_trip!(_xsaveopt, _xrstor);
        round_trip!(_xsaveopt64, _xrstor64);
    }
    if std::is_x86_feature_detected!("xsavec") {
        round_trip!(_xsavec, _xrstor);
        round_trip!(_xsavec64, _xrstor64);
    }
    println!("extended state instructions restored MXCSR and preserved the surrounding bytes");
}
