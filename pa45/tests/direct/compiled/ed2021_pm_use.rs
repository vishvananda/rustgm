ed2015_pm::emit_try_macro!();

#[ed2015_pm::replace_enum]
#[repr(u8)]
#[derive(Copy, Clone, PartialEq, Eq)]
pub enum StaleEnum {
    A = 1,
    B = 2,
}

fn main() {
    let x = try_val!(42u8);
    let r = Replaced(x);
    assert_eq!(r.0, 42);
}
