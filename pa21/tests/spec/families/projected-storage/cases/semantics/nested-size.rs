// A reference to a nominal whose field stores a generic associated type
// application. The projected size argument outlives 'a through the 'static
// supertrait of its `Size` bound, and the element type through the impl's
// reference, so the field's application outlives 'a from its inputs.
fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}
fn fail(x: u8) -> u8 {
    1 / x
}

trait Unsigned: 'static {
    const VALUE: usize;
}
trait Size: Unsigned {
    type Storage<T>;
}
trait Divide<M> {
    type Output;
}
type Quot<A, B> = <A as Divide<B>>::Output;

struct Array<T, U: Size>(U::Storage<T>);

struct Two;
struct Four;
impl Unsigned for Two {
    const VALUE: usize = 2;
}
impl Unsigned for Four {
    const VALUE: usize = 4;
}
impl Size for Two {
    type Storage<T> = [T; 2];
}
impl Size for Four {
    type Storage<T> = [T; 4];
}
impl Divide<Two> for Four {
    type Output = Two;
}

trait Split<M> {
    type Part;
    fn parts(self) -> usize;
}

impl<'a, T, N, M> Split<M> for &'a Array<T, N>
where
    N: Size + Divide<M>,
    M: Size,
    Quot<N, M>: Size,
{
    type Part = &'a Array<T, Quot<N, M>>;
    fn parts(self) -> usize {
        N::VALUE / <Quot<N, M> as Unsigned>::VALUE
    }
}

// The same projected argument in a generic associated type definition.
trait Window<M> {
    type Part<'b>
    where
        Self: 'b;
    fn width(&self) -> usize;
}

impl<T, N, M> Window<M> for Array<T, N>
where
    N: Size + Divide<M>,
    M: Size,
    Quot<N, M>: Size,
{
    type Part<'b>
        = &'b Array<T, Quot<N, M>>
    where
        Self: 'b;
    fn width(&self) -> usize {
        <Quot<N, M> as Unsigned>::VALUE
    }
}

fn main() {
    let whole: Array<u8, Four> = Array([1, 2, 3, 4]);
    let half: <&Array<u8, Four> as Split<Two>>::Part = &Array([3, 4]);
    let window: <Array<u8, Four> as Window<Two>>::Part<'_> = &Array([5, 6]);
    check(Split::<Two>::parts(&whole) == 2);
    check(Window::<Two>::width(&whole) == 2);
    check(half.0[1] == 4 && window.0[0] == 5 && whole.0[3] == 4);
}
