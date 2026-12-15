#[derive(Clone, Copy)]
enum Never {}
#[derive(Clone, Copy)]
enum R {
    Ok(u8),
    Err(Never),
}
struct W([(R, u8); 2]);
impl core::ops::Index<usize> for W {
    type Output = (R, u8);
    fn index(&self, i: usize) -> &(R, u8) {
        &self.0[i]
    }
}
fn f(w: W) -> u8 {
    match w[1].0 {
        R::Ok(x) => x,
        R::Err(_) => 0,
    }
}
fn main() {
    let _ = f;
}
