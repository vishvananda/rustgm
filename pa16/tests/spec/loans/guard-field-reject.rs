fn main() {
    let mut x = (1u32, 2u32);
    let m = &mut x.0;
    match x {
        (a, 2)
            if {
                *m = 3;
                a == 1
            } => {}
        _ => {}
    }
}
