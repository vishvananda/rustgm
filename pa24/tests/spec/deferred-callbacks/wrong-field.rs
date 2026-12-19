trait Values {
    type Item;
    fn first(self) -> Self::Item;
}

struct One<T>(T);

impl<'a, T> Values for &'a One<T> {
    type Item = &'a T;

    fn first(self) -> Self::Item {
        &self.0
    }
}

struct Face {
    id: u32,
}

fn visit<'a, T: 'a, I: Values<Item = &'a T>>(values: I, mut action: impl FnMut(&T)) {
    action(values.first());
}

fn main() {
    let item = Face { id: 7 };
    let list = One(&item);
    let mut count = 0u8;
    visit(&list, |face| count = face.id);
    let _ = 1 / ((count == 7) as u32);
}
