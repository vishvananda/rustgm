#![feature(gen_blocks)]

fn main() {
    let _generator = gen {
        yield 7u8;
        yield false;
    };
}
