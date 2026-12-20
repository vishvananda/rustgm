#[derive(Clone, Copy)]
enum Event<'a> {
    Read(&'a u8),
}

fn step(x: &u8) -> Option<(Event<'_>, u8)> {
    if *x == 0 {
        None
    } else {
        Some((Event::Read(x), *x))
    }
}

fn amount(e: Event<'_>) -> u8 {
    match e {
        Event::Read(x) => *x,
    }
}

fn score(input: &[u8]) -> Option<u8> {
    let entries = input.iter().map(step);
    let mut count = 0u8;
    for entry in entries.clone() {
        let (_, n) = entry?;
        count += n;
    }
    for (event, _) in entries.flatten() {
        count += amount(event);
    }
    Some(count)
}

fn main() {
    assert_eq!(score(&[2, 3, 4]), Some(18));
    assert_eq!(score(&[1, 0]), None);
}
