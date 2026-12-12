struct W<F>(F);
fn proof<F: Clone>(_: W<F>) {}
fn main() {
    let x = 4u8;
    proof(W(move || x));
}
