fn test(flag: bool, take: bool) -> u8 {
    let mut x = 5u8;
    let body = &mut x;
    let result = if flag { &mut *body } else { body };
    let borrowed = &*result;
    if take {
        let _ = 4u8;
    }
    let seen = *borrowed;
    if take { seen } else { 3 }
}
fn main() {
    let _ = 1
        / ((test(true, true) == 5
            && test(false, true) == 5
            && test(true, false) == 3
            && test(false, false) == 3) as u8);
}
