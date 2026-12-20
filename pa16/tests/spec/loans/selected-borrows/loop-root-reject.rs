fn test(flag: bool, take: bool) -> u8 {
    let mut x = 5u8;
    let body = &mut x;
    let result = if flag { &mut *body } else { body };
    let borrowed = &*result;
    let mut j = 0;
    while j < 2 {
        if j == 1 {
            x = 9;
        }
        j += 1;
    }
    if take { *borrowed } else { 3 }
}
fn main() {
    let _ = 1
        / ((test(true, true) == 5
            && test(false, true) == 5
            && test(true, false) == 3
            && test(false, false) == 3) as u8);
}
