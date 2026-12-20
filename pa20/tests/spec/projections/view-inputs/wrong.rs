struct ViewRepr<A> {
    field: A,
}
trait Storage {
    type Elem;
}
impl<T> Storage for ViewRepr<&T> {
    type Elem = T;
}
struct ArrayBase<S: Storage, D, A = <S as Storage>::Elem> {
    data: S,
    dims: D,
    value: A,
}
type ArrayView<'a, A, D> = ArrayBase<ViewRepr<&'a A>, D>;
type ArrayViewD<'a, A> = ArrayView<'a, A, usize>;
struct Gather;
impl Gather {
    fn both<T>(&self, index: &ArrayViewD<u64>) -> i64 {
        index.value as i64
    }
    fn gather<T>(&self, index: &ArrayViewD<i64>) -> i64 {
        self.both::<T>(index)
    }
}
fn fail(x: u32) {
    let _ = 1 / x;
}
fn main() {
    let n = 23i64;
    let value = ArrayBase {
        data: ViewRepr { field: &n },
        dims: 0usize,
        value: n,
    };
    if Gather.gather::<u8>(&value) != 23 {
        fail(0);
    }
}
