#[derive(Clone, Copy)]
struct E;
struct S<T: Copy>(T);
fn main() {
    let _f = S::<E>;
}
