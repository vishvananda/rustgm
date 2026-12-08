#[repr(C, packed)]
struct Packed {
    prefix: u8,
    value: u32,
    suffix: u8,
}

const OBSERVED: [u32; 3] = {
    let mut packed = Packed {
        prefix: 3,
        value: 7,
        suffix: 11,
    };
    unsafe { core::ptr::write_bytes(&raw mut packed.value, 0xa5, 1) };
    [packed.prefix as u32, packed.value, packed.suffix as u32]
};

fn require(n: u32) -> u32 {
    1 / n
}

fn main() {
    let _ = require((OBSERVED[0] == 3 && OBSERVED[1] == 0xa5a5_a5a5 && OBSERVED[2] == 11) as u32);
}
