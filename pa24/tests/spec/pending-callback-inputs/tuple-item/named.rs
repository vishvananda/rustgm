trait Values {
    type Item;
    fn first(self) -> Self::Item;
}

struct Row<K, T>(K, T);
struct Product { price: u32 }

impl<K, T> Values for Row<K, T> {
    type Item = (K, T);

    fn first(self) -> Self::Item {
        (self.0, self.1)
    }
}

fn read<I, K, T, F: FnOnce(T) -> u32>(source: I, value: F) -> u32
where
    I: Values<Item = (K, T)>,
{
    value(source.first().1)
}

fn main() {
    let product = Product { price: 42 };
    let result = read(Row(7u16, &product), |p| p.price);
    let _ = 1 / ((result == 42) as u32);
}
