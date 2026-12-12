trait C {
    fn get(x: Self) -> u16;
}
impl C for u8 {
    fn get(x: u8) -> u16 {
        x as u16
    }
}
fn main() {
    let _: u16 = <_ as C>::get(73u32);
}
