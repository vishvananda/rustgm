fn overwrite(pair: &mut (u32, u32), take: bool) -> u32 {
    let mut saved = &0;
    match pair {
        (item, _)
            if {
                saved = item;
                take
            } =>
        {
            *item = 3;
            *saved
        }
        _ => 0,
    }
}
fn main() {}
