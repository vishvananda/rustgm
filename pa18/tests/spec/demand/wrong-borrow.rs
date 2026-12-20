fn keep<T>(value: T) -> T {
    value
}

fn update<'a, 'b>(first: &'a mut u8, second: &'b mut u8) -> &'a mut u8 {
    let left = keep(first);
    let right = keep(second);
    *left += keep(keep(2u8));
    *right += keep(keep(3u8));
    right
}

fn main() {
    let mut a = 4u8;
    let mut b = 6u8;
    *update(&mut a, &mut b) += 1;
    let _ = 1 / ((a == 7 && b == 9) as u8);
}
