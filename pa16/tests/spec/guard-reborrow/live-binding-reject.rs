fn read(p: &mut (u32, u32)) -> u32 {
    match p {
        (0, _item)
            if {
                let _q = &mut p.1;
                true
            } =>
        {
            *_item
        }
        _ => 0,
    }
}
fn main() {}
