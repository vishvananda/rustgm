struct Field<T, F>(T, F);

fn pair<T, U, F: Fn(T) -> U>(value: T, project: F) -> Field<T, F> {
    Field(value, project)
}

type View<'a, K, V> = Field<&'a (K, V), fn(&(K, V)) -> (&K, &V)>;

fn project<K, V>(entry: &(K, V)) -> View<'_, K, V> {
    pair(entry, |(key, value)| (key, value))
}

fn main() {
    let a = (3u8, 4u32);
    let b = (5u8, 7u32);
    let view = project(&a);
    let first = (view.1)(view.0);
    let second = (view.1)(&b);
    let _ = 1 / ((*first.0 == 3 && *second.1 == 7) as u32);
}
