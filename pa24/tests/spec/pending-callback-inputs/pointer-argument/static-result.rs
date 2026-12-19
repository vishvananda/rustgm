struct Field<T, F>(T, F);

fn pair<T, U, F: Fn(T) -> U>(value: T, project: F) -> Field<T, F> {
    Field(value, project)
}

type View<'a, K, V> = Field<&'a (K, V), fn(&(K, V)) -> (&'static K, &'static V)>;

fn project(entry: &(u8, u32)) -> View<'_, u8, u32> {
    pair(entry, |(key, value)| (key, value))
}

fn main() {
    let _ = project(&(3u8, 4u32));
}
