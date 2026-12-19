trait Marker {}
impl Marker for u8 {}
trait Accept<T> {}
trait View<T> {
    fn get(&self) -> &T;
}
trait Access<T> {
    fn get(&mut self) -> &mut T;
}

struct Slot<T>(T);
impl<F, A: Marker> View<Slot<A>> for F
where
    F: for<'a> Accept<&'a A>,
{
    fn get(&self) -> &Slot<A> {
        loop {}
    }
}

impl<T> Access<T> for Slot<T> {
    fn get(&mut self) -> &mut T {
        &mut self.0
    }
}
impl<'a> Accept<&'a u8> for Slot<u8> {}
struct Wrapper<F>(F);
impl<T, F: Access<T> + for<'a> Accept<&'a u8>> Access<T> for Wrapper<F> {
    fn get(&mut self) -> &mut T {
        self.0.get()
    }
}

fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}
fn fail(x: u8) -> u8 {
    1 / x
}

fn main() {
    let mut wrapper = Wrapper(Slot(1u8));
    *wrapper.get() = 2;
    check(wrapper.0.0 == 2);
}
