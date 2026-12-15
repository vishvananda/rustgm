#[derive(Clone, Copy)]
enum Never {}
#[derive(Clone, Copy)]
enum R {
    Ok(u8),
    Err(Never),
}
fn f(w: &[(R,u8);2]) -> u8 {
    match w[1].0 {
        R::Ok(x) => x,
    }
}
fn main() {
    let _ = f;
}
