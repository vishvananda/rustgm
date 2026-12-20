#![allow(dead_code)]
trait Walk {
    fn walk(&self) -> u32;
}
struct W<T>(T);
struct P0;
impl Walk for W<P0> {
    fn walk(&self) -> u32 {
        0
    }
}
struct P1;
impl Walk for W<P1> {
    fn walk(&self) -> u32 {
        1
    }
}
struct P2;
impl Walk for W<P2> {
    fn walk(&self) -> u32 {
        2
    }
}
struct P3;
impl Walk for W<P3> {
    fn walk(&self) -> u32 {
        3
    }
}
impl<T> Walk for W<W<T>>
where
    W<T>: Walk,
{
    fn walk(&self) -> u32 {
        self.0.walk() + 1
    }
}
type Pair<T> = W<W<T>>;
type Four<T> = Pair<Pair<T>>;
type Eight<T> = Four<Four<T>>;
type Sixteen<T> = Eight<Eight<T>>;
type Chain<T> = Sixteen<Sixteen<T>>;

fn through_chain<T>(x: &Chain<T>) -> u32
where
    W<T>: Walk,
{
    x.walk()
}

fn main() {
    let value = W(W(W(W(P3))));
    let value = W(W(W(W(value))));
    let value = W(W(W(W(value))));
    let value = W(W(W(W(value))));
    let value = W(W(W(W(value))));
    let value = W(W(W(W(value))));
    let value = W(W(W(W(value))));
    let value = W(W(W(W(value))));
    let _ = 1 / ((through_chain::<P3>(&value) == 34) as u32);
}
