extern crate levels;

fn main() {
    let sheet = levels::BOOKS[0].sheet;
    let (item, count) = sheet.pairs[1];
    let passed = *sheet.columns[0] == 5 && *sheet.columns[1] == 6 && *item == 3 && count == 4;
    let _ = 1 / (passed as u32);
}
