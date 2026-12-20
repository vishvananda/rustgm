trait Fold<T>: Sized {
    fn consume<I: IntoIterator<Item = T>>(self, iter: I) -> Self;
}
struct Stateful<'f, C, U, F> {
    base: C,
    item: U,
    op: &'f F,
}
impl<'f, T, U, R, C: Fold<R>, F: Fn(&mut U, T) -> R> Fold<T> for Stateful<'f, C, U, F> {
    fn consume<I: IntoIterator<Item = T>>(mut self, iter: I) -> Self {
        fn with<'f, T, U, R>(
            item: &'f mut U,
            op: impl Fn(&mut U, T) -> R + 'f,
        ) -> impl FnMut(T) -> R + 'f {
            move |x| op(item, x)
        }
        let mut f = with(&mut self.item, self.op);
        let mut mapped = Vec::new();
        for x in iter {
            mapped.push(f(x));
        }
        #[cfg(not(keep))]
        drop(f);
        self.base = self.base.consume(mapped);
        self
    }
}
struct Total(u16);
impl Fold<u16> for Total {
    fn consume<I: IntoIterator<Item = u16>>(mut self, iter: I) -> Self {
        for v in iter {
            self.0 += v;
        }
        self
    }
}
fn main() {
    let op = |x: &mut u16, y: u8| {
        *x += y as u16;
        *x
    };
    let state = Stateful {
        base: Total(0),
        item: 3u16,
        op: &op,
    };
    assert_eq!(state.consume([1u8, 2]).base.0, 10);
}
