pub fn selected(value: u8) -> bool {
    match value {
        1...3 => true,
        _ => false,
    }
}
