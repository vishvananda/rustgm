#![feature(diagnostic_on_unmatched_args)]
#![allow(internal_features)]
#[diagnostic::on_unmatched_args(
    message = "wrong input for {This}",
    label = "required named input",
    note = "use the {{name}} form",
    note = "the second note",
)]
macro_rules! read { (name) => { 7u8 } }
pub fn actual() -> u8 { read!(wrong) }
