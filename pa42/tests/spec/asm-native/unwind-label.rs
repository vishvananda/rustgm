use crate::arch::asm;

fn main() {
    unsafe { asm!("jmp {exit}", exit = label {}, options(may_unwind)); }
}
