extern crate unused_impl_common;

pub struct Local;

impl unused_impl_common::Kind<Local> for () {
    fn kind_id(&self) -> u32 {
        99
    }
}
