fn add(offset: u32) -> impl Fn(u32) -> u32 {
    move |value| offset + value
}

fn pair(offset: u32) -> impl Fn(u32, u32) -> u32 {
    move |left, right| offset + 10 * left + right
}

fn read(value: u32) -> impl Fn() -> u32 {
    move || value
}

pub fn combine<T>(_: T, offset: u32, left: u32, right: u32) -> (u32, u32, u32) {
    let one = add(offset);
    let two = pair(offset);
    let zero = read(offset);
    (one(left) + one(right), two(left, right), zero())
}
