fn total(input: &String, one: bool) -> usize {
    let local = String::from("yz");
    let words = if one {
        vec![input]
    } else {
        vec![input, &local]
    };
    #[cfg(escape)]
    let _: Vec<&'static String> = words.clone();
    let mut len = 0;
    for word in words {
        len += word.len();
    }
    let reverse = if one {
        vec![&local]
    } else {
        vec![input]
    };
    len + reverse[0].len()
}

fn main() {
    let s = String::from("x");
    assert_eq!(total(&s, true), 3);
    assert_eq!(total(&s, false), 4);
}
