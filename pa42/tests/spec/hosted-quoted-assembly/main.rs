use std::arch::asm;

fn main() {
    let address: *const u8;
    unsafe {
        asm!(
            "lea {address}, [rip + 2f]",
            "jmp 3f",
            "2:",
            ".ascii \"a//b/*c\"",
            ".byte 0",
            "3:",
            address = lateout(reg) address,
            options(nomem, nostack, preserves_flags),
        );
    }
    // The numeric forward branch skips the data, whose exact bytes are
    // read from the instruction-relative address returned by the assembly.
    let bytes = unsafe { std::slice::from_raw_parts(address, 8) };
    assert_eq!(bytes, b"a//b/*c\0");
    println!("{:?}", bytes);
}
