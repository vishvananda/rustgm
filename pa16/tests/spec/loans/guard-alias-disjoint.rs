fn test(src: &mut u8) {
    let mut x = 4;
    let alias = &mut *src;
    match *alias {
        0 if {
            x = 3;
            true
        } => {}
        _ => {}
    }
}
fn main() {}
