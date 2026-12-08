union Wide {
    head: u8,
    all: u64,
}

union Flag {
    bits: u32,
    flag: bool,
}

const fn initialize_and_repair() -> u64 {
    let mut wide = Wide { head: 7 };
    let mut flag = Flag { bits: 2 };
    unsafe {
        let wide_ref = &mut wide.all;
        *wide_ref = 0x0102_0304_0506_0725;
        let pointer = &raw mut flag.flag;
        let flag_ref = &mut *pointer;
        *flag_ref = true;
        if flag.flag && flag.bits == 1 && wide.head == 37 {
            wide.all
        } else {
            0
        }
    }
}

const REPAIRED: u64 = initialize_and_repair();

fn check(value: u64) -> u64 {
    1 / ((value == 0x0102_0304_0506_0725) as u64)
}

fn main() {
    let _ = check(REPAIRED);
}
