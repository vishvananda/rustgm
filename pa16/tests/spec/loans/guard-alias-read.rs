fn test(src: &mut u8) {
    let alias = &mut *src;
    match *alias {
        0 if {
            let _ = *alias;
            true
        } => {}
        _ => {}
    }
}
fn main() {}
