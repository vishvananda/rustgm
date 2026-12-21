unsafe extern "C" {
    #[link_name = "rg.elf.L0.twin.rg.data.0"]
    safe fn marker() -> u8;
}

fn main() {
    assert_eq!(left::byte(0), b'f');
    assert_eq!(right::byte(0), b's');
    assert_eq!(left::byte(1), b'i');
    assert_eq!(right::byte(1), b'e');
    assert_eq!(marker(), b'!');
}
