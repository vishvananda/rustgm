struct Wrap<T>(T);

trait Get<T> {
    fn get(self) -> T;
}

impl<T> Get<T> for Wrap<T> {
    fn get(self) -> T {
        self.0
    }
}

pub fn call_twice() {
    #[cfg(not(non_copy))]
    let value = Wrap(1i64).get();
    #[cfg(non_copy)]
    let value = Wrap(Wrap(1i64)).get();
    let read = || value;
    read();
    read();
}
