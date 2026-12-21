use std::pin::Pin;

trait Width {
    fn width(&self) -> u8;
}

struct Row(u8);

impl Width for Row {
    fn width(&self) -> u8 {
        self.0
    }
}

fn pack<T: Width + Send + Sync + 'static>(row: T) -> Pin<Box<dyn Width + Send + Sync>> {
    Box::pin(row)
}

fn main() {
    let row = pack(Row(6));
    assert_eq!(row.width(), 6);
    let bytes: Pin<Box<[u8]>> = Box::pin([4u8, 9]);
    assert_eq!(bytes.len(), 2);
    assert_eq!(bytes[1], 9);
}
