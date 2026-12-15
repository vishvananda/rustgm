#[unsafe(no_mangle)] pub extern "C" fn check() -> u32 { provider::nested(42u32) }
