#![cfg_attr(rustc_oracle, feature(gen_blocks))]

fn main() {
    'outer: loop {
        let _generator = gen move {
            yield 1u8;
            continue 'outer;
        };
        break;
    }
}
