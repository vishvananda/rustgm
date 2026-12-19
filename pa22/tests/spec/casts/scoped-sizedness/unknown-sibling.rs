trait Convert<T: ?Sized> {
    fn known(&self) -> *const T
    where
        T: Sized,
    {
        self as *const Self as *const T
    }

    fn unknown(&self) -> *const T {
        self as *const Self as *const T
    }
}
fn main() {}
