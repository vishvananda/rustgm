trait Lend {
    type Item<'a> where Self: 'a;
}

struct View<'s>(&'s u8);
impl<'s> Lend for View<'s> {
    type Item<'a> = &'a u8 where Self: 'a;
}

fn register<T: Lend, F: Fn(&u8, T::Item<'static>)>(f: F) {}

fn main() {
    register::<View<'static>, _>(|_, _| {});
}
