fn test(src: &mut u8) {
    let alias = &mut *src;
    match *alias {
        0 if {
            *src = 3;
            true
        } => {}
        _ => {}
    }
}
fn main() {}
