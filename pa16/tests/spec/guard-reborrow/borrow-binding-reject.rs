fn read(mut pair: (u32, u32)) -> u32 {
    match pair {
        (ref mut item, _)
            if {
                let _other = &mut **&mut item;
                true
            } =>
        {
            *item
        }
        _ => 0,
    }
}
fn main() {}
