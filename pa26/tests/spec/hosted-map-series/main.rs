fn increment(value: u32) -> u32 {
    value + 1
}

fn add(left: u32, right: u32) -> u32 {
    left + right
}

fn sum(values: impl Iterator<Item = u32>) -> u32 {
    values.fold(0, add)
}

fn total(start: u32, step: u32) -> u32 {
    let values = vec![start, start + 1]
        .into_iter()
        .map(|n| n + step)
        .map(|n| n + step)
        .map(increment)
        .map(increment)
        .map(increment)
        .map(increment)
        .map(|n| n + step)
        .map(|n| n + step)
        .map(|n| n + step)
        .map(increment)
        .map(|n| n + step)
        .map(|n| n + step);
    #[cfg(wrong_item)]
    let values = values.map(|n| n as u16);
    sum(values)
}

fn repeated(start: u32) -> u32 {
    vec![start, start + 1]
        .into_iter()
        .map(increment)
        .map(increment)
        .map(increment)
        .map(increment)
        .map(increment)
        .map(increment)
        .map(increment)
        .map(increment)
        .map(increment)
        .map(increment)
        .map(increment)
        .map(increment)
        .fold(0, add)
}

fn main() {
    assert_eq!(repeated(3), 31);
    assert_eq!(total(3, 2), 45);
    assert_eq!(total(0, 0), 11);
}
