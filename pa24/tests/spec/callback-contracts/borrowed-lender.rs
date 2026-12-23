trait Lend {
    type Item<'a> where Self: 'a;
}

struct View<'s>(&'s u8);
impl<'s> Lend for View<'s> {
    type Item<'a> = &'a u8 where Self: 'a;
}

fn register<T: Lend, F: for<'a> Fn(&'a T, T::Item<'a>)>(lender: T, f: F) {}

fn check(view: View) {
    register(view, |_, _| {});
}

fn main() {}
