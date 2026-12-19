pub type Page = [u8; 850_000];

const fn page(first: u8) -> Page {
    let mut data = [0; 850_000];
    data[0] = first;
    data
}

pub const LEFT: Page = page(20);
pub const RIGHT: Page = page(21);
