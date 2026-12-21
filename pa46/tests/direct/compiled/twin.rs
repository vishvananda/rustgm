#[cfg(first)]
const TAG: &[u8] = b"first";
#[cfg(not(first))]
const TAG: &[u8] = b"second";

#[inline(never)]
fn tag<T: Into<usize>>(index: T) -> u8 {
    TAG[index.into()]
}

pub fn byte(index: u8) -> u8 {
    tag(index)
}

// An exact external symbol is allowed to resemble a compiler-generated name.
#[cfg(first)]
#[unsafe(export_name = "rg.elf.L0.twin.rg.data.0")]
pub extern "C" fn marker() -> u8 {
    b'!'
}
