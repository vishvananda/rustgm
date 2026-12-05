#![deny(bare_trait_objects)]

pub trait Shape {}
#[allow(bare_trait_objects)]
pub fn permitted(_: &Shape) {}
pub fn rejected(_: &Shape) {}
