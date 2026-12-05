use crate::arch::asm;

impl<T> Clone for *const T {
    fn clone(&self) -> Self {
        *self
    }
}
impl<T> Copy for *const T {}

impl Clone for u32 {
    fn clone(&self) -> Self {
        *self
    }
}
impl Copy for u32 {}

impl Clone for i32 {
    fn clone(&self) -> Self {
        *self
    }
}
impl Copy for i32 {}

impl Clone for usize {
    fn clone(&self) -> Self {
        *self
    }
}
impl Copy for usize {}

#[unsafe(no_mangle)]
pub extern "C" fn rg_pointer_word(pointer: *const u32) -> usize {
    let word: usize;
    unsafe {
        asm!("mov {value}, {value}", value = inout(reg) pointer => word,
             options(nomem, nostack, preserves_flags));
    }
    word
}

#[unsafe(no_mangle)]
pub extern "C" fn rg_word_pointer(word: usize) -> *const u32 {
    let pointer: *const u32;
    unsafe {
        asm!("mov {value}, {value}", value = inlateout(reg) word => pointer,
             options(nomem, nostack, preserves_flags));
    }
    pointer
}

#[unsafe(no_mangle)]
pub extern "C" fn rg_xmm_pointer_word(pointer: *const u32) -> usize {
    let word: usize;
    unsafe {
        asm!("movq {value}, {value}", value = inout(xmm_reg) pointer => word,
             options(nomem, nostack, preserves_flags));
    }
    word
}

#[unsafe(no_mangle)]
pub extern "C" fn rg_signed_word(word: u32) -> i32 {
    let signed: i32;
    unsafe {
        asm!("mov {value:e}, {value:e}", value = inout(reg) word => signed,
             options(nomem, nostack, preserves_flags));
    }
    signed
}

unsafe extern "C" {
    fn rg_observe_tied();
}

fn main() {
    unsafe { rg_observe_tied() }
}
