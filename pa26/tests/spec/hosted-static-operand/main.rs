fn tens_word(tens: u32) -> Option<&'static str> {
    match tens {
        2 => Some("twenty"),
        3 => Some("thirty"),
        _ => None,
    }
}

fn parse(words: &[&str]) -> Option<u32> {
    let first = words.first().copied()?;
    let first = first.to_ascii_lowercase();
    for tens in 2..=3 {
        if tens_word(tens) == Some(first.as_str()) {
            return Some(tens * 10);
        }
    }
    None
}

fn differs(word: &str) -> bool {
    let owned = word.to_ascii_lowercase();
    tens_word(2) != Some(owned.as_str())
}

fn before(word: &str) -> bool {
    let owned = word.to_ascii_lowercase();
    tens_word(3) < Some(owned.as_str())
}

fn guarded(word: &str) -> u32 {
    let owned = word.to_ascii_lowercase();
    match 3 {
        n if tens_word(n) == Some(owned.as_str()) => n,
        _ => 0,
    }
}

fn main() {
    println!(
        "{:?} {:?} {} {} {} {}",
        parse(&["Thirty"]),
        parse(&["forty"]),
        differs("TWENTY"),
        differs("forty"),
        before("zero"),
        guarded("THIRTY")
    );
}
