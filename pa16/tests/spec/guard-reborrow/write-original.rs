fn overwrite(pair: &mut (u32, u32), take: bool) -> u32 {
    let mut saved = &0;
    match *pair {
        (ref mut item, _)
            if {
                saved = &*item;
                take
            } =>
        {
            pair.0 = 3;
            *saved
        }
        _ => 0,
    }
}
fn main() {}
