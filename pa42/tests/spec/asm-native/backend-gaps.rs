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

unsafe extern "C" {
    fn wide_peer(value: Wide32) -> Wide32;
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
