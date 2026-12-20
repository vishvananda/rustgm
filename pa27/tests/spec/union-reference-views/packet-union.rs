#[repr(C)]
struct Packet {
    tag: u8,
    flags: u8,
    payload: [u8],
}

union View<'a> {
    bytes: &'a [u8],
    packet: &'a Packet,
}

const fn packet(bytes: &[u8]) -> &Packet {
    unsafe { View { bytes }.packet }
}

const DATA: &[u8; 5] = &[99, 9, 8, 7, 6];
const SHORT: &[u8] = match DATA {
    [_, bytes @ .., _, _] => bytes,
};
const PACKET: &Packet = packet(SHORT);
const TAG: u8 = PACKET.tag;
const FLAGS: u8 = PACKET.flags;
const PAYLOAD: bool = match &PACKET.payload {
    [7, 6] => true,
    _ => false,
};

fn main() {
    check(TAG == 9);
    check(FLAGS == 8);
    check(PAYLOAD);
}
