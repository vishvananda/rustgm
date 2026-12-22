fn inc(x: u8) -> u8 {
    x + 1
}

fn main() {
    let pointer = |f| f as fn(u8) -> u8;
    let slice = |a| a as &[u8];
    let bytes = [3u8, 4];
    let _ = 1 / ((pointer(inc)(slice(&bytes)[1]) == 5) as u8);
}
