enum Number {
    Variable(u8),
    Value,
}

fn scalar(val: &Number, count: &mut u8) -> u8 {
    *count += 1;
    match val {
        Number::Variable(n) => *n,
        Number::Value => 0,
    }
}

fn score(first: &Number, second: Option<&Number>) -> u8 {
    let found = [Some(Some(first)), Some(second)]
        .into_iter()
        .flatten()
        .flatten()
        .any(|x| matches!(x, Number::Variable(3)));
    let mut counter = 4u8;
    let power = scalar(first, &mut counter);
    let extra = second.map(|value| scalar(value, &mut counter));
    power + extra.unwrap_or(1) + if found { counter } else { 0 }
}

fn main() {
    let first = Number::Value;
    let other = Number::Variable(3);
    assert_eq!(score(&first, Some(&other)), 9);
    assert_eq!(score(&first, None), 1);
}
