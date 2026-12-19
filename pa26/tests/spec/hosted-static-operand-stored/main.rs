fn tens_word(tens: u32) -> Option<&'static str> {
    if tens == 2 { Some("twenty") } else { None }
}

fn remember(slot: &mut Option<&'static str>, word: &str) -> bool {
    let owned = word.to_ascii_lowercase();
    *slot = Some(owned.as_str());
    tens_word(2) == Some(owned.as_str())
}

fn main() {
    let mut slot = None;
    println!("{} {:?}", remember(&mut slot, "twenty"), slot);
}
