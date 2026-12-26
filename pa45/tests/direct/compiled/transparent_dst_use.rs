use transparent_dst_dep::{DATA, EMPTY, HOLDER};

const DATA_LEN: usize = DATA.len();
const FIRST_BYTE: u8 = DATA.as_bytes()[0];
const HELD: u32 = HOLDER.0;

fn main() {
    assert_eq!(EMPTY.len(), 0);
    assert_eq!(DATA_LEN, 4);
    assert_eq!(FIRST_BYTE, 10);
    assert_eq!(DATA.as_bytes(), &[10, 20, 30, 40]);
    assert_eq!(HELD, 99);
}
