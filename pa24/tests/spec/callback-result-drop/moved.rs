enum Maybe<T> {
    Nothing,
    Just(T),
}
struct Boxed<T>(T);
struct Item(u8);
impl Drop for Item {
    fn drop(&mut self) {
        let _ = 1 / ((self.0 > 0) as u8);
    }
}
type Edit<'a, T> = &'a dyn Fn(&mut Boxed<T>) -> Maybe<Boxed<T>>;
struct Filter<'a, T> {
    replace: Maybe<Edit<'a, T>>,
}
struct Config<'a> {
    filter: Filter<'a, Item>,
}
fn apply<T>(mut value: Boxed<T>, filter: &Filter<T>) -> Boxed<T> {
    if let Maybe::Just(edit) = &filter.replace {
        if let Maybe::Just(new) = edit(&mut value) {
            value = new;
            return new;
        }
    }
    value
}
fn main() {
    let replace = |old: &mut Boxed<Item>| Maybe::Just(Boxed(Item(old.0.0 + 2)));
    let callback: Edit<'_, Item> = &replace;
    let config = Config {
        filter: Filter {
            replace: Maybe::Just(callback),
        },
    };
    let item = apply(Boxed(Item(40)), &config.filter);
    let _ = 1 / ((item.0.0 == 42) as u8);
}
