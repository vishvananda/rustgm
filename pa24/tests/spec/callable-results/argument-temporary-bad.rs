struct Wrap<'a, T>(&'a T);

fn read<T: Copy>(Wrap(value): Wrap<'_, &T>) -> T {
    **value
}

fn main() {
    let outer = 3u8;
    let read_wrapped = |input| read(input);
    let first = read_wrapped(Wrap(&&outer));
    let second = read_wrapped(Wrap(&&outer));
    let _ = first + second;
}
