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

#[unsafe(no_mangle)]
pub extern "C" fn rg_asm_paths(value: u64) -> u64 {
    let mut result = 11;
    unsafe {
        asm!(
            "test {value}, {value}",
            "jz {zero}",
            "cmp {value}, 1",
            "je {one}",
            value = in(reg) value,
            zero = label { result = 71; },
            one = label { result = 91; },
            options(nomem, nostack),
        );
    }
    result
}

#[unsafe(no_mangle)]
pub extern "C" fn rg_asm_jump(value: u64) -> u64 {
    let result: u64;
    unsafe {
        asm!(
            "test {value}, {value}",
            "jz {zero}",
            "jmp {nonzero}",
            value = in(reg) value,
            zero = label { result = 17; },
            nonzero = label { result = 19; },
            options(nomem, nostack, noreturn),
        );
    }
    result
}

#[unsafe(no_mangle)]
pub extern "C" fn rg_asm_output(value: u64) -> u64 {
    let result: u64;
    unsafe {
        asm!(
            "test {value}, {value}",
            "mov {result}, 31",
            "jne {done}",
            "mov {result}, 29",
            value = in(reg) value,
            result = lateout(reg) result,
            done = label { return result; },
            options(nomem, nostack),
        );
    }
    result
}

unsafe extern "C" {
    fn rg_observe_labels();
}

fn main() {
    unsafe { rg_observe_labels() }
}
