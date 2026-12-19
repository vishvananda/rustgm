// A visit that keeps the element does not advance the cursor, so the next
// visit borrows the same element again while the kept one is live.
fn keep(mut s: &mut [u8]) -> u8 {
    let mut spare = 0;
    let mut last = &mut spare;
    loop {
        match s {
            [x, rest @ ..] => {
                if *x == 0 {
                    last = x;
                } else {
                    s = rest;
                }
            }
            [] => break,
        }
    }
    *last
}

fn main() {
    let mut data = [1u8, 0, 2];
    let _ = keep(&mut data);
}
