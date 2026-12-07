#![feature(gen_blocks)]

struct Leftover(u32);
struct Packet {
    nested: (u32, Leftover),
    weight: u32,
}

fn main() {
    let mut packet = Packet {
        nested: (17, Leftover(53)),
        weight: 31,
    };
    let mut values = gen move {
        yield packet.nested.0;
        yield packet.weight;
    };
    let unused = packet.nested.1;
    packet.nested.0 = 79;
    packet.weight = 97;
    assert_eq!(values.next(), Some(17));
    assert_eq!(values.next(), Some(31));
    assert_eq!(values.next(), None);
    assert_eq!(values.next(), None);
    assert_eq!(unused.0, 53);
    assert_eq!(packet.nested.0 + packet.weight, 176);
    println!("generator captured fields 17 and 31; sibling remained 53");
}
