mod holder { extern crate provider; }
mod user {
    use crate::holder::provider::call_f;
    pub fn get() -> u8 { call_f!() }
}
fn main() { let _ = user::get(); }
