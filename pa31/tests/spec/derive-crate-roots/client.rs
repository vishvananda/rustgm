#![feature(no_core)]
#![no_core]
// The derives come from `base`. Each copied `$crate` names the crate of the
// macro that wrote it: `base` for `base::declare!`, this crate for `local!`.
use base::{Eq, PartialEq, derive};
macro_rules! local {
    ($(#[$outer:meta])* $vis:vis struct $name:ident) => {
        $(#[$outer])* $vis struct $name($crate::Inner);
    };
}
#[derive(PartialEq, Eq)]
pub struct Inner(pub u8);
local! {
    #[derive(PartialEq, Eq)]
    pub struct Local
}
base::declare! {
    #[derive(PartialEq, Eq)]
    pub struct Imported(u8)
}
pub fn same(left: &Local, right: &Local) -> bool {
    left.eq(right)
}
pub fn equal(left: &Imported, right: &Imported) -> bool {
    left.eq(right)
}
