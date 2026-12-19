// An annotated input is the closure's own lifetime. No caller region names
// it, so its escape into a captured slot stays the closure's own error.
fn check(ok:bool){if !ok{let _=fail(0);}}fn fail(x:u8)->u8{1/x}

struct Slot<'a>(&'a u32);

fn main() {
    let n = 1;
    let mut slot = Slot(&n);
    let mut keep = |p: &u32| {
        slot.0 = p;
    };
    let m = 2;
    keep(&m);
    check(*slot.0 == 2);
}
