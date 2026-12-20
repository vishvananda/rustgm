fn entries<'a>(number: &'a u8, keep: bool) -> Option<impl Iterator<Item = (&'a str, &'a u8)> + 'a> {
    if keep {
        Some(std::iter::once(("hit", number)))
    } else {
        None
    }
}

fn main() {
    let number = 41;
    let mut total = 0;
    if let Some(fields) = entries(&number, true) {
        for (key, child) in fields {
            assert_eq!(key, "hit");
            total += *child;
        }
    }
    assert_eq!(total, 41);
    assert!(entries(&number, false).is_none());
}
