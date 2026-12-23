enum V {
    A(u32, u32),
    B(u32),
}
fn retest(p: &mut V) -> u32 {
    if let V::A(a, _) = p {
        if let V::B(_) = p {
            return 1;
        }
        *a = 1;
    }
    0
}
fn main() {}
