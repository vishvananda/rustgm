// A result borrowed from a captured parameter is bounded by that capture's
// loan in the caller, and the caller may use it beside its own earlier borrow.
fn check(ok:bool){if !ok{let _=fail(0);}}fn fail(x:u8)->u8{1/x}

fn apply<T, U, F: FnMut(T) -> U>(input: T, mut f: F) -> U {
    f(input)
}

fn lookup(k: &u8) -> &u8 {
    let y = 3u8;
    let z = &y;
    let value = apply(0u8, |_| &*k);
    check(*value + *z == 10);
    value
}

fn main() {
    check(*lookup(&7) == 7);
}
