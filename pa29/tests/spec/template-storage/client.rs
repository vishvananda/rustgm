const FIRST: u32 = base::value::<u8>(0);
const SECOND: u32 = base::value::<u16>(0);

fn main() {
    let _ = 1 / ((FIRST == 2187 && SECOND == FIRST) as u32);
}
