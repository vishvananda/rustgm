static START: u8 = 20;
static VALUES: [u8; 2] = [7, 15];

fn add(total: &mut u8, next: &'static u8) {
    *total += *next;
}

fn main() {
    let mut total = 0;
    add(&mut total, &START);
    add(&mut total, &VALUES[0]);
    add(&mut total, &VALUES[1]);
    if total != 42 {
        let _ = fail(0);
    }
}

fn fail(x: u8) -> u8 {
    1 / x
}
