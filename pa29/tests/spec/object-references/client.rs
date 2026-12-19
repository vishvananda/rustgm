macro_rules! assert { ($ok:expr) => { check($ok) }; }
fn check(ok: bool) { if !ok { let _ = fail(0); } }
fn fail(x: u8) -> u8 { 1 / x }
extern crate objects;
const LOCAL: objects::Part = objects::part(&objects::Scale(9), 2);
fn main() {
    assert!(objects::DOUBLE.judge.judge(objects::DOUBLE.n) == 6);
    assert!(objects::TRIPLE.judge.judge(objects::TRIPLE.n) == 12);
    assert!(objects::private_part() == 10);
    assert!(objects::MADE.judge.judge(objects::MADE.n) == 42);
    assert!(LOCAL.judge.judge(LOCAL.n) == 18);
}
