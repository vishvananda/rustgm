fn select(pair: &mut (u32, u32), take: bool) -> u32 {
    let mut saved = &0;
    match pair {
        (item, _)
            if {
                saved = item;
                take
            } =>
        {
            pair.1 = 8;
            let sum = *saved + *item;
            *item = 7;
            sum
        }
        _ => {
            pair.0 = 5;
            0
        }
    }
}

fn retry(mut pair: (u32, u32)) -> u32 {
    let mut saved = &0;
    match pair {
        (ref mut item, _) | (_, ref mut item)
            if {
                saved = item;
                *item == 3
            } =>
        {
            *saved
        }
        _ => 0,
    }
}

fn shared(pair: (u32, u32), take: bool) -> u32 {
    let mut saved = &0;
    match pair {
        (ref item, _)
            if {
                saved = item;
                take
            } =>
        {
            0
        }
        _ => *saved,
    }
}

fn check(ok: bool) {
    let _ = 1 / (ok as u32);
}

fn main() {
    let mut pair = (4, 2);
    check(select(&mut pair, true) == 8);
    check(pair.0 == 7 && pair.1 == 8);
    check(select(&mut pair, false) == 0 && pair.0 == 5);
    check(retry((2, 3)) == 3);
    check(shared(pair, false) == 5);
}
