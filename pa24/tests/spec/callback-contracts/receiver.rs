trait Lend {
    type Item<'a> where Self: 'a;
}

struct View<'s>(&'s u8);
impl<'s> Lend for View<'s> {
    type Item<'a> = &'a u8 where Self: 'a;
}

struct Visit<T, F>(T, F);
impl<T: Lend, F: for<'a> Fn(T::Item<'a>)> Visit<T, F> {
    fn run(self) {}
}

fn check(view: View) {
    Visit(view, |_: &u8| {}).run();
}

fn main() {}
