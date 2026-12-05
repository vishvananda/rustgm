use crate::arch::asm;

fn main() {
    unsafe { asm!("nop", options(may_unwind)); }
}
