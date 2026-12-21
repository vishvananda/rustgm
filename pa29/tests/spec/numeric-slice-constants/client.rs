extern crate views;

const COUNT: usize = views::FIVE.len();
const COPY: &[u32] = views::EMPTY;

fn main() {
    let passed = COPY.len() == 0
        && COPY as *const [u32] as *const u32 as usize == 16
        && COUNT == 5
        && views::FIVE.len() == 5
        && views::FIVE as *const [()] as *const () as usize == 32
        && views::UNIT as *const () as usize == 48;
    let _ = 1 / (passed as u32);
}
