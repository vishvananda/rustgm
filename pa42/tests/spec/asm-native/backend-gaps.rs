#[lang = "drop"]
#[rustc_const_unstable(feature = "const_destruct", issue = "133214")]
pub const trait Drop {
    fn drop(&mut self);
}

impl Clone for i32 {
    fn clone(&self) -> Self { *self }
}
impl Copy for i32 {}

#[repr(simd)]
pub struct Wide32([f32; 8]);
#[repr(simd)]
pub struct Wide64([f32; 16]);

#[repr(C)]
pub struct Wrapped32 {
    lanes: Wide32,
}

#[repr(C)]
pub struct Tagged32 {
    lanes: Wide32,
    tag: i32,
}

#[repr(C)]
pub struct Wrapped64 {
    lanes: Wide64,
}

unsafe extern "C" {
    fn wide_peer(value: Wide32) -> Wide32;
    fn wrapped_peer(value: Wrapped32) -> Wrapped32;
    fn tagged_peer(value: Tagged32) -> Tagged32;
    fn assembly_cleanup();
    fn rg_observe();
}
unsafe extern "C-unwind" {
    fn assembly_thrower(which: i32) -> i32;
}

#[unsafe(no_mangle)]
#[target_feature(enable = "avx")]
pub unsafe extern "C" fn rustgm_wide(value: Wide32) -> Wide32 {
    unsafe { wide_peer(value) }
}

#[unsafe(no_mangle)]
#[target_feature(enable = "avx512f")]
pub unsafe extern "C" fn rustgm_widest(value: Wide64) -> Wide64 {
    value
}

#[unsafe(no_mangle)]
#[target_feature(enable = "avx")]
pub unsafe extern "C" fn rustgm_wrapped(value: Wrapped32) -> Wrapped32 {
    unsafe { wrapped_peer(value) }
}

#[unsafe(no_mangle)]
#[target_feature(enable = "avx")]
pub unsafe extern "C" fn rustgm_tagged(value: Tagged32) -> Tagged32 {
    unsafe { tagged_peer(value) }
}

#[unsafe(no_mangle)]
#[target_feature(enable = "avx512f")]
pub unsafe extern "C" fn rustgm_wrapped_widest(value: Wrapped64) -> Wrapped64 {
    value
}

type WideCallback = unsafe extern "C" fn(
    i32, f64, Wide32, Wide32, Wide32, Wide32, Wide32, Wide32, Wide32, Wide32, Wide32, i32,
) -> Wide32;

#[unsafe(no_mangle)]
#[target_feature(enable = "avx")]
pub unsafe extern "C" fn rustgm_exhaust_vector_registers(
    callback: WideCallback, first: i32, scale: f64,
    a: Wide32, b: Wide32, c: Wide32, d: Wide32, e: Wide32,
    f: Wide32, g: Wide32, h: Wide32, i: Wide32, last: i32,
) -> Wide32 {
    unsafe { callback(first, scale, a, b, c, d, e, f, g, h, i, last) }
}

unsafe extern "C" {
    fn variadic_wide_peer(fixed: Wide32, tag: i32, ...) -> i32;
}

#[unsafe(no_mangle)]
#[target_feature(enable = "avx")]
pub unsafe extern "C" fn rustgm_variadic_wide(fixed: Wide32, tail: Wide32, scale: f64) -> i32 {
    unsafe { variadic_wide_peer(fixed, 43, scale, tail) }
}

struct Guard;

impl Drop for Guard {
    fn drop(&mut self) {
        unsafe { assembly_cleanup() }
    }
}

#[unsafe(no_mangle)]
pub extern "C-unwind" fn invoke_assembly(which: i32, output: *mut i32, effect: *mut i32) {
    let _guard = Guard;
    let result: i32;
    unsafe {
        arch::asm!(
            "mov dword ptr [rdx], 77",
            "sub rsp, 32",
            "call {thrower}",
            "add rsp, 32",
            thrower = sym assembly_thrower,
            in("edi") which,
            in("rdx") effect,
            lateout("eax") result,
            clobber_abi("C"),
            options(may_unwind),
        );
        *output = result;
    }
}

fn main() {
    unsafe { rg_observe() }
}
