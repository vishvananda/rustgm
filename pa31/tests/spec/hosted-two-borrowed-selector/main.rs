#![feature(core_intrinsics, const_clone, const_eval_select, const_trait_impl)]
#![allow(internal_features)]

use std::intrinsics::const_eval_select;

struct Packet(u32);
struct Label(u16);

const impl Clone for Packet {
    fn clone(&self) -> Self {
        Packet(self.0)
    }
}

const impl Clone for Label {
    fn clone(&self) -> Self {
        Label(self.0)
    }
}

const fn duplicate<T: [const] Clone, U: [const] Clone>(left: &T, right: &U) -> (T, U) {
    (left.clone(), right.clone())
}

fn runtime(_: &Packet, _: &Label) -> (Packet, Label) {
    (Packet(13), Label(17))
}

const fn select(left: &Packet, right: &Label) -> (u32, u16) {
    let (value, label) = const_eval_select((left, right), duplicate::<Packet, Label>, runtime);
    (value.0, label.0)
}

static SHARED: Packet = Packet(31);
const MIXED: (u32, u16) = {
    let label = Label(47);
    select(&SHARED, &label)
};
const LOCALS: (u32, u16) = {
    let packet = Packet(53);
    {
        let label = Label(61);
        select(&packet, &label)
    }
};

fn main() {
    let native = select(&Packet(71), &Label(73));
    println!(
        "{} {} {} {} {} {}",
        MIXED.0, MIXED.1, LOCALS.0, LOCALS.1, native.0, native.1
    );
}
