pub fn selected(value: u8) -> bool {
    match value {
        ...4 => true,
        _ => false,
    }
}
