use std::cell::Cell;

fn same(word: &str) -> bool {
    let fixed: Cell<&'static str> = Cell::new("twenty");
    let owned = word.to_ascii_lowercase();
    fixed == Cell::new(owned.as_str())
}

fn main() {
    println!("{}", same("TWENTY"));
}
