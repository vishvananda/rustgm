#![deny(unreachable_code)]

fn main() {
    return;
    #[cfg_attr(not(reject), allow(unreachable_code))]
    let _value = 31;
}
