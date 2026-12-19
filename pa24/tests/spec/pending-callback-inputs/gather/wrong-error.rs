trait Gather<X> {
    fn gather(item: X) -> Self;
}

struct Row<T>(T);
struct Checked<T, E>(T, E);
struct Bad;
struct Packet<T>(T);
struct Map<T, F>(T, F);

impl<T> Gather<T> for Row<T> {
    fn gather(item: T) -> Self {
        Row(item)
    }
}

impl<T, E, V: Gather<T>> Gather<Checked<T, E>> for Checked<V, E> {
    fn gather(item: Checked<T, E>) -> Self {
        Checked(V::gather(item.0), item.1)
    }
}

trait Items: Sized {
    type Item;
    fn first(self) -> Self::Item;
    fn collect<B: Gather<Self::Item>>(self) -> B {
        B::gather(self.first())
    }
}

impl<T> Packet<T> {
    fn map<B, F: FnOnce(T) -> B>(self, f: F) -> Map<T, F> {
        Map(self.0, f)
    }
}

impl<T, F: FnOnce(T) -> B, B> Items for Map<T, F> {
    type Item = B;
    fn first(self) -> B {
        (self.1)(self.0)
    }
}

fn main() {
    let wrap = |n: u32| Checked(n, Bad);
    let result: Checked<Row<Row<u32>>, u8> = Packet(Packet(42u32))
        .map(|group| group.map(wrap).collect())
        .collect::<Checked<_, _>>();
    let rows: Row<Row<u32>> = result.0;
    let _ = 1 / ((rows.0.0 == 42) as u32);
}
