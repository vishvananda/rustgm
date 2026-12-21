use std::pin::Pin;

trait Width {}

struct Row(*mut u8);

impl Width for Row {}

fn pack(row: Row) -> Pin<Box<dyn Width + Send>> {
    Box::pin(row)
}

fn main() {
    let _ = pack(Row(std::ptr::null_mut()));
}
