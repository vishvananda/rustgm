fn read(mut p: (u32, u32), take: bool) -> u32 {
    let mut saved = &0;
    match p {
        (ref item, _)
            if {
                saved = item;
                take
            } =>
        {
            0
        }
        _ => {
            p.0 = 3;
            *saved
        }
    }
}
fn main() {}
