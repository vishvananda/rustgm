struct Handler<T, D, F>
where
    F: FnMut(&D, &mut T),
{
    target: T,
    data: D,
    on_drop: F,
}

impl<T, D, F> Drop for Handler<T, D, F>
where
    F: FnMut(&D, &mut T),
{
    fn drop(&mut self) {
        (self.on_drop)(&self.data, &mut self.target);
    }
}

fn update(slot: &mut u16) {
    let mut handler = Handler {
        target: slot,
        data: 5u8,
        on_drop: move |&n, target| {
            **target = n as u16;
        },
    };
    handler.data += 1;
}

fn main() {
    let mut value = 2u16;
    update(&mut value);
    let _ = 1 / ((value == 6) as u32);
}
