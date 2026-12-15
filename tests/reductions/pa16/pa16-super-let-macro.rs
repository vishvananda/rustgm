#![feature(allow_internal_unstable)]

#[allow_internal_unstable(super_let)]
macro_rules! keep_value {
    ($value:expr) => {{
        super let backing = $value;
        &backing
    }};
}

#[allow_internal_unstable(super_let)]
macro_rules! bind_value {
    ($name:ident, $value:expr) => {
        super let ref $name = $value;
    };
}

fn make() -> u8 {
    7
}

fn read(value: &u8) -> u8 {
    *value
}

fn main() {
    let reference = keep_value!(5u8);
    let observed = read({
        bind_value!(backing, make());
        backing
    });
    let extended = {
        bind_value!(backing, make());
        backing
    };
    if *reference != 5 || observed != 7 || read(extended) != 7 {
        loop {}
    }
}
