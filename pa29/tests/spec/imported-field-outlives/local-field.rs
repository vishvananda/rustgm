use base::{Flags, Names};

fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}

fn fail(x: u8) -> u8 {
    1 / x
}

// The imported supertrait `Base: 'static` gives `T: 'static` for `Names<T>`.
struct Mine<T: Flags>(Names<T>);

fn current<T: Flags>(mine: &Mine<T>) -> u8 {
    mine.0.flags[mine.0.index].bits()
}

fn main() {
    let mine = Mine(Names { flags: &[1u8, 2, 4], index: 2 });
    check(current(&mine) == 4);
}
