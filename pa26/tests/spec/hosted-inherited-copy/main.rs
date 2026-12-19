use std::ptr::NonNull;

trait Source {
    type Output;
}
struct Byte;
impl Source for Byte {
    type Output = u8;
}
struct Owner<T: Source> {
    #[cfg(not(owned))]
    ptr: NonNull<T::Output>,
    #[cfg(owned)]
    ptr: Box<T::Output>,
    tag: u8,
}
impl<T: Source> Drop for Owner<T> {
    fn drop(&mut self) {}
}
impl<T: Source> Owner<T> {
    fn next(&self) -> Self {
        Self {
            tag: self.tag + 1,
            ..*self
        }
    }
}
fn main() {
    let value = 29u8;
    #[cfg(not(owned))]
    let ptr = NonNull::from(&value);
    #[cfg(owned)]
    let ptr = Box::new(value);
    let first = Owner::<Byte> { ptr, tag: 41 };
    let next = first.next();
    assert_eq!(first.ptr, next.ptr);
    assert_eq!((first.tag, next.tag), (41, 42));
}
