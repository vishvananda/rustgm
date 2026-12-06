#![feature(gen_blocks)]

struct Packet {
    pair: (u32, u32),
    tail: u32,
}

fn main() {
    let mut items = gen {
        let input = (17_u32, 32_u32);
        let mut packet = Packet {
            pair: input,
            tail: 70,
        };
        yield packet.pair.0;
        packet.pair.1 = packet.pair.1 + packet.tail;
        yield packet.pair.1;
        yield packet.tail;
    };
    assert_eq!(items.next(), Some(17));
    assert_eq!(items.next(), Some(102));
    assert_eq!(items.next(), Some(70));
    assert_eq!(items.next(), None);
    assert_eq!(items.next(), None);
    println!("generator stored 17, 102, and 70 across yields");
}
