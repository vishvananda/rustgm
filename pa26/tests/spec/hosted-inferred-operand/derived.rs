#[derive(PartialEq)]
enum Maybe<T> {
    Nothing,
    Just(T),
}

fn check<'a>(s: &'a str) -> bool {
    let mut slot = Maybe::Nothing;
    if slot == Maybe::Just("yes") {
        return false;
    }
    slot = Maybe::Just(s);
    match slot {
        Maybe::Just(text) => text == "yes",
        Maybe::Nothing => false,
    }
}
fn main() {
    let _ = 1 / ((check("yes") && !check("no")) as u8);
}
