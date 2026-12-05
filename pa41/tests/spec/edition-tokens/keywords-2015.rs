#![allow(non_camel_case_types)]
mod dyn {
    pub struct Value {
        pub await: u8,
    }
}

fn try(async: u8) -> dyn::Value {
    dyn::Value { await: async }
}

unsafe extern "C" {
    fn abort() -> !;
}

fn main() {
    if try(42).await != 42 {
        unsafe { abort() }
    }
}
