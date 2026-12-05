pub struct Item(u8);

pub fn run() -> u8 {
    let values = [Item(5), Item(7)];
    let mut count = 0;
    for item in values.into_iter() {
        let item: Item = item;
        count += item.0;
    }
    count
}

#[macro_export]
macro_rules! select_modern_expression {
    ($value:expr) => { 24u8 };
    (const $value:expr) => { 21u8 };
}

include!("observers.rs");
