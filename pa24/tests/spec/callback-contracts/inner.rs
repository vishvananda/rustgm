struct Pair<'a, T: 'a>(&'a u8, T);

fn check<'a, 'b, T>(value: &'b T, byte: &'a u8) {
    let outer = |_: Pair<'a, T>| {
        let inner = || {
            let saved: Option<&'a T> = None;
        };
        inner();
    };
}

fn main() {
    check(&1, &2);
}
