#![allow(internal_features)]
#[diagnostic::on_unmatched_args(message = "inactive custom text")]
macro_rules! read { (name) => { 7u8 } }
pub fn actual() -> u8 { read!(wrong) }
