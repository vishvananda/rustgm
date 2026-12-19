trait Get {
    type Out: ?Sized;
}
struct Wrap<T>(T);
fn make<G: Get>(_: &Wrap<[G::Out; 2]>) {}
fn main() {}
