trait Table { type Item: Copy; }
struct Item;
fn mention(_: &dyn Table<Item = Item>) {}
fn main() {}
