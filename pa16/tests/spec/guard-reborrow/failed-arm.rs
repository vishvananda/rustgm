fn fallback(mut pair: (u32, u32), take: bool) -> u32 {
    let mut saved = &0;
    match pair {
        (ref mut item, _)
            if {
                saved = item;
                take
            } =>
        {
            0
        }
        _ => *saved,
    }
}
fn main() {}
