use std::marker::PhantomData;
trait Lock {
    fn release(&self);
}
impl Lock for std::cell::Cell<u32> {
    fn release(&self) {
        self.set(self.get() + 1)
    }
}
struct Guard<'a, R: Lock, T: ?Sized> {
    owner: &'a R,
    data: *mut T,
    marker: PhantomData<&'a mut T>,
}
impl<'a, R: Lock + 'a, T: ?Sized + 'a> Drop for Guard<'a, R, T> {
    fn drop(&mut self) {
        self.owner.release();
    }
}
fn main() {
    let lock = std::cell::Cell::new(41u32);
    let mut n = 0u32;
    {
        let _guard = Guard::<std::cell::Cell<u32>, u32> {
            owner: &lock,
            data: &raw mut n,
            marker: PhantomData,
        };
    }
    println!("{}", lock.get());
}
