impl Clone for i32 {
    fn clone(&self) -> Self {
        *self
    }
}
impl Copy for i32 {}

unsafe extern "C" {
    fn assembly_thrower(which: i32) -> i32;
}

pub unsafe fn templated_unwind<T>(which: i32, output: *mut i32, effect: *mut i32) {
    let result: i32;
    unsafe {
        arch::asm!(
            "mov dword ptr [rdx], 77",
            "call {thrower}",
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
