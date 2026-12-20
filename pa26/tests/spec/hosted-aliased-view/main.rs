trait Dim {}
impl Dim for usize {}
trait IntoDim {
    type Dim: Dim;
    fn convert(self) -> Self::Dim;
}
impl<D: Dim> IntoDim for D {
    type Dim = D;
    fn convert(self) -> D {
        self
    }
}
trait Producer {
    type Item;
    type Dim: Dim;
}
trait Feed {
    type Item;
    type Dim: Dim;
    type Output: Producer<Dim = Self::Dim, Item = Self::Item>;
    fn open(self) -> Self::Output;
}
impl<P: Producer> Feed for P {
    type Item = P::Item;
    type Dim = P::Dim;
    type Output = Self;
    fn open(self) -> Self {
        self
    }
}

trait Raw {
    type Elem;
}
struct Ref<T>(T);
struct Cell<T>(T);
impl<T> Raw for Ref<&Cell<T>> {
    type Elem = T;
}
struct Slice<S: Raw<Elem = T>, D, T = <S as Raw>::Elem>(S, D);
type View<'a, T, D> = Slice<Ref<&'a Cell<T>>, D>;
impl<'a, T, D: Dim> Producer for View<'a, T, D> {
    type Item = &'a T;
    type Dim = D;
}
impl<'a, T, D> std::ops::Deref for View<'a, T, D> {
    type Target = Cell<T>;
    fn deref(&self) -> &Cell<T> {
        self.0.0
    }
}
impl<T> Cell<T> {
    fn scale<D>(&self, size: D) -> View<'_, T, D> {
        Slice(Ref(self), size)
    }
}
trait Scale<E> {
    type Output;
    fn scale(self, size: E) -> Self::Output;
}
#[cfg(not(missing))]
impl<'a, T, D: Dim, E: IntoDim> Scale<E> for View<'a, T, D> {
    type Output = View<'a, T, E::Dim>;
    fn scale(self, size: E) -> Self::Output {
        Slice(self.0, size.convert())
    }
}
struct Pair<P, D>(P, D);
impl<X, D: Dim + Copy> Pair<(X,), D> {
    fn add<'a, P, Q, T>(self, p: P) -> Pair<(X, View<'a, T, D>), D>
    where
        P: Feed<Dim = Q, Output = View<'a, T, Q>, Item = &'a T>,
        Q: Dim + 'a,
    {
        let part = p.open().scale(self.1);
        self.join(part)
    }
    fn join<V: Producer<Dim = D>>(self, v: V) -> Pair<(X, V), D> {
        Pair((self.0.0, v), self.1)
    }
}

fn main() {
    let a = Cell(42u32);
    let x = Slice(Ref(&a), 5usize);
    let pair = Pair((3u8,), 2usize).add(x);
    println!("{} {} {}", pair.0.1.0.0.0, pair.0.1.1, pair.0.0);
}
