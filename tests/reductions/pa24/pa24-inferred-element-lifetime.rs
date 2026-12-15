#[derive(Clone, Copy)]
pub struct Key<'a>(fn(&'a ()) -> &'a ());

impl<'a> Key<'a> {
    fn get(self) -> Self {
        self
    }
}

pub fn check<'a, 'b>(key: Key<'a>, other: Key<'b>) {
    let mut values = [key];
    #[cfg(unrelated)]
    let mut values = [other];

    let put = |items: &mut [_; 1]| -> () { items[0] = key.get() };
    put(&mut values);
    let put = |items: &mut [_; 1]| items[0] = key.get();
    put(&mut values);
}
