type Packet = Result<[u8; 8], ()>;

#[inline(never)]
fn encode(word: u64, valid: bool) -> Packet {
    if valid {
        Ok(word.to_le_bytes())
    } else {
        Err(())
    }
}

#[inline(never)]
fn decode(packet: Packet) -> u64 {
    match packet {
        Ok(bytes) => u64::from_le_bytes(bytes),
        Err(()) => 37,
    }
}

#[unsafe(no_mangle)]
#[inline(never)]
pub fn relay_word(word: u64, valid: bool) -> u64 {
    let packet = encode(word, valid);
    decode(packet)
}

#[inline(never)]
fn three(input: u8) -> [u8; 3] {
    [input, 0x81, 0xfe]
}

#[inline(never)]
fn sum(bytes: [u8; 3]) -> u32 {
    u32::from(bytes[0]) + 2 * u32::from(bytes[1]) + 4 * u32::from(bytes[2])
}

#[unsafe(no_mangle)]
#[inline(never)]
pub fn relay_three(input: u8) -> u32 {
    sum(three(input))
}

#[inline(never)]
fn change(packet: &mut Packet) {
    if let Ok(bytes) = packet {
        bytes[7] ^= 0xff;
    }
}

#[inline(never)]
fn changed(word: u64) -> (u64, u64) {
    let mut packet = encode(word, true);
    let before = packet;
    change(&mut packet);
    (decode(before), decode(packet))
}

fn main() {
    assert_eq!(std::mem::size_of::<Packet>(), 9);
    for word in [0, 1, 0xfedc_ba98_7654_3210, u64::MAX] {
        assert_eq!(relay_word(word, true), word);
        assert_eq!(relay_word(word, false), 37);
        assert_eq!(changed(word), (word, word ^ 0xff00_0000_0000_0000));
    }
    for byte in [0, 0x80, 0xff] {
        assert_eq!(relay_three(byte), u32::from(byte) + 1274);
    }
    println!("compact relay ok");
}
