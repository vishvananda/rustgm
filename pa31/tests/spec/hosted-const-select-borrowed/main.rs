#![feature(core_intrinsics, const_clone, const_eval_select, const_trait_impl)]
#![allow(internal_features)]

use std::intrinsics::const_eval_select;

struct Packet(u32);

const impl Clone for Packet {
    fn clone(&self) -> Self {
        Packet(self.0)
    }
}

const fn duplicate<T: [const] Clone>(input: &T) -> T {
    input.clone()
}

fn runtime(_: &Packet) -> Packet {
    Packet(13)
}

const fn select(input: &Packet) -> u32 {
    const_eval_select((input,), duplicate::<Packet>, runtime).0
}

const FIRST: u32 = select(&Packet(31));

const SECOND: u32 = {
    let packet = Packet(47);
    select(&packet)
};

fn main() {
    println!("{FIRST} {SECOND} {}", select(&Packet(53)));
}
