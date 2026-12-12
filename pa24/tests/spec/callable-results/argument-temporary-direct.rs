struct Wrap<'a, T>(&'a T);

fn read<T: Copy>(Wrap(value): Wrap<'_, &T>) -> T {
    **value
}

fn main() {
    let outer = 3u8;

    let first = read(Wrap(&&outer));
    let second = read(Wrap(&&outer));
    let _ = first + second;
}
