fn keep<T>(value: T) -> T {
    value
}

fn swap_with<T>(pair: (T, T), map: fn(T) -> T) -> (T, T) {
    (map(pair.1), map(pair.0))
}

fn update<'a>(a: &'a mut u8, b: &'a mut u8) -> &'a mut u8 {
    let (right, left) = swap_with((a, b), keep::<&'a mut u8>);
    *left += 3;
    right
}

fn next(x: u16) -> u16 {
    x + 1
}

fn main() {
    let (x, y) = swap_with((3u16, 400u16), next);
    let mut a = 2u8;
    let mut b = 9u8;
    *update(&mut a, &mut b) += 5;
    let (p, q) = swap_with((x, y), keep::<u16>);
    let _ = 1 / ((x == 401 && y == 4 && a == 5 && b == 14 && p == 4 && q == 401) as u8);
}
