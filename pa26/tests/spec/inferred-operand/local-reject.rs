enum Maybe<T> {
    Nothing,
    Just(T),
}
impl<T: PartialEq> PartialEq for Maybe<T> {
    fn eq(&self, o: &Maybe<T>) -> bool {
        match (self, o) {
            (Maybe::Just(a), Maybe::Just(b)) => a == b,
            (Maybe::Nothing, Maybe::Nothing) => true,
            _ => false,
        }
    }
}
fn check<'a>(s: &'a str) -> bool {
    let mut slot = Maybe::Nothing;
    if slot == Maybe::Just(&7u8) {
        return false;
    }
    {
        let b = 7u8;
        slot = Maybe::Just(&b);
    }
    match slot {
        Maybe::Just(text) => *text == 7,
        Maybe::Nothing => false,
    }
}
fn main() {
    let _ = 1 / ((check("yes") && !check("no")) as u8);
}
