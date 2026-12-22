fn read(pair: &mut (u32, u32)) -> u32 {
    match pair {
        (item, _) if pair.0 > 0 => *item,
        _ => 0,
    }
}
fn main() {}
