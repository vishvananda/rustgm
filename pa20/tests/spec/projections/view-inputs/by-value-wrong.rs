trait Storage {
    type Elem;
}
struct Repr<T>(T);
impl<T> Storage for Repr<&T> {
    type Elem = T;
}
struct Base<S: Storage, A = <S as Storage>::Elem>(S, A);
type View<'a, T> = Base<Repr<&'a T>>;
type Row<'a> = View<'a, u32>;

struct Reader;
impl Reader {
    fn element(&self, row: Row) -> u16 {
        row.1
    }
}
fn main() {
    let value = 12u32;
    let row: Row = Base(Repr(&value), 7);
    let item = Reader.element(row);
    let _ = 1 / ((item == 7) as u32);
}
