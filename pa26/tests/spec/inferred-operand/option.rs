fn check<'a>(s: &'a str) -> bool {
    let mut slot = None;
    if slot == Some("yes") {
        return false;
    }
    slot = Some(s);
    match slot {
        Some(text) => text == "yes",
        None => false,
    }
}
fn main() {
    let _ = 1 / ((check("yes") && !check("no")) as u8);
}
