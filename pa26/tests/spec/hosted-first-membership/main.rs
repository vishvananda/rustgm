fn walk<'a>(input: &'a u8, mut visit: impl FnMut(&'static str, Option<&'a u8>) -> bool) {
    visit("tag", Some(input));
    visit("tag", Some(input));
}

fn claims(input: &u8) -> usize {
    let mut found = Vec::new();
    walk(input, |kind, amount| {
        if !found.contains(&(kind, amount)) {
            #[cfg(not(wrong_item))]
            found.push((kind, amount));
            #[cfg(wrong_item)]
            found.push((kind, Some(2u16)));
        }
        false
    });
    if !found.contains(&("extra", None)) {
        found.push(("extra", None));
    }
    let count = found.len();
    #[cfg(escape)]
    let _: Vec<(&'static str, Option<&'static u8>)> = found;
    count
}

fn main() {
    let x = 4u8;
    assert_eq!(claims(&x), 2);
}
