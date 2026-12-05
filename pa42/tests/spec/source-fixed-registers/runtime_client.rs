#![feature(no_core,asm_native_fixture)]
#![no_core]
extern crate base;
#[unsafe(no_mangle)]pub extern "C" fn obs_eax(leaf:u32,sub_leaf:u32)->u32 {base::query::<u32>(leaf,sub_leaf).eax}
#[unsafe(no_mangle)]pub extern "C" fn obs_ebx(leaf:u32,sub_leaf:u32)->u32 {base::query::<u32>(leaf,sub_leaf).ebx}
#[unsafe(no_mangle)]pub extern "C" fn obs_ecx(leaf:u32,sub_leaf:u32)->u32 {base::query::<u32>(leaf,sub_leaf).ecx}
#[unsafe(no_mangle)]pub extern "C" fn obs_edx(leaf:u32,sub_leaf:u32)->u32 {base::query::<u32>(leaf,sub_leaf).edx}
#[unsafe(no_mangle)]pub extern "C" fn obs_signed(value:i32)->i32 {base::increment::<u32>(value)}
#[unsafe(no_mangle)]pub extern "C" fn obs_ordinary()->u32 {base::ordinary::<u32>(123)}
#[unsafe(no_mangle)]pub extern "C" fn obs_overlap()->u32 {base::late_split::<u32>(31)}
#[unsafe(no_mangle)]pub extern "C" fn obs_reverse()->u32 {base::late_reverse::<u32>(41)}
#[unsafe(no_mangle)]pub unsafe extern "C" fn obs_stream(address:usize,value:i32){unsafe{base::_mm_stream_si32(address as *mut i32,value);}}
#[unsafe(no_mangle)]pub extern "C" fn obs_narrow(value:u64)->u64{base::narrow::<u32>(value)}

#[unsafe(no_mangle)]
extern "C" fn obs_discarded_fixed(value: u32) -> u32 {
    base::discarded_fixed::<u8>(value)
}

#[unsafe(no_mangle)]
extern "C" fn obs_discarded_pointer(value: *mut u8) -> *mut u8 {
    base::discarded_pointer::<u8>(value)
}

#[unsafe(no_mangle)]
extern "C" fn obs_raw(value: u32) -> u32 {
    base::raw_template::<u8>(value)
}

#[unsafe(no_mangle)]
extern "C" fn obs_const_value() -> u32 {
    base::templated_constant::<41>()
}

#[unsafe(no_mangle)]
extern "C" fn obs_symbol() -> u64 {
    base::templated_symbol::<u8>()
}

#[unsafe(no_mangle)]
extern "C" fn obs_static_value() -> u32 {
    base::static_value::<u8>()
}

#[unsafe(no_mangle)]
extern "C" fn obs_sysv_clobber(value: u64) -> u64 {
    base::sysv_clobber::<u8>(value)
}

#[unsafe(no_mangle)]
extern "C" fn obs_win64_clobber(value: u64) -> u64 {
    base::win64_clobber::<u8>(value)
}

#[unsafe(no_mangle)]
extern "C" fn obs_output_only(value: u32) -> u32 {
    base::output_only::<u8>(value)
}

#[unsafe(no_mangle)]
unsafe extern "C" fn obs_narrow_fixed(lo: u8, hi: u16, result: *mut u16) -> u8 {
    unsafe { base::narrow_fixed::<u8>(lo, hi, result) }
}

#[unsafe(no_mangle)]
extern "C" fn obs_fixed_vector(value: f32) -> f32 {
    base::fixed_vector::<u8>(value)
}

#[unsafe(no_mangle)]
extern "C" fn obs_discard_vector(value: f32) -> f32 {
    base::discard_vector::<u8>(value)
}

#[unsafe(no_mangle)]
extern "C" fn obs_scalar_vector(value: f64) -> f64 {
    base::scalar_vector::<u8>(value)
}

#[unsafe(no_mangle)]
extern "C" fn obs_high_byte(value: u64) -> u64 {
    base::high_byte::<u8>(value)
}

#[unsafe(no_mangle)]
extern "C" fn obs_word_view(value: u16) -> u16 {
    base::word_view::<u8>(value)
}

#[unsafe(no_mangle)]
extern "C" fn obs_labelled_paths(value: u32) -> u32 {
    base::labelled_paths::<u8>(value)
}

#[unsafe(no_mangle)]
extern "C" fn obs_labelled_jump(value: u32) -> u32 {
    base::labelled_jump::<u8>(value)
}

#[unsafe(no_mangle)]
extern "C" fn obs_labelled_output(value: u32) -> u32 {
    base::labelled_output::<u8>(value)
}

#[unsafe(no_mangle)]
extern "C" fn obs_assembler_comments(value: u32) -> u32 {
    base::assembler_comments::<u8>(value)
}

#[unsafe(no_mangle)]
extern "C" fn obs_gpr_float(value: f32) -> f32 {
    base::gpr_float::<u8>(value)
}

#[unsafe(no_mangle)]
extern "C" fn obs_abcd_float(value: f64) -> f64 {
    base::abcd_float::<u8>(value)
}

#[unsafe(no_mangle)]
extern "C" fn obs_fixed_float(value: f32) -> f32 {
    base::fixed_float::<u8>(value)
}

#[unsafe(no_mangle)]
extern "C" fn obs_abcd_pointer(value: *mut u32) -> *mut u32 {
    base::abcd_pointer::<u8>(value)
}

#[unsafe(no_mangle)]
extern "C" fn obs_fixed_pointer(value: *mut u32) -> *mut u32 {
    base::fixed_pointer::<u8>(value)
}

#[unsafe(no_mangle)]
extern "C" fn obs_word_pointer(value: u64) -> *mut u32 {
    base::word_pointer::<u8>(value)
}

#[unsafe(no_mangle)]
extern "C" fn obs_xmm_pointer_word(value: *mut u32) -> u64 {
    base::xmm_pointer_word::<u8>(value)
}

#[unsafe(no_mangle)]
extern "C" fn obs_signed_word(value: u32) -> i32 {
    base::signed_word::<u8>(value)
}

#[unsafe(no_mangle)]
extern "C" fn obs_stop() -> ! {
    base::stop::<u8>()
}
