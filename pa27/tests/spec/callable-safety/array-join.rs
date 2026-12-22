type Read = fn(&[u8]) -> u8;
type Unchecked = unsafe fn(&[u8]) -> u8;

fn first(bytes: &[u8]) -> u8 {
    bytes[0]
}

fn apply(read: Read, unchecked: Unchecked) -> u8 {
    let readers = [read, read, unchecked, first];
    let table: [Unchecked; 4] = readers;
    unsafe { table[0](&[7]) }
}

fn main() {
    let _ = 1 / ((apply(first, first) == 7) as u8);
}
