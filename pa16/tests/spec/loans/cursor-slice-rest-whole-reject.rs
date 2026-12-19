// The whole cursor is reborrowed while the element bound from it is live.
fn fill(mut s: &mut [u8]) {
    while let [x, rest @ ..] = s {
        let whole = &*s;
        *x = 1;
        s = rest;
        let _ = whole;
    }
}

fn main() {
    let mut data = [0u8; 3];
    fill(&mut data);
}
