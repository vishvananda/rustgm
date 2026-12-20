enum Slot<T> {
    Empty,
    Filled(T),
}
struct Pair<A, B>(A, B);
impl<A, B> Pair<A, B> {
    fn first<C, F: FnOnce(A) -> C>(self, f: F) -> Pair<C, B> {
        Pair(f(self.0), self.1)
    }
    fn second<C, F: FnOnce(B) -> C>(self, f: F) -> Pair<A, C> {
        Pair(self.0, f(self.1))
    }
}
trait Build<T: ?Sized> {
    fn build(n: u32) -> Self;
    fn id(self) -> u32;
}
struct View<'a, T: 'a + ?Sized> {
    id: u32,
    marker: Slot<&'a T>,
}
impl<T: ?Sized> Build<T> for View<'_, T> {
    fn build(id: u32) -> Self {
        Self {
            id,
            marker: Slot::Empty,
        }
    }
    fn id(self) -> u32 {
        self.id
    }
}
struct Update<'a, T: ?Sized, P: Build<T>> {
    current: View<'a, T>,
    next: P,
}
struct Set<T: ?Sized> {
    input: T,
}
impl<T: ?Sized> Set<T> {
    fn plan<'a, P: Build<T>>(
        &self,
        ids: Pair<u32, u32>,
        next: P,
        _: &'a u32,
    ) -> Pair<View<'a, T>, Update<'a, T, P>> {
        let new = next.id();
        ids.first(|_| View::<T>::build(new)).second(|id| Update {
            current: View::<T>::build(id),
            next: P::build(new),
        })
    }
}
fn main() {
    let set = Set { input: 1u8 };
    let next = View::<u8>::build(17);
    let pair = set.plan(Pair(2, 8), next, &0);
    let _ = 1 / ((pair.0.id + pair.1.current.id + pair.1.next.id == 42) as u8);
}
