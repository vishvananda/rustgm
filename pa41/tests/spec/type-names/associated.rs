#![warn(non_camel_case_types)]

trait Packet {
    type item;
}

impl Packet for u8 {
    type item = u8;
}
