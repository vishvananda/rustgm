#[repr(C)]
struct Packet {
    tag: u8,
    flags: u8,
    payload: [u8],
}

const fn packet(bytes: &[u8]) -> &Packet {
    unsafe { &*(bytes as *const [u8] as *const Packet) }
}

const DATA: &[u8; 5] = &[99, 9, 8, 7, 6];
const SHORT: &[u8] = match DATA {
    [_, bytes @ .., _] => bytes,
};
const PACKET: &Packet = packet(SHORT);
fn main() {}
