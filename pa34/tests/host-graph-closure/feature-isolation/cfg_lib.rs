#[cfg(feature = "enabled_path")]
pub fn gated_value() -> u32 {
    42
}

pub fn always_present() -> u32 {
    1
}
