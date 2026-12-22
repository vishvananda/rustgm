struct Held<'a: 'static>(&'a u8);

fn prepare<'a>(_: &'a u8) {
    let _reader = |_: Held<'a>| {};
}

fn main() {}
