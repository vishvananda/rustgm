trait Storage<'a> {
    type Value: 'a;
}
struct Slot<'a, T>(&'a mut T);

impl<'a, T> Slot<'a, T> {
    fn read(self) -> &'a T {
        self.0
    }
}

fn get<'a, S: Storage<'a>>(slot: Slot<'a, S::Value>) -> &'a S::Value {
    slot.read()
}

#[cfg(escape)]
fn escape<'a, S: Storage<'a>>(slot: Slot<'a, S::Value>) -> &'static S::Value {
    slot.read()
}
