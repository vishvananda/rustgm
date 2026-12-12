fn main() {
    let mut x = (1u32, 2u32);
    let m = &mut x.0;
    match x {
        (_, b)
            if {
                *m = 3;
                b == 2
            } => {}
        _ => {}
    }
}
