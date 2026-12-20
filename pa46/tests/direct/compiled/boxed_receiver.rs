pub struct Slot<T> {
    pub address: *const Box<T>,
}

pub struct Buffer<T>(*const T);

impl<T> Copy for Buffer<T> {}

impl<T> Clone for Buffer<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> Buffer<T> {
    fn into_ptr(self) -> *const T {
        self.0
    }
}

struct Holder<T>(T);

impl<T> Holder<T> {
    fn into_box(self) -> Box<T> {
        Box::new(self.0)
    }
}

struct Guard;

impl Drop for Guard {
    fn drop(&mut self) {
        println!("leaving callback");
    }
}

pub fn extract<T>(_: Option<Slot<Buffer<T>>>, value: *const T) -> *const T {
    let holder = Holder(Buffer(value));
    (move || {
        let _guard = Guard;
        holder.into_box().into_ptr()
    })()
}
