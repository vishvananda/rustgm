#![feature(gen_blocks)]

fn main() {
    let _generator = gen {
        let _: u8 = yield 7u8;
    };
}
