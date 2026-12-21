fn read(mut pair: (Box<u8>, Box<u8>), new: Box<u8>) -> u8 {
    let item = &*pair.0;
    pair.0 = new;
    *item
}
fn main() {}
