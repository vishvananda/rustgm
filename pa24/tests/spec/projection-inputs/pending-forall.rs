struct Slot<T>(T);
trait Raw {
    type Elem;
}
trait Data: Raw {}
trait Owned: Data + Sized {
    type Pending: Raw<Elem = Slot<Self::Elem>> + Replace<Self::Elem, Output = Self>;
    fn prepare(self) -> Self::Pending;
}
trait Replace<A>: Raw {
    type Output: Raw<Elem = A>;
    fn commit(self) -> Self::Output;
}
struct Row<S: Raw<Elem = A>, D, A = <S as Raw>::Elem> {
    data: S,
    dim: D,
    first: A,
}

struct Borrow<T>(T);
impl<T> Raw for Borrow<&mut T> {
    type Elem = T;
}
type View<'a, T, D> = Row<Borrow<&'a mut T>, D>;
trait Dimension: Copy {}

impl<A, S, D> Row<S, D>
where
    S: Owned<Elem = A>,
    D: Dimension,
{
    fn blank<F: for<'x> FnOnce(View<'x, Slot<A>, D>)>(
        data: S,
        dim: D,
        first: A,
        f: F,
    ) -> Row<S::Pending, D>
    where
        A: Copy,
    {
        let mut temp = Slot(first);
        f(Row {
            data: Borrow(&mut temp),
            dim,
            first: Slot(first),
        });

        Row {
            data: data.prepare(),
            dim,
            first: temp,
        }
    }
}
impl<A, S, D> Row<S, D>
where
    S: Replace<A, Elem = Slot<A>>,
    D: Dimension,
{
    fn finish(self) -> Row<<S as Replace<A>>::Output, D> {
        Row {
            data: self.data.commit(),
            dim: self.dim,
            first: self.first.0,
        }
    }
}
fn build<S, R: Copy, D>(data: S, dim: D, first: R, next: R) -> Row<S, D>
where
    S: Owned<Elem = R>,
    D: Dimension,
{
    let pending = <Row<S, D>>::blank(data, dim, first, |view| {
        view.data.0.0 = next;
    });
    pending.finish()
}
impl Dimension for u8 {}
struct Owner<T>(T);
struct Pending<T>(Slot<T>);
impl<T> Raw for Owner<T> {
    type Elem = T;
}
impl<T> Raw for Pending<T> {
    type Elem = Slot<T>;
}
impl<T> Data for Owner<T> {}
impl<T> Owned for Owner<T> {
    type Pending = Pending<T>;
    fn prepare(self) -> Self::Pending {
        Pending(Slot(self.0))
    }
}
impl<T> Replace<T> for Pending<T> {
    type Output = Owner<T>;
    fn commit(self) -> Owner<T> {
        Owner(self.0.0)
    }
}
fn fail(n: u32) -> u32 {
    1 / n
}
fn main() {
    let a = 42u32;
    let b = 7u32;
    let c = 71u32;
    let r = build(Owner(&a), 1u8, &b, &c);
    if *r.data.0 != 42u32 || *r.first != 71 || r.dim != 1 {
        let _ = fail(0);
    }
}
