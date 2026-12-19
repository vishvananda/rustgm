// Each visit writes the first element and moves the cursor to the rest.
fn fill_before(mut s: &mut [u8]) {
    while let [x, rest @ ..] = s {
        *x = 1;
        s = rest;
    }
}

// The element bound on this visit stays usable after the overwrite.
fn fill_after(mut s: &mut [u8]) {
    while let [x, rest @ ..] = s {
        s = rest;
        *x = 2;
    }
}

fn count(mut s: &mut [u8]) -> u8 {
    let mut next = 1;
    loop {
        s = match s {
            [first, rest @ ..] => {
                *first = next;
                next += 1;
                rest
            }
            [] => return next,
        };
    }
}

fn main() {
    let mut data = [0u8; 3];
    fill_before(&mut data);
    fill_after(&mut data);
    let _ = count(&mut data);
}
