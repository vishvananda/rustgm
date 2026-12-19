extern crate pages;

const fn changed(mut page: pages::Page) -> u8 {
    page[1] = 1;
    page[0] + page[1]
}

const FIRST: u8 = changed(pages::LEFT);
const SECOND: u8 = changed(pages::RIGHT);
const ORIGINAL: u8 = pages::RIGHT[1];

fn main() {
    if FIRST + SECOND != 43 || ORIGINAL != 0 {
        let _ = fail(0);
    }
}

fn fail(x: u8) -> u8 {
    1 / x
}
