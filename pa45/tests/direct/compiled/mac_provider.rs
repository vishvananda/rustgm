#[macro_export]
macro_rules! emit_val { () => { $crate::helper() }; }
pub fn helper() -> i32 { mac_leaf::value() + 92 }
