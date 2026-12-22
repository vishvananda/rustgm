use std::marker::PhantomData;

#[derive(Clone, Copy)]
struct Read<'a>(&'a u8);
struct Entry<B, T>(B, PhantomData<T>);

impl<'a, T: 'a> Copy for Entry<Read<'a>, T> {}
impl<'a, T: 'a> Clone for Entry<Read<'a>, T> {
    fn clone(&self) -> Self {
        *self
    }
}

struct Table<'a, T>(&'a u8, PhantomData<T>);
enum Position<B, T> {
    Item(Entry<B, T>),
    End,
}

impl<'a, T: 'a> Table<'a, T> {
    fn visit(self, mut f: impl FnMut(Position<Read<'a>, T>)) {
        f(Position::Item(Entry(Read(self.0), PhantomData)));
        f(Position::End);
    }

    fn sum(self) -> u8 {
        let mut sum = 0;
        self.visit(|position| {
            if let Position::Item(entry) = position {
                let other = entry;
                sum += *other.0.0 + *entry.0.0;
            }
        });
        sum
    }
}

#[cfg(missing_bound)]
fn duplicate<'a, T>(input: Entry<Read<'a>, T>) -> (Entry<Read<'a>, T>, Entry<Read<'a>, T>) {
    (input, input)
}

fn main() {
    let n = 7;
    assert_eq!(Table::<String>(&n, PhantomData).sum(), 14);
}
