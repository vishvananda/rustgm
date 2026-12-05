#![feature(const_trait_impl, diagnostic_on_const)]
#![allow(internal_features)]
const trait Measure {
    fn read() -> u8;
}

#[diagnostic::on_const(
    message = "ordinary Measure for {Self}",
    label = "requires a const implementation",
    note = "evaluate this at runtime",
)]
impl Measure for u8 {
    fn read() -> u8 { 42 }
}

pub const VALUE: u8 = <u16 as Measure>::read();
