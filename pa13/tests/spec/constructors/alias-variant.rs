fn check(ok: bool) { if !ok { let _ = failure(0); } }
fn failure(x: i32) -> i32 { 1 / x }
enum Shape { Dot(u8), Line { from: u8, to: u8 }, Empty }
type Figure = Shape;
mod nested { pub type Same = super::Shape; }
fn measure(shape: Shape) -> u8 {
    match shape {
        Figure::Dot(size) => size,
        Figure::Line { from, to } => to - from,
        Figure::Empty => 0,
    }
}
fn main() {
    check(measure(Shape::Dot(3)) == 3);
    check(measure(Figure::Line { from: 2, to: 7 }) == 5);
    check(measure(Figure::Empty) == 0);
    if let nested::Same::Dot(size) = Figure::Dot(9) { check(size == 9); } else { check(false); }
}
