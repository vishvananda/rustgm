struct Buffer<T: ?Sized> {
    prefix: u8,
    data: T,
}
trait Convert<T: ?Sized> {
    fn address(&self) -> *const Buffer<T>
    where
        T: Sized,
    {
        self as *const Self as *const Buffer<T>
    }
}
impl Convert<u8> for [u8] {}

fn main() {
    let bytes = [1u8, 2u8];
    let data: &[u8] = &bytes;
    let addr = data.address();
    let _ = 1 / ((addr as *const u8 == (&bytes[0] as *const u8)) as u32);
}
