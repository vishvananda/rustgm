#![no_main]
#[unsafe(no_mangle)] pub extern "C" fn left()->u8 { api::adjusted(4) }