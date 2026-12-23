#[global_allocator]
static ALLOC: std::alloc::System = std::alloc::System;

fn main() {
    println!("{}", provider::score(41u8));
}
