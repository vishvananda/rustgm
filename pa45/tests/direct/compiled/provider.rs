#[global_allocator]
static ALLOC: std::alloc::System = std::alloc::System;

fn add_one(value: u32) -> u32 {
    value + 1
}

pub fn score<T: Into<u32>>(value: T) -> u32 {
    add_one(value.into())
}
