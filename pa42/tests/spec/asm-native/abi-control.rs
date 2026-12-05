use crate::arch::asm;

#[lang = "drop_glue"]
pub(crate) const unsafe fn drop_glue<T: PointeeSized>(_: &mut T)
where
    T: [const] Destruct,
{
}

impl Clone for u64 {
    fn clone(&self) -> Self {
        *self
    }
}
impl Copy for u64 {}

unsafe extern "C" {
    fn rg_c_clobber(value: u64) -> u64;
    fn rg_observe_clobber();
}

#[unsafe(no_mangle)]
pub extern "C" fn rg_clobbered_call(value: u64, preserved: u64) -> u64 {
    let mut result: u64;
    unsafe {
        asm!(
            "call {callee}",
            callee = sym rg_c_clobber,
            in("rdi") value,
            lateout("rax") result,
            clobber_abi("C"),
        );
        asm!(
            "xor {result}, {preserved}",
            result = inout(reg) result,
            preserved = in(reg) preserved,
            options(nomem, nostack),
        );
    }
    result
}

fn main() {
    unsafe { rg_observe_clobber() }
}
