mod generated {
    include!(concat!(env!("OUT_DIR"), "/table.rs"));
}

pub fn total() -> u32 {
    generated::TABLE.len()
}

pub const STAMP: &str = env!("LEAF_STAMP");
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[cfg(leaf_generated)]
pub fn configured() -> bool {
    true
}
