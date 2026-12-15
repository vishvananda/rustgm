fn fail(value: u8) -> u8 {
    1 / value
}

fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}

fn select(data: &[u8], start: usize, end: usize) -> &[u8] {
    &data[start..end]
}

fn endpoint(calls: &mut u8, digit: u8) -> usize {
    *calls = *calls * 10 + digit;
    digit as usize
}

fn main() {
    let mut data = [9u8, 1, 2, 8];
    check(select(&data, 1, 3) == &[1, 2]);

    let mut calls = 0;
    let view = &mut data[core::ops::Range {
        end: endpoint(&mut calls, 3),
        start: endpoint(&mut calls, 1),
    }];
    view[0] = 7;
    check(calls == 31 && data[1] == 7 && data[3] == 8);

    let zst = [(); 6];
    let start = 2;
    let end = 5;
    check(zst[start..end].len() == 3);
    check(zst[end..end].len() == 0);

    let other = [4u8, 5, 6];
    let mut receiver: &[u8] = &data;
    let view = &receiver[{
        receiver = &other;
        1
    }..3];
    check(view == &[7, 2] && receiver[1] == 5);

    let mut update = || {
        for item in &mut data[start..end - 2] {
            *item = 3;
        }
    };
    update();
    check(data[2] == 3 && data[3] == 8);
}
