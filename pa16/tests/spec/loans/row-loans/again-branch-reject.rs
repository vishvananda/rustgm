enum Item<'a> {
    More(&'a mut [u8; 0]),
    End,
}
fn next<'a>(n: u8) -> Item<'a> {
    if n == 0 {
        Item::End
    } else {
        Item::More(&mut [])
    }
}
fn view(a: &mut [u8; 0]) -> &mut [u8; 0] {
    a
}
fn save<'a>(x: &'a mut [u8; 0], last: &mut Item<'a>) {
    *last = Item::More(x);
}
fn count(mut n: u8) -> u8 {
    let mut total = 0;
    let mut last = Item::End;
    while let Item::More(value) = next(n) {
        save(view(value), &mut last);
        if n > 1 {
            save(view(value), &mut last);
        }
        n -= 1;
        total += 1;
    }
    match last {
        Item::More(_) => total,
        Item::End => 0,
    }
}
fn main() {
    let _ = 1 / ((count(3) == 3 && count(0) == 0) as u8);
}
