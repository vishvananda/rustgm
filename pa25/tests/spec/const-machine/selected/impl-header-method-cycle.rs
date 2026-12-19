struct Format<const CODE: u8>;

// Selecting `code` needs this impl's own target.
impl Format<{ Format::<1>.code() }> {
    const fn code(&self) -> u8 {
        1
    }
}

fn main() {
    let _ = Format::<1>.code();
}
